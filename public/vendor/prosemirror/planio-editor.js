// Planio editor adapter: the ProseMirror schema, keymaps, input
// rules, list commands, @mention / :emoji: suggestions, node views) on top of the
// vendored ProseMirror bundle, behind a small imperative API used from Rust
// (`crates/app/src/features/editor`).
//
//   const h = createEditor(el, docJson, options)
//   h.setDoc(json) · h.getDoc() · h.focus() · h.blur() · h.setEditable(bool)
//   h.command(name, arg) · h.flush() · h.refreshMentions() · h.selectionRect()
//   h.isEmpty() · h.destroy()
//
// options (all optional):
//   editable: bool (default true)
//   debounce: ms (default 500) before onChange(json) fires after an edit
//   onChange(json), onFocus(), onBlur()
//   onState({ bold, italic, underline, strikethrough, bulletList, orderedList,
//             link, canSink, canLift, selectionEmpty, empty })
//   renderMention(id, type) -> { text, href?, title?, color?, icon? }
//   onMention({ open, query, x, y })   suggestion state for the "@" menu
//   onMentionKey(key) -> bool          ArrowUp/ArrowDown/Enter/Escape while open
//   onMentionClick(id, type, el)       click on a mention chip
//   uploadImages(files, ids)           images pasted or dropped: upload them and
//                                      report each with command('imageUploaded',
//                                      { id, src, fileId, width, height }) or
//                                      command('imageFailed', { id }); placeholders
//                                      show meanwhile. Without it, images aren't taken.
//   onImageClick(src, fileId)          click on an inline image (e.g. open the viewer)
//
// Inline images (`image` nodes) only accept same-origin paths (`/uploads/…`,
// `/seed/…`): pasted HTML with external images drops them.

import {
  commands as pmCommands,
  history as pmHistory,
  inputrules as pmInputrules,
  keymap as pmKeymap,
  model as pmModel,
  schemaList as pmSchemaList,
  state as pmState,
  suggest as pmSuggest,
  transform as pmTransform,
  view as pmView,
} from './prosemirror.js';

const { Schema, Node: PMNode, DOMSerializer } = pmModel;
const { EditorState, Plugin, PluginKey } = pmState;
const { EditorView, Decoration, DecorationSet } = pmView;
const { toggleMark, setBlockType, wrapIn, baseKeymap, chainCommands, exitCode, joinUp, joinDown, lift } =
  pmCommands;
const { history, undo, redo } = pmHistory;
const { inputRules, undoInputRule, smartQuotes, ellipsis, emDash, textblockTypeInputRule, wrappingInputRule } =
  pmInputrules;
const { keymap } = pmKeymap;
const { liftListItem, sinkListItem, splitListItem } = pmSchemaList;
const { findWrapping } = pmTransform;
const { suggest } = pmSuggest;

// ---------------------------------------------------------------- schema

const marks = {
  bold: {
    parseDOM: [
      { tag: 'b', getAttrs: (el) => el.style.fontWeight !== 'normal' && null },
      { tag: 'strong' },
      { style: 'font-weight', getAttrs: (v) => /^(bold(er)?|[5-9]\d{2,})$/.test(v) && null },
    ],
    toDOM: () => ['b', 0],
  },
  code: { parseDOM: [{ tag: 'code' }, { style: 'font-family=monospace' }], toDOM: () => ['code', 0] },
  italic: { parseDOM: [{ tag: 'i' }, { tag: 'em' }, { style: 'font-style=italic' }], toDOM: () => ['i', 0] },
  link: {
    attrs: { href: {}, title: { default: null } },
    inclusive: false,
    parseDOM: [
      { tag: 'a[href]', getAttrs: (el) => ({ href: el.getAttribute('href'), title: el.getAttribute('title') }) },
    ],
    toDOM: (node) => ['a', { href: node.attrs.href, title: node.attrs.title, target: '_blank', rel: 'noopener noreferrer' }, 0],
  },
  strikethrough: {
    parseDOM: [
      { tag: 'strike' },
      { style: 'text-decoration=line-through' },
      { style: 'text-decoration-line=line-through' },
    ],
    toDOM: () => ['span', { style: 'text-decoration-line:line-through' }, 0],
  },
  subscript: { parseDOM: [{ tag: 'sub' }, { style: 'vertical-align=sub' }], toDOM: () => ['sub', 0], excludes: 'superscript' },
  superscript: { parseDOM: [{ tag: 'sup' }, { style: 'vertical-align=super' }], toDOM: () => ['sup', 0], excludes: 'subscript' },
  underline: { parseDOM: [{ tag: 'u' }, { style: 'text-decoration=underline' }], toDOM: () => ['span', { style: 'text-decoration:underline' }, 0] },
};

const cell = (role, tag) => ({
  attrs: { colspan: { default: 1 }, rowspan: { default: 1 }, colwidth: { default: null } },
  group: 'tableCell',
  content: 'block+',
  tableRole: role,
  parseDOM: [{ tag }],
  toDOM: () => [tag, 0],
});

