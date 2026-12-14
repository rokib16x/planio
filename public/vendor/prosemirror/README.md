# Vendored ProseMirror

Planio's rich-text editor (task descriptions, comments) uses ProseMirror. The
packages are bundled once into an ES module and committed, so the Rust build needs no
Node toolchain.

| File | What |
| --- | --- |
| `prosemirror.js` | esbuild ESM bundle of the packages below (minified, 245 kB, 77 kB gzip). Exports namespaces `model`, `state`, `view`, `transform`, `commands`, `history`, `inputrules`, `keymap`, `schemaList`, `suggest`. |
| `planio-editor.js` | Hand-written adapter (not minified): the editor schema, keymaps, input rules, list commands, mention/emoji suggestions and node views, exposed as `createEditor(el, docJson, options) -> handle`. |
| `build/` | `package.json` + `entry.js` used to produce `prosemirror.js`. |

The Leptos side (`crates/app/src/features/editor`) loads `planio-editor.js` lazily with a
dynamic `import()` the first time an editor mounts; nothing is loaded on pages without one.

## Versions

Bundled versions (pinned in `build/package.json`):

- prosemirror-commands 1.7.1
- prosemirror-history 1.5.0
- prosemirror-inputrules 1.5.1
- prosemirror-keymap 1.2.3
- prosemirror-model 1.25.7
- prosemirror-schema-list 1.5.1
- prosemirror-state 1.4.4
- prosemirror-suggest 3.0.0
- prosemirror-transform 1.12.0
- prosemirror-view 1.41.8

Transitive dependencies included in the bundle: orderedmap 2.1.1, rope-sequence 1.3.4,
w3c-keyname 2.2.8, @remirror/core-helpers 4.0.0, @remirror/core-constants 3.0.0,
@remirror/types 2.0.0, deepmerge 4.3.1, make-error 1.3.6, fast-deep-equal 3.1.3,
object.omit 3.0.0, object.pick 1.3.0, is-plain-object 2.0.4, isobject 3.0.1,
is-extendable 1.0.1, escape-string-regexp 4.0.0. Built with esbuild 0.28.2.

`prosemirror-schema-basic` is not bundled: the adapter's schema defines its node and mark
specs directly.

## Rebuilding

```bash
cd public/vendor/prosemirror/build
npm install
npm run build          # writes ../prosemirror.js
```

## Licenses

All bundled packages are MIT licensed (make-error: ISC). Per-package notices that the
sources mark as legal comments are appended at the end of `prosemirror.js`.

ProseMirror (prosemirror-*, orderedmap, rope-sequence, w3c-keyname):

```
Copyright (C) 2015-2017 by Marijn Haverbeke <marijn@haverbeke.berlin> and others

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

prosemirror-suggest and @remirror/*: MIT, Copyright (c) 2019-2023 Remirror Contributors.
deepmerge: MIT, Copyright (c) 2012 James Halliday, Josh Duff, and other contributors.
fast-deep-equal: MIT, Copyright (c) 2017 Evgeny Poberezkin.
escape-string-regexp: MIT, Copyright (c) Sindre Sorhus.
make-error: ISC, Copyright 2014 Julien Fontanet.
object.omit, object.pick, is-plain-object, isobject, is-extendable: MIT, Copyright (c) Jon Schlinkert.
