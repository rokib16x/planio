//! Browser bindings (hydrate only): the lazily loaded ProseMirror adapter
//! (`public/vendor/prosemirror/planio-editor.js`) plus small DOM helpers the task
//! detail needs (multipart upload with progress, clipboard, blob URLs) that would
//! otherwise need extra `web-sys` features.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r#"
let editorModule;
const loadEditor = () => editorModule || (editorModule = import('/vendor/prosemirror/planio-editor.js'));

// Returns a proxy handle immediately; calls made before the module has loaded are queued.
export function pl_editor_create(el, doc, opts) {
  const h = { ed: null, queue: [], dead: false };
  loadEditor()
    .then((m) => {
      if (h.dead) return;
      h.ed = m.createEditor(el, doc, opts);
      for (const f of h.queue) f(h.ed);
      h.queue = [];
      if (opts && opts.onReady) opts.onReady();
    })
    .catch((e) => console.error('planio-editor failed to load', e));
  return h;
}

export function pl_editor_call(h, method, arg) {
  if (!h) return undefined;
  if (h.ed) return h.ed[method](arg);
  if (method === 'destroy') { h.dead = true; return undefined; }
  h.queue.push((ed) => ed[method](arg));
  return undefined;
}

export function pl_editor_command(h, name, arg) {
  if (!h || !h.ed) return false;
  return h.ed.command(name, arg);
}

export function pl_editor_enhance(el, opts) {
  loadEditor().then((m) => m.enhanceStatic(el, opts)).catch(() => {});
}

export function pl_editor_preload() {
  loadEditor().catch(() => {});
}

// POST multipart form data with upload progress. Calls on_progress(percent) and
// on_done(status, responseText).
export function pl_upload(url, fields, file, on_progress, on_done) {
  const form = new FormData();
  for (const [k, v] of Object.entries(fields || {})) form.append(k, v);
  form.append('file', file, file.name);
  const xhr = new XMLHttpRequest();
  xhr.open('POST', url);
  xhr.withCredentials = true;
  xhr.upload.onprogress = (e) => { if (e.lengthComputable) on_progress(Math.round((e.loaded / e.total) * 100)); };
  xhr.onload = () => on_done(xhr.status, xhr.responseText || '');
  xhr.onerror = () => on_done(0, '');
  xhr.send(form);
}

// Files picked in an <input type=file> (an array of File objects).
export function pl_input_files(input) {
  return Array.from((input && input.files) || []);
}
export function pl_clear_input(input) { if (input) input.value = ''; }
export function pl_file_name(f) { return (f && f.name) || ''; }
export function pl_file_size(f) { return (f && f.size) || 0; }
export function pl_file_type(f) { return (f && f.type) || ''; }

function pl_copy_fallback(text) {
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.style.position = 'fixed';
  ta.style.opacity = '0';
  document.body.appendChild(ta);
  ta.select();
  let ok = false;
  try { ok = document.execCommand('copy'); } catch (e) {}
  ta.remove();
  return ok;
}
export function pl_copy_text(text) {
  if (navigator.clipboard && navigator.clipboard.writeText) {
    return navigator.clipboard.writeText(text).then(() => true, () => pl_copy_fallback(text));
  }
  return Promise.resolve(pl_copy_fallback(text));
}
export function pl_copy(text, done) { pl_copy_text(text).then((ok) => done(!!ok)); }

// Fetch a URL and hand back an object URL of the given type (PDF preview even when the
// server sends `Content-Disposition: attachment`), or its text.
export function pl_fetch_object_url(url, type, done) {
  fetch(url, { credentials: 'same-origin' })
    .then((r) => (r.ok ? r.blob() : Promise.reject(r.status)))
    .then((b) => done(URL.createObjectURL(type ? new Blob([b], { type }) : b)))
    .catch(() => done(''));
}
export function pl_fetch_text(url, done) {
  fetch(url, { credentials: 'same-origin' })
    .then((r) => (r.ok ? r.text() : Promise.reject(r.status)))
    .then((t) => done(t, true))
    .catch(() => done('', false));
}
export function pl_revoke_object_url(url) { try { URL.revokeObjectURL(url); } catch (e) {} }
"#)]
extern "C" {
    pub fn pl_editor_create(el: &web_sys::Element, doc: &JsValue, opts: &JsValue) -> JsValue;
    pub fn pl_editor_call(h: &JsValue, method: &str, arg: &JsValue) -> JsValue;
    pub fn pl_editor_command(h: &JsValue, name: &str, arg: &JsValue) -> JsValue;
    pub fn pl_editor_enhance(el: &web_sys::Element, opts: &JsValue);
    pub fn pl_editor_preload();
    pub fn pl_upload(
        url: &str,
        fields: &JsValue,
        file: &JsValue,
        on_progress: &JsValue,
        on_done: &JsValue,
    );
    pub fn pl_input_files(input: &web_sys::HtmlInputElement) -> js_sys::Array;
    pub fn pl_clear_input(input: &web_sys::HtmlInputElement);
    pub fn pl_file_name(f: &JsValue) -> String;
    pub fn pl_file_size(f: &JsValue) -> f64;
    pub fn pl_file_type(f: &JsValue) -> String;
    pub fn pl_copy(text: &str, done: &JsValue);
    pub fn pl_fetch_object_url(url: &str, mime: &str, done: &JsValue);
    pub fn pl_fetch_text(url: &str, done: &JsValue);
    pub fn pl_revoke_object_url(url: &str);
}

/// `serde_json::Value` → JS value (via JSON).
pub fn to_js(v: &serde_json::Value) -> JsValue {
    js_sys::JSON::parse(&v.to_string()).unwrap_or(JsValue::NULL)
}

/// JS value → `serde_json::Value` (via JSON).
pub fn from_js(v: &JsValue) -> serde_json::Value {
    js_sys::JSON::stringify(v)
        .ok()
        .and_then(|s| s.as_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// Set `obj[key] = value`.
pub fn set(obj: &js_sys::Object, key: &str, value: &JsValue) {
    let _ = js_sys::Reflect::set(obj, &JsValue::from_str(key), value);
}

/// Copy `text` to the clipboard, then call `done(ok)`.
pub fn copy_to_clipboard(text: &str, done: impl FnOnce(bool) + 'static) {
    let cb = Closure::once_into_js(move |ok: bool| done(ok));
    pl_copy(text, &cb);
}

/// Fetch `url` as an object URL (typed `mime` when non-empty); `""` on failure.
pub fn fetch_object_url(url: &str, mime: &str, done: impl FnOnce(String) + 'static) {
    let cb = Closure::once_into_js(move |u: String| done(u));
    pl_fetch_object_url(url, mime, &cb);
}

/// Fetch `url` as text; `(text, ok)`.
pub fn fetch_text(url: &str, done: impl FnOnce(String, bool) + 'static) {
    let cb = Closure::once_into_js(move |t: String, ok: bool| done(t, ok));
    pl_fetch_text(url, &cb);
}