const nodes = {
  text: { group: 'inline' },
  doc: { content: 'block+' },
  paragraph: { group: 'block', content: 'inline*', parseDOM: [{ tag: 'p' }], toDOM: () => ['p', 0] },
  lineBreak: { inline: true, group: 'inline', selectable: false, parseDOM: [{ tag: 'br' }], toDOM: () => ['br'] },
  heading: {
    attrs: { level: { default: 1 } },
    group: 'block heading',
    content: 'inline*',
    marks: 'italic superscript subscript',
    defining: true,
    parseDOM: [1, 2, 3, 4, 5, 6].map((level) => ({ tag: `h${level}`, attrs: { level } })),
    toDOM: (node) => [`h${node.attrs.level}`, 0],
  },
  blockquote: {
    attrs: { cite: { default: null } },
    content: 'block+',
    group: 'block',
    defining: true,
    parseDOM: [{ tag: 'blockquote', getAttrs: (el) => ({ cite: el.getAttribute('cite') }) }],
    toDOM: (node) => ['blockquote', { cite: node.attrs.cite }, 0],
  },
  codeBlock: {
    content: 'text*',
    marks: '',
    group: 'block',
    code: true,
    defining: true,
    parseDOM: [{ tag: 'pre', preserveWhitespace: 'full' }],
    toDOM: () => ['pre', ['code', 0]],
  },
  horizontalRule: { group: 'block', parseDOM: [{ tag: 'hr' }], toDOM: () => ['hr'] },
  list: {
    attrs: { type: { default: 'ordered' }, start: { default: 1 } },
    group: 'block list',
    content: 'listItem+',
    parseDOM: [
      { tag: 'ol', getAttrs: (el) => ({ type: 'ordered', start: el.getAttribute('start') === null ? 1 : Number(el.getAttribute('start')) }) },
      { tag: 'ul.simple', getAttrs: () => ({ type: 'simple' }) },
      { tag: 'ul', getAttrs: () => ({ type: 'bullet' }) },
    ],
    toDOM: (node) => {
      const { type, start } = node.attrs;
      if (type === 'ordered') return ['ol', { start: start === 1 ? undefined : String(start) }, 0];
      if (type === 'simple') return ['ul', { class: 'simple' }, 0];
      return ['ul', {}, 0];
    },
  },
  listItem: { content: 'paragraph block*', defining: true, parseDOM: [{ tag: 'li' }], toDOM: () => ['li', 0] },
  table: { group: 'block', content: 'tableRow+', tableRole: 'table', parseDOM: [{ tag: 'table' }], toDOM: () => ['div', { class: 'table-wrap' }, ['table', 0]] },
  tableRow: { content: 'tableCell+', tableRole: 'row', parseDOM: [{ tag: 'tr' }], toDOM: () => ['tr', 0] },
  tableDataCell: cell('cell', 'td'),
  tableHeaderCell: cell('header_cell', 'th'),
  mention: {
    group: 'inline',
    inline: true,
    atom: true,
    attrs: { mentionId: { default: '' }, mentionType: { default: '' } },
    selectable: false,
    draggable: false,
    toDOM: (node) => ['span', { 'data-mention-mentionId': node.attrs.mentionId, 'data-mention-mentionType': node.attrs.mentionType }],
    parseDOM: [
      {
        tag: 'span[data-mention-mentionId]',
        getAttrs: (el) => ({
          mentionId: el.getAttribute('data-mention-mentionId') ?? '',
          mentionType: el.getAttribute('data-mention-mentionType') ?? '',
        }),
      },
    ],
  },
  image: {
    group: 'inline',
    inline: true,
    atom: true,
    draggable: true,
    attrs: {
      src: { default: '' },
      alt: { default: '' },
      title: { default: null },
      fileId: { default: null },
      width: { default: null },
      height: { default: null },
    },
    parseDOM: [
      {
        tag: 'img[src]',
        getAttrs: (el) => {
          const src = el.getAttribute('data-src') || el.getAttribute('src') || '';
          if (!isLocalImageSrc(src)) return false;
          const num = (v) => (v && /^\d+$/.test(v) ? Number(v) : null);
          return {
            src: stripVariant(src),
            alt: el.getAttribute('alt') || '',
            title: el.getAttribute('title'),
            fileId: el.getAttribute('data-file-id'),
            width: num(el.getAttribute('width')),
            height: num(el.getAttribute('height')),
          };
        },
      },
    ],
    toDOM: (node) => {
      const { src, alt, title, fileId, width, height } = node.attrs;
      if (!isLocalImageSrc(src)) return ['span', { class: 'pl-inline-image pl-inline-image--blocked' }];
      return ['img', {
        class: 'pl-inline-image',
        src: displayImageSrc(src),
        'data-src': src,
        alt: alt || '',
        title: title || null,
        'data-file-id': fileId || null,
        width: width || null,
        height: height || null,
        loading: 'lazy',
      }];
    },
  },
  emoji: {
    group: 'inline',
    inline: true,
    atom: true,
    attrs: { emoji: { default: '' } },
    selectable: false,
    draggable: false,
    toDOM: (node) => ['span', { 'data-mention-emoji': node.attrs.emoji }, node.attrs.emoji],
    parseDOM: [{ tag: 'span[data-mention-emoji]', getAttrs: (el) => ({ emoji: el.getAttribute('data-mention-emoji') ?? '' }) }],
  },
};

export const schema = new Schema({ nodes, marks });

// ---------------------------------------------------------------- images

// Same-origin absolute paths only (uploaded files, seed files): no external
// hotlinking (tracking pixels), no `javascript:` / `data:`.
function isLocalImageSrc(src) {
  return typeof src === 'string' && /^\/(uploads|seed)\/[A-Za-z0-9._\-/]+(\?[A-Za-z0-9=&]*)?$/.test(src) && !src.includes('..');
}
function stripVariant(src) {
  return String(src || '').split('?')[0];
}
// Uploaded images are shown through their 1024 px thumbnail.
function displayImageSrc(src) {
  const s = stripVariant(src);
  return s.startsWith('/uploads/') ? `${s}?w=1024` : s;
}
const isImageFile = (f) => f && /^image\/(png|jpeg|gif|webp)$/.test(f.type || '');

const uploadKey = new PluginKey('planio-image-upload');
// Placeholders for images being uploaded: widget decorations that follow edits.
const uploadPlugin = () =>
  new Plugin({
    key: uploadKey,
    state: {
      init: () => DecorationSet.empty,
      apply(tr, set) {
        set = set.map(tr.mapping, tr.doc);
        const action = tr.getMeta(uploadKey);
        if (action && action.add) {
          for (const a of action.add) {
            const el = document.createElement('span');
            el.className = 'pl-inline-image pl-inline-image--uploading';
            el.setAttribute('contenteditable', 'false');
            if (a.preview) {
              const img = document.createElement('img');
              img.src = a.preview;
              img.alt = '';
              el.appendChild(img);
            }
            const bar = document.createElement('span');
            bar.className = 'pl-inline-image__spinner';
            bar.setAttribute('aria-label', 'Uploading image');
            el.appendChild(bar);
            set = set.add(tr.doc, [Decoration.widget(a.pos, el, { id: a.id, preview: a.preview })]);
          }
        } else if (action && action.remove) {
          set = set.remove(set.find(null, null, (spec) => spec.id === action.remove));
        }
        return set;
      },
    },
    props: {
      decorations(state) {
        return this.getState(state);
      },
    },
  });
const findUpload = (state, id) => {
  const found = uploadKey.getState(state).find(null, null, (spec) => spec.id === id);
  return found.length ? found[0] : null;
};

// Inline image: click reports it (the viewer opens); dragging moves it.
class ImageView {
  constructor(node, handle) {
    this.node = node;
    this.handle = handle;
    const spec = schema.nodes.image.spec.toDOM(node);
    this.dom = document.createElement(spec[0]);
    for (const [k, v] of Object.entries(spec[1] || {})) if (v !== null && v !== undefined) this.dom.setAttribute(k, String(v));
    this.dom.addEventListener('click', (e) => {
      const cb = this.handle.options.onImageClick;
      if (cb && this.node.attrs.src) {
        e.preventDefault();
        cb(String(this.node.attrs.src), String(this.node.attrs.fileId || ''));
      }
    });
  }
  update(node) {
    if (node.type !== this.node.type || node.attrs.src !== this.node.attrs.src) return false;
    this.node = node;
    return true;
  }
  ignoreMutation() {
    return true;
  }
}

// ---------------------------------------------------------------- commands

const isMarkActive = (type) => (state) => {
  const { from, $from, to, empty } = state.selection;
  if (empty) return Boolean(type.isInSet(state.storedMarks || $from.marks()));
  return state.doc.rangeHasMark(from, to, type);
};

const isBlockActive = (type, attrs = {}) => (state) => {
  if ('node' in state.selection && state.selection.node) return state.selection.node.hasMarkup(type, attrs);
  const { $from, to } = state.selection;
  return to <= $from.end() && $from.parent.hasMarkup(type, attrs);
};

const parentInGroupPos = ($pos, group) => {
  for (let depth = $pos.depth; depth >= 0; depth--) {
    const g = $pos.node(depth).type.spec.group;
    if (g?.split(/\s+/).includes(group)) return $pos.before(depth);
  }
};

// The list a selection sits in, with its type ('bullet' | 'ordered').
const listTypeAt = (state) => {
  const { $from } = state.selection;
  for (let depth = $from.depth; depth >= 0; depth--) {
    const n = $from.node(depth);
    if (n.type === schema.nodes.list) return n.attrs.type;
  }
  return null;
};

const setListTypeOrWrapInList = (listType, attrs) => (state, dispatch) => {
  const { $from, $to } = state.selection;
  const range = $from.blockRange($to);
  if (!range) return false;
  const parentPos = parentInGroupPos(range.$from, 'list');
  if (typeof parentPos === 'number') {
    const node = state.doc.resolve(parentPos).nodeAfter;
    if (node && node.type === listType && node.attrs.type === attrs.type) return false;
    if (dispatch) dispatch(state.tr.setNodeMarkup(parentPos, listType, node ? { ...node.attrs, ...attrs } : attrs));
    return true;
  }
  const wrapping = findWrapping(range, listType, attrs);
  if (!wrapping) return false;
  if (dispatch) dispatch(state.tr.wrap(range, wrapping).scrollIntoView());
  return true;
};

const insertNodeOfType = (type) => (state, dispatch) => {
  if (dispatch) dispatch(state.tr.replaceSelectionWith(type.create()).scrollIntoView());
  return true;
};

const toggleMarkBold = toggleMark(schema.marks.bold);
const toggleMarkItalic = toggleMark(schema.marks.italic);
const toggleMarkCode = toggleMark(schema.marks.code);
const toggleMarkUnderline = toggleMark(schema.marks.underline);
const toggleMarkStrikethrough = toggleMark(schema.marks.strikethrough);
const setListTypeBullet = setListTypeOrWrapInList(schema.nodes.list, { type: 'bullet' });
const setListTypeOrdered = setListTypeOrWrapInList(schema.nodes.list, { type: 'ordered' });
const liftListItemCommand = liftListItem(schema.nodes.listItem);
const sinkListItemCommand = sinkListItem(schema.nodes.listItem);
const splitListItemCommand = splitListItem(schema.nodes.listItem);
const insertNodeLineBreak = insertNodeOfType(schema.nodes.lineBreak);
const insertNodeHorizontalRule = insertNodeOfType(schema.nodes.horizontalRule);
const wrapInBlockquote = wrapIn(schema.nodes.blockquote);
export const setBlockTypeParagraph = setBlockType(schema.nodes.paragraph);

// ---------------------------------------------------------------- input rules

const rules = () =>
  inputRules({
    rules: [
      ...smartQuotes,
      ellipsis,
      emDash,
      wrappingInputRule(/^\s*>\s$/, schema.nodes.blockquote),
      wrappingInputRule(
        /^(\d+)\.\s$/,
        schema.nodes.list,
        (match) => ({ type: 'ordered', start: +match[1] }),
        (match, node) => node.childCount + Number(node.attrs.start) === +match[1],
      ),
      wrappingInputRule(/^\s*([-+*])\s$/, schema.nodes.list, () => ({ type: 'bullet' })),
      textblockTypeInputRule(/^```$/, schema.nodes.codeBlock),
      textblockTypeInputRule(/^(#{1,6})\s$/, schema.nodes.heading, (match) => ({ level: match[1].length })),
    ],
  });

// ---------------------------------------------------------------- emoji

// A compact shortcode table (no full emoji data set is bundled).
const EMOJIS = [
  ['grinning', '😀'], ['laughing', '😆'], ['sweat_smile', '😅'], ['joy', '😂'], ['scream', '😱'], ['sob', '😭'],
  ['sunglasses', '😎'], ['smile', '😄'], ['smiley', '😃'], ['blush', '😊'], ['wink', '😉'], ['heart_eyes', '😍'],
  ['kissing_heart', '😘'], ['yum', '😋'], ['stuck_out_tongue', '😛'], ['thinking_face', '🤔'], ['neutral_face', '😐'],
  ['expressionless', '😑'], ['unamused', '😒'], ['roll_eyes', '🙄'], ['grimacing', '😬'], ['relieved', '😌'],
  ['pensive', '😔'], ['sleepy', '😪'], ['sleeping', '😴'], ['mask', '😷'], ['nerd_face', '🤓'], ['confused', '😕'],
  ['worried', '😟'], ['open_mouth', '😮'], ['astonished', '😲'], ['flushed', '😳'], ['cry', '😢'], ['angry', '😠'],
  ['rage', '😡'], ['smiling_imp', '😈'], ['skull', '💀'], ['poop', '💩'], ['clown_face', '🤡'], ['ghost', '👻'],
  ['alien', '👽'], ['robot_face', '🤖'], ['wave', '👋'], ['ok_hand', '👌'], ['v', '✌️'], ['crossed_fingers', '🤞'],
  ['+1', '👍'], ['thumbsup', '👍'], ['-1', '👎'], ['thumbsdown', '👎'], ['clap', '👏'], ['raised_hands', '🙌'],
  ['pray', '🙏'], ['muscle', '💪'], ['eyes', '👀'], ['heart', '❤️'], ['orange_heart', '🧡'], ['yellow_heart', '💛'],
  ['green_heart', '💚'], ['blue_heart', '💙'], ['purple_heart', '💜'], ['broken_heart', '💔'], ['sparkles', '✨'],
  ['star', '⭐'], ['fire', '🔥'], ['tada', '🎉'], ['confetti_ball', '🎊'], ['rocket', '🚀'], ['100', '💯'],
  ['white_check_mark', '✅'], ['heavy_check_mark', '✔️'], ['x', '❌'], ['warning', '⚠️'], ['bulb', '💡'],
  ['memo', '📝'], ['pushpin', '📌'], ['paperclip', '📎'], ['calendar', '📆'], ['date', '📅'], ['hourglass', '⌛'],
  ['alarm_clock', '⏰'], ['bell', '🔔'], ['email', '📧'], ['inbox_tray', '📥'], ['chart_with_upwards_trend', '📈'],
  ['bar_chart', '📊'], ['trophy', '🏆'], ['medal', '🏅'], ['dart', '🎯'], ['gift', '🎁'], ['coffee', '☕'],
  ['beer', '🍺'], ['pizza', '🍕'], ['cake', '🍰'], ['sunny', '☀️'], ['rainbow', '🌈'], ['zap', '⚡'],
  ['snowflake', '❄️'], ['bug', '🐛'], ['construction', '🚧'], ['lock', '🔒'], ['key', '🔑'], ['link', '🔗'],
  ['mag', '🔍'], ['speech_balloon', '💬'], ['question', '❓'], ['exclamation', '❗'], ['point_right', '👉'],
  ['point_left', '👈'], ['point_up', '☝️'], ['point_down', '👇'], ['see_no_evil', '🙈'], ['dog', '🐶'], ['cat', '🐱'],
  ['unicorn', '🦄'], ['seedling', '🌱'], ['four_leaf_clover', '🍀'], ['earth_asia', '🌏'], ['moneybag', '💰'],
];
const DEFAULT_EMOJIS = ['grinning', 'laughing', 'sweat_smile', 'joy', 'scream', 'sob', 'sunglasses'];
const searchEmoji = (q) => {
  if (!q) return DEFAULT_EMOJIS.map((n) => EMOJIS.find((e) => e[0] === n));
  const query = q.toLowerCase();
  const starts = EMOJIS.filter(([n]) => n.startsWith(query));
  const contains = EMOJIS.filter(([n]) => !n.startsWith(query) && n.includes(query));
  return [...starts, ...contains].slice(0, 10);
};

// Minimal floating list used for the ":" emoji suggestion and the toolbar picker.
class EmojiMenu {
  constructor(onPick) {
    this.onPick = onPick;
    this.el = null;
    this.items = [];
    this.index = 0;
  }
  get open() {
    return !!this.el;
  }
  show(query, x, y) {
    this.items = searchEmoji(query);
    this.index = 0;
    if (!this.el) {
      this.el = document.createElement('div');
      this.el.className = 'pl-editor-menu pl-editor-menu--emoji';
      this.el.setAttribute('data-pl-layer', 'editor-emoji');
      this.el.setAttribute('role', 'listbox');
      this.el.addEventListener('mousedown', (e) => e.preventDefault());
      document.body.appendChild(this.el);
    }
    this.el.style.left = `min(${x}px, calc(100vw - 316px))`;
    this.el.style.top = `min(${y}px, calc(100vh - 236px))`;
    this.render();
  }
  render() {
    if (!this.el) return;
    this.el.innerHTML = '';
    if (!this.items.length) {
      const empty = document.createElement('div');
      empty.className = 'pl-editor-menu__empty';
      empty.textContent = 'No emoji found';
      this.el.appendChild(empty);
      return;
    }
    this.items.forEach(([name, native], i) => {
      const row = document.createElement('div');
      row.className = 'pl-editor-menu__item';
      row.setAttribute('role', 'option');
      if (i === this.index) row.setAttribute('data-selected', '');
      const em = document.createElement('span');
      em.className = 'pl-editor-menu__emoji';
      em.textContent = native;
      const code = document.createElement('span');
      code.className = 'pl-editor-menu__code';
      code.textContent = `:${name}:`;
      row.append(em, code);
      row.addEventListener('mouseenter', () => {
        this.index = i;
        this.render();
      });
      row.addEventListener('click', () => this.onPick(native));
      this.el.appendChild(row);
    });
    this.el.querySelector('[data-selected]')?.scrollIntoView({ block: 'nearest' });
  }
  key(key) {
    if (!this.open) return false;
    const n = this.items.length;
    if (key === 'ArrowDown') this.index = n ? (this.index + 1) % n : 0;
    else if (key === 'ArrowUp') this.index = n ? (this.index - 1 + n) % n : 0;
    else if (key === 'Enter') {
      const item = this.items[this.index];
      if (item) this.onPick(item[1]);
      else this.hide();
      return true;
    } else if (key === 'Escape') {
      this.hide();
      return true;
    } else return false;
    this.render();
    return true;
  }
  hide() {
    this.el?.remove();
    this.el = null;
  }
}

// ---------------------------------------------------------------- hover cards for mentions and links

let hoverCard = null;
let hoverTimer = null;
const hideHoverCard = () => {
  clearTimeout(hoverTimer);
  hoverCard?.remove();
  hoverCard = null;
};
const showHoverCard = (anchor, build) => {
  clearTimeout(hoverTimer);
  hoverTimer = setTimeout(() => {
    hideHoverCard();
    const card = document.createElement('div');
    card.className = 'pl-editor-hovercard';
    card.setAttribute('contenteditable', 'false');
    build(card);
    const r = anchor.getBoundingClientRect();
    card.style.left = `${Math.max(8, r.left)}px`;
    card.style.top = `${r.bottom + 6}px`;
    card.addEventListener('mouseenter', () => clearTimeout(hoverTimer));
    card.addEventListener('mouseleave', () => {
      hoverTimer = setTimeout(hideHoverCard, 200);
    });
    document.body.appendChild(card);
    hoverCard = card;
  }, 500);
};
const leaveHoverCard = () => {
  clearTimeout(hoverTimer);
  hoverTimer = setTimeout(hideHoverCard, 200);
};

// ---------------------------------------------------------------- node views

class MentionView {
  constructor(node, handle) {
    this.node = node;
    this.handle = handle;
    this.dom = document.createElement('span');
    this.dom.className = 'pl-mention';
    this.dom.setAttribute('contenteditable', 'false');
    this.dom.addEventListener('mouseenter', () => this.hover());
    this.dom.addEventListener('mouseleave', leaveHoverCard);
    this.dom.addEventListener('click', (e) => {
      const cb = this.handle.options.onMentionClick;
      if (cb) {
        e.preventDefault();
        cb(this.node.attrs.mentionId, String(this.node.attrs.mentionType), this.dom);
      }
    });
    handle.mentionViews.add(this);
    this.render();
  }
  info() {
    const { mentionId, mentionType } = this.node.attrs;
    try {
      return this.handle.options.renderMention?.(mentionId, String(mentionType)) || { text: '...' };
    } catch (e) {
      return { text: '...' };
    }
  }
  render() {
    const { mentionId, mentionType } = this.node.attrs;
    this.dom.setAttribute('data-mention-mentionId', mentionId);
    this.dom.setAttribute('data-mention-mentionType', String(mentionType));
    const info = this.info();
    this.dom.textContent = `${info.text ?? ''} `;
  }
  hover() {
    const info = this.info();
    if (!info.text) return;
    showHoverCard(this.dom, (card) => {
      if (info.color) {
        const box = document.createElement('span');
        box.className = 'pl-editor-hovercard__swatch';
        box.style.background = info.color;
        card.appendChild(box);
      } else if (info.icon) {
        const ic = document.createElement('span');
        ic.className = 'pl-editor-hovercard__icon';
        ic.innerHTML = info.icon;
        card.appendChild(ic);
      }
      const label = document.createElement(info.href ? 'a' : 'span');
      label.className = 'pl-editor-hovercard__link';
      label.textContent = info.title || info.text;
      if (info.href) label.setAttribute('href', info.href);
      card.appendChild(label);
      if (info.subtitle) {
        const sub = document.createElement('span');
        sub.className = 'pl-editor-hovercard__sub';
        sub.textContent = info.subtitle;
        card.appendChild(sub);
      }
    });
  }
  update(node) {
    if (node.type !== this.node.type) return false;
    this.node = node;
    this.render();
    return true;
  }
  ignoreMutation() {
    return true;
  }
  destroy() {
    this.handle.mentionViews.delete(this);
  }
}

class EmojiView {
  constructor(node) {
    this.node = node;
    this.dom = document.createElement('span');
    this.dom.setAttribute('data-mention-emoji', node.attrs.emoji);
    this.dom.textContent = node.attrs.emoji;
  }
  update(node) {
    if (node.type !== this.node.type) return false;
    this.node = node;
    this.dom.textContent = node.attrs.emoji;
    return true;
  }
  ignoreMutation() {
    return true;
  }
}

// ---------------------------------------------------------------- editor

const DEFAULT_DOC = { type: 'doc', content: [{ type: 'paragraph' }] };

const parseDoc = (json) => {
  let value = json;
  if (typeof value === 'string') {
    try {
      value = JSON.parse(value);
    } catch (e) {
      value = null;
    }
  }
  if (!value || typeof value !== 'object' || value.type !== 'doc') value = DEFAULT_DOC;
  try {
    const doc = PMNode.fromJSON(schema, value);
    doc.check();
    return doc;
  } catch (e) {
    console.warn('planio-editor: invalid document, starting empty', e);
    return PMNode.fromJSON(schema, DEFAULT_DOC);
  }
};

const isContentEmpty = (state) =>
  state.doc.content.size === 0 || (state.doc.content.size <= 2 && state.doc.textContent === '');

class Handle {
  constructor(el, docJson, options) {
    this.options = options || {};
    this.editable = this.options.editable !== false;
    this.mentionViews = new Set();
    this.mention = { open: false, range: null, closing: false };
    this.timer = null;
    this.lastJson = null;
    this.lastStateKey = '';
    this.emojiRange = null;
    this.emoji = new EmojiMenu((native) => this.pickEmoji(native));
    this.view = new EditorView(el, {
      state: this.createState(parseDoc(docJson)),
      editable: () => this.editable,
      nodeViews: {
        mention: (node) => new MentionView(node, this),
        emoji: (node) => new EmojiView(node),
        image: (node) => new ImageView(node, this),
      },
      handlePaste: (view, event) => this.takeImages(event.clipboardData, view.state.selection.from),
      handleDrop: (view, event, _slice, moved) => {
        if (moved) return false;
        const at = view.posAtCoords({ left: event.clientX, top: event.clientY });
        return this.takeImages(event.dataTransfer, at ? at.pos : view.state.selection.from);
      },
      dispatchTransaction: (tr) => this.dispatch(tr),
      handleDOMEvents: {
        focus: () => {
          this.options.onFocus?.();
          return false;
        },
        blur: () => {
          this.flush();
          this.options.onBlur?.();
          return false;
        },
      },
      attributes: { class: 'pl-prosemirror', spellcheck: 'true' },
    });
    this.lastJson = JSON.stringify(this.view.state.doc.toJSON());
    this.emitState(true);
  }

  plugins() {
    const self = this;
    const suggestKeys = keymap({
      ArrowUp: () => self.suggestKey('ArrowUp'),
      ArrowDown: () => self.suggestKey('ArrowDown'),
      Enter: () => self.suggestKey('Enter'),
      Tab: () => self.suggestKey('Enter'),
      Escape: () => self.suggestKey('Escape'),
    });
    const listKeys = keymap({
      'Mod-]': sinkListItemCommand,
      'Mod-[': liftListItemCommand,
      Tab: sinkListItemCommand,
      'Shift-Tab': liftListItemCommand,
      Enter: splitListItemCommand,
    });
    const editorKeys = keymap({
      'Mod-z': undo,
      'Shift-Mod-z': redo,
      Backspace: undoInputRule,
      'Mod-y': redo,
      'Alt-ArrowUp': joinUp,
      'Alt-ArrowDown': joinDown,
      'Mod-BracketLeft': lift,
      'Shift-Mod-8': setListTypeBullet,
      'Shift-Mod-7': setListTypeOrdered,
      'Mod-b': toggleMarkBold,
      'Mod-i': toggleMarkItalic,
      'Ctrl-`': toggleMarkCode,
      'Mod-u': toggleMarkUnderline,
      'Shift-Mod-s': toggleMarkStrikethrough,
      'Ctrl->': wrapInBlockquote,
      'Mod-Enter': chainCommands(exitCode, insertNodeLineBreak),
      'Shift-Enter': chainCommands(exitCode, insertNodeLineBreak),
      'Ctrl-Enter': chainCommands(exitCode, insertNodeLineBreak),
      'Mod-_': insertNodeHorizontalRule,
    });
    const suggestions = suggest(
      {
        char: '@',
        name: 'mention-suggestion',
        disableDecorations: true,
        onChange: (props) => self.onMentionSuggest(props),
      },
      {
        char: ':',
        name: 'emoji-suggestion',
        disableDecorations: true,
        onChange: (props) => self.onEmojiSuggest(props),
      },
    );
    return [suggestions, suggestKeys, history(), listKeys, editorKeys, keymap(baseKeymap), rules(), uploadPlugin()];
  }

  createState(doc) {
    return EditorState.create({ doc, plugins: this.plugins() });
  }

  dispatch(tr) {
    if (!this.view) return;
    const state = this.view.state.apply(tr);
    this.view.updateState(state);
    if (tr.docChanged) this.schedule();
    this.emitState();
  }

  schedule() {
    clearTimeout(this.timer);
    const ms = this.options.debounce ?? 500;
    this.timer = setTimeout(() => this.flush(), ms);
  }

  flush() {
    clearTimeout(this.timer);
    this.timer = null;
    if (!this.view) return;
    const json = this.view.state.doc.toJSON();
    const s = JSON.stringify(json);
    if (s === this.lastJson) return;
    this.lastJson = s;
    this.options.onChange?.(json);
  }

  emitState(force) {
    if (!this.options.onState || !this.view) return;
    const state = this.view.state;
    const listType = listTypeAt(state);
    const s = {
      bold: isMarkActive(schema.marks.bold)(state),
      italic: isMarkActive(schema.marks.italic)(state),
      underline: isMarkActive(schema.marks.underline)(state),
      strikethrough: isMarkActive(schema.marks.strikethrough)(state),
      bulletList: isBlockActive(schema.nodes.list, { type: 'bullet' })(state) || listType === 'bullet',
      orderedList: isBlockActive(schema.nodes.list, { type: 'ordered' })(state) || listType === 'ordered',
      link: isMarkActive(schema.marks.link)(state),
      canSink: sinkListItemCommand(state),
      canLift: liftListItemCommand(state),
      selectionEmpty: state.selection.empty,
      empty: isContentEmpty(state),
    };
    const key = JSON.stringify(s);
    if (!force && key === this.lastStateKey) return;
    this.lastStateKey = key;
    this.options.onState(s);
  }

  // ---- suggestions

  caret(pos) {
    try {
      const c = this.view.coordsAtPos(pos);
      return { x: c.left, y: c.bottom + 4 };
    } catch (e) {
      const r = this.view.dom.getBoundingClientRect();
      return { x: r.left, y: r.bottom };
    }
  }

  onMentionSuggest(props) {
    if (props.exitReason) {
      this.mention.range = null;
      if (this.mention.open) {
        this.mention.open = false;
        this.options.onMention?.({ open: false, query: '', x: 0, y: 0 });
      }
      return;
    }
    this.mention.range = { from: props.range.from, to: props.range.to };
    const { x, y } = this.caret(props.range.from);
    this.mention.open = true;
    this.options.onMention?.({ open: true, query: props.query.full, x, y });
  }

  onEmojiSuggest(props) {
    if (props.exitReason) {
      this.emojiRange = null;
      this.emoji.hide();
      return;
    }
    this.emojiRange = { from: props.range.from, to: props.range.to };
    const { x, y } = this.caret(props.range.from);
    this.emoji.show(props.query.full, x, y);
  }

  suggestKey(key) {
    if (this.emoji.open) return this.emoji.key(key);
    if (this.mention.open) {
      const handled = this.options.onMentionKey?.(key);
      if (key === 'Escape') this.closeMention();
      return handled !== false;
    }
    return false;
  }

  closeMention() {
    if (!this.mention.open) return;
    this.mention.open = false;
    this.options.onMention?.({ open: false, query: '', x: 0, y: 0 });
  }

  insertMention(id, type) {
    const state = this.view.state;
    const node = schema.nodes.mention.create({ mentionId: String(id), mentionType: String(type) });
    const range = this.mention.range || { from: state.selection.from, to: state.selection.to };
    this.mention.range = null;
    this.closeMention();
    this.view.dispatch(state.tr.replaceWith(range.from, range.to, node));
    this.view.focus();
  }

  pickEmoji(native) {
    const state = this.view.state;
    const text = `${native} `;
    const tr = this.emojiRange
      ? state.tr.insertText(text, this.emojiRange.from, this.emojiRange.to)
      : state.tr.insertText(text);
    this.emojiRange = null;
    this.emoji.hide();
    this.view.dispatch(tr);
    this.view.focus();
  }

  // ---- images

  // Start uploading the images of a paste/drop at `pos`; true when taken.
  takeImages(dt, pos) {
    if (!dt || !this.editable || !this.options.uploadImages) return false;
    const files = [];
    if (dt.items && dt.items.length) {
      for (const it of Array.from(dt.items)) if (it.kind === 'file') { const f = it.getAsFile(); if (f) files.push(f); }
    } else if (dt.files) files.push(...Array.from(dt.files));
    const images = files.filter(isImageFile);
    // Other files are left to the surrounding page (attached as files).
    if (!images.length || images.length !== files.length) return false;
    const add = images.map((f) => ({
      id: `img-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`,
      pos,
      preview: (() => { try { return URL.createObjectURL(f); } catch (e) { return ''; } })(),
    }));
    this.view.dispatch(this.view.state.tr.setMeta(uploadKey, { add }));
    this.options.uploadImages(images, add.map((a) => a.id));
    return true;
  }

  finishUpload(id, attrs) {
    const view = this.view;
    if (!view) return false;
    const found = findUpload(view.state, id);
    if (!found) return false;
    if (found.spec.preview) { try { URL.revokeObjectURL(found.spec.preview); } catch (e) {} }
    let tr = view.state.tr.setMeta(uploadKey, { remove: id });
    if (attrs && isLocalImageSrc(attrs.src)) {
      const node = schema.nodes.image.create({
        src: stripVariant(attrs.src),
        alt: attrs.alt || '',
        fileId: attrs.fileId || null,
        width: attrs.width || null,
        height: attrs.height || null,
      });
      tr = tr.insert(found.from, node);
    }
    view.dispatch(tr);
    return true;
  }

  // ---- API

  command(name, arg) {
    const view = this.view;
    if (!view) return false;
    const run = (cmd) => cmd(view.state, view.dispatch, view);
    let ok = false;
    switch (name) {
      case 'bold':
        ok = run(toggleMarkBold);
        break;
      case 'italic':
        ok = run(toggleMarkItalic);
        break;
      case 'underline':
        ok = run(toggleMarkUnderline);
        break;
      case 'strikethrough':
        ok = run(toggleMarkStrikethrough);
        break;
      case 'bulletList':
        ok = run(setListTypeBullet);
        break;
      case 'orderedList':
        ok = run(setListTypeOrdered);
        break;
      case 'sink':
        ok = run(sinkListItemCommand);
        break;
      case 'lift':
        ok = run(liftListItemCommand);
        break;
      case 'link': {
        let href = String(arg || '').trim();
        if (!href) return false;
        if (!/^https?:\/\//i.test(href) && !/^mailto:/i.test(href)) href = `https://${href}`;
        ok = run(toggleMark(schema.marks.link, { href }));
        break;
      }
      case 'unlink':
        ok = run(toggleMark(schema.marks.link));
        break;
      case 'insertText':
        view.dispatch(view.state.tr.insertText(String(arg ?? '')));
        ok = true;
        break;
      case 'atMention':
        view.dispatch(view.state.tr.insertText('@'));
        ok = true;
        break;
      case 'insertMention':
        this.insertMention(arg.id, arg.type);
        return true;
      case 'emojiPicker': {
        this.emojiRange = null;
        const { x, y } = this.caret(view.state.selection.from);
        this.emoji.show('', x, y);
        return true;
      }
      case 'closeMention':
        this.closeMention();
        return true;
      case 'imageUploaded':
        return this.finishUpload(String(arg.id), arg);
      case 'imageFailed':
        return this.finishUpload(String(arg.id), null);
      case 'insertImage': {
        if (!arg || !isLocalImageSrc(arg.src)) return false;
        const node = schema.nodes.image.create({ src: stripVariant(arg.src), alt: arg.alt || '', fileId: arg.fileId || null });
        view.dispatch(view.state.tr.replaceSelectionWith(node).scrollIntoView());
        ok = true;
        break;
      }
      default:
        return false;
    }
    view.focus();
    return ok;
  }

  setDoc(json) {
    if (!this.view) return;
    clearTimeout(this.timer);
    this.timer = null;
    const doc = parseDoc(json);
    this.view.updateState(this.createState(doc));
    this.lastJson = JSON.stringify(doc.toJSON());
    this.emitState(true);
  }

  getDoc() {
    return this.view ? this.view.state.doc.toJSON() : DEFAULT_DOC;
  }

  isEmpty() {
    return this.view ? isContentEmpty(this.view.state) : true;
  }

  focus() {
    if (!this.view) return;
    this.view.focus();
  }

  blur() {
    this.view?.dom.blur();
  }

  setEditable(editable) {
    this.editable = !!editable;
    this.view?.setProps({ editable: () => this.editable });
  }

  refreshMentions() {
    for (const v of this.mentionViews) v.render();
  }

  selectionRect() {
    if (!this.view) return { x: 0, y: 0, top: 0 };
    const { from, to } = this.view.state.selection;
    try {
      const a = this.view.coordsAtPos(from);
      const b = this.view.coordsAtPos(to);
      return { x: a.left, y: Math.max(a.bottom, b.bottom), top: a.top };
    } catch (e) {
      const r = this.view.dom.getBoundingClientRect();
      return { x: r.left, y: r.bottom, top: r.top };
    }
  }

  destroy() {
    this.flush();
    this.emoji.hide();
    hideHoverCard();
    this.closeMention();
    this.view?.destroy();
    this.view = null;
    this.mentionViews.clear();
  }
}

export function createEditor(el, docJson, options) {
  return new Handle(el, docJson, options);
}

// Links in read-only content (server-rendered HTML and non-editable editors) open in a
// new tab; mentions show the same hover card as in the editor.
export function enhanceStatic(el, options) {
  const handle = { options: options || {}, mentionViews: new Set() };
  el.querySelectorAll('img.pl-inline-image').forEach((img) => {
    img.addEventListener('click', (e) => {
      const cb = handle.options.onImageClick;
      if (!cb) return;
      e.preventDefault();
      cb(img.getAttribute('data-src') || '', img.getAttribute('data-file-id') || '');
    });
  });
  el.querySelectorAll('span[data-mention-mentionid]').forEach((span) => {
    const node = schema.nodes.mention.create({
      mentionId: span.getAttribute('data-mention-mentionid') || '',
      mentionType: span.getAttribute('data-mention-mentiontype') || '',
    });
    const view = new MentionView(node, handle);
    span.replaceWith(view.dom);
  });
}
