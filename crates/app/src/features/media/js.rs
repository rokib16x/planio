//! Browser bindings for media (hydrate only): cancellable uploads with
//! progress, files from drag-and-drop / clipboard events, image sizes, and the
//! cloud pickers (Dropbox Chooser, Google Picker, Box Content Picker,
//! OneDrive/SharePoint File Picker), whose SDKs are loaded on first use.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r#"
// ---------------------------------------------------------------- uploads

// POST multipart `fields` + `file` with progress; returns the XHR so the
// upload can be cancelled. on_done(status, body) (status 0: network error or
// cancelled).
export function pl_media_upload(url, fields, file, on_progress, on_done) {
  const form = new FormData();
  for (const [k, v] of Object.entries(fields || {})) form.append(k, v);
  form.append('file', file, (file && file.name) || 'image.png');
  const xhr = new XMLHttpRequest();
  xhr.open('POST', url);
  xhr.withCredentials = true;
  xhr.upload.onprogress = (e) => { if (e.lengthComputable) on_progress(Math.round((e.loaded / e.total) * 100)); };
  xhr.onload = () => on_done(xhr.status, xhr.responseText || '');
  xhr.onerror = () => on_done(0, '');
  xhr.onabort = () => on_done(0, '{"error":"cancelled"}');
  xhr.send(form);
  return xhr;
}
export function pl_media_abort(xhr) { try { xhr && xhr.abort(); } catch (e) {} }

// ---------------------------------------------------------------- drag & drop / clipboard

// Whether a drag carries files (not text or an in-app drag).
export function pl_media_drag_has_files(ev) {
  const dt = ev && ev.dataTransfer;
  if (!dt || !dt.types) return false;
  return Array.from(dt.types).includes('Files');
}
// Files of a drop or paste event (array of File).
export function pl_media_event_files(ev) {
  const dt = ev && (ev.dataTransfer || ev.clipboardData);
  if (!dt) return [];
  const out = [];
  if (dt.items && dt.items.length) {
    for (const it of Array.from(dt.items)) {
      if (it.kind === 'file') { const f = it.getAsFile(); if (f) out.push(f); }
    }
  }
  if (!out.length && dt.files) out.push(...Array.from(dt.files));
  return out;
}
export function pl_media_drop_effect(ev, effect) {
  try { if (ev.dataTransfer) ev.dataTransfer.dropEffect = effect; } catch (e) {}
}
// Pick files with a temporary <input type=file>.
export function pl_media_pick(accept, multiple, done) {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = accept || '';
  input.multiple = !!multiple;
  input.style.position = 'fixed';
  input.style.left = '-9999px';
  input.addEventListener('change', () => { const f = Array.from(input.files || []); input.remove(); done(f); });
  document.body.appendChild(input);
  input.click();
}
export function pl_media_object_url(file) { try { return URL.createObjectURL(file); } catch (e) { return ''; } }
export function pl_media_revoke(url) { try { URL.revokeObjectURL(url); } catch (e) {} }
// Natural size of an image URL: done(w, h) (0, 0 when it can't be decoded).
export function pl_media_image_size(url, done) {
  const img = new Image();
  img.onload = () => done(img.naturalWidth || 0, img.naturalHeight || 0);
  img.onerror = () => done(0, 0);
  img.src = url;
}
export function pl_media_open(url) { window.open(url, '_blank', 'noopener,noreferrer'); }

// ---------------------------------------------------------------- SDK loading

const scripts = {};
function loadScript(src, attrs) {
  if (!scripts[src]) {
    scripts[src] = new Promise((resolve, reject) => {
      const s = document.createElement('script');
      s.src = src;
      s.async = true;
      for (const [k, v] of Object.entries(attrs || {})) s.setAttribute(k, v);
      s.onload = () => resolve();
      s.onerror = () => { delete scripts[src]; reject(new Error('could not load ' + src)); };
      document.head.appendChild(s);
    });
  }
  return scripts[src];
}
function loadCss(href) {
  if (document.querySelector('link[data-pl-css="' + href + '"]')) return;
  const l = document.createElement('link');
  l.rel = 'stylesheet';
  l.href = href;
  l.setAttribute('data-pl-css', href);
  document.head.appendChild(l);
}
const DROPBOX_SDK = 'https://www.dropbox.com/static/api/2/dropins.js';
const GAPI_SDK = 'https://apis.google.com/js/api.js';
const GIS_SDK = 'https://accounts.google.com/gsi/client';
// Box UI Elements (Content Picker); bump together with the CSS below.
const BOX_ELEMENTS = 'https://cdn01.boxcdn.net/platform/elements/19.0.0/en-US/picker';
const ONEDRIVE_SDK = 'https://js.live.net/v7.2/OneDrive.js';

// Load a provider's SDK ahead of a click, so the picker opens within the
// click's user gesture (popup blockers).
export function pl_media_preload(provider, key) {
  const ignore = () => {};
  if (provider === 'dropbox' && key) loadScript(DROPBOX_SDK, { id: 'dropboxjs', 'data-app-key': key }).catch(ignore);
  if (provider === 'google_drive') {
    loadScript(GAPI_SDK).then(() => window.gapi && window.gapi.load('picker', ignore)).catch(ignore);
    loadScript(GIS_SDK).catch(ignore);
  }
  if (provider === 'box') { loadCss(BOX_ELEMENTS + '.css'); loadScript(BOX_ELEMENTS + '.js').catch(ignore); }
  if (provider === 'onedrive') loadScript(ONEDRIVE_SDK).catch(ignore);
}

const item = (url, name, thumb) => ({ url: String(url || ''), name: String(name || ''), thumbnailUrl: String(thumb || '') });

// ---------------------------------------------------------------- pickers
// Each calls done(items, error): items is [{ url, name, thumbnailUrl }]
// ([] when cancelled), error a message (items null).

export function pl_media_dropbox(appKey, done) {
  loadScript(DROPBOX_SDK, { id: 'dropboxjs', 'data-app-key': appKey })
    .then(() => {
      window.Dropbox.choose({
        linkType: 'preview',
        multiselect: true,
        folderselect: false,
        success: (files) => done(files.map((f) => item(f.link, f.name, f.thumbnailLink)), ''),
        cancel: () => done([], ''),
      });
    })
    .catch((e) => done(null, String(e && e.message || e)));
}

export function pl_media_google(clientId, apiKey, appId, done) {
  Promise.all([loadScript(GAPI_SDK), loadScript(GIS_SDK)])
    .then(() => new Promise((resolve) => window.gapi.load('picker', resolve)))
    .then(() => {
      const tokens = window.google.accounts.oauth2.initTokenClient({
        client_id: clientId,
        scope: 'https://www.googleapis.com/auth/drive.file https://www.googleapis.com/auth/drive.readonly',
        callback: (resp) => {
          if (!resp || resp.error) { done(null, (resp && resp.error) || 'Google sign-in failed'); return; }
          const g = window.google.picker;
          const view = new g.DocsView(g.ViewId.DOCS).setIncludeFolders(true).setSelectFolderEnabled(false);
          const b = new g.PickerBuilder()
            .addView(view)
            .enableFeature(g.Feature.MULTISELECT_ENABLED)
            .setOAuthToken(resp.access_token)
            .setDeveloperKey(apiKey)
            .setOrigin(window.location.origin)
            .setCallback((data) => {
              if (data.action === g.Action.PICKED) {
                done(data.docs.map((d) => item(d.url, d.name,
                  (d.thumbnails && d.thumbnails.length && d.thumbnails[d.thumbnails.length - 1].url) || '')), '');
              } else if (data.action === g.Action.CANCEL) done([], '');
            });
          if (appId) b.setAppId(appId);
          b.build().setVisible(true);
        },
      });
      tokens.requestAccessToken({ prompt: '' });
    })
    .catch((e) => done(null, String(e && e.message || e)));
}

export function pl_media_box(clientId, done) {
  const state = Math.random().toString(36).slice(2) + Date.now().toString(36);
  const redirect = window.location.origin + '/api/media/oauth/box';
  const url = 'https://account.box.com/api/oauth2/authorize?response_type=code'
    + '&client_id=' + encodeURIComponent(clientId)
    + '&redirect_uri=' + encodeURIComponent(redirect)
    + '&state=' + encodeURIComponent(state);
  const popup = window.open(url, 'planio-box', 'width=520,height=680');
  if (!popup) { done(null, 'Allow pop-ups for this site to connect Box.'); return; }
  loadCss(BOX_ELEMENTS + '.css');
  const sdk = loadScript(BOX_ELEMENTS + '.js');
  const onMessage = (ev) => {
    if (ev.origin !== window.location.origin || !ev.data || ev.data.type !== 'planio-box-token' || ev.data.state !== state) return;
    window.removeEventListener('message', onMessage);
    if (ev.data.error || !ev.data.token) { done(null, ev.data.error || 'Box sign-in failed'); return; }
    const token = ev.data.token;
    sdk.then(() => {
      const host = document.createElement('div');
      host.className = 'pl-box-picker';
      host.setAttribute('data-pl-layer', 'box-picker');
      const inner = document.createElement('div');
      inner.className = 'pl-box-picker__frame';
      inner.id = 'pl-box-picker-' + state;
      host.appendChild(inner);
      document.body.appendChild(host);
      const picker = new window.Box.ContentPicker();
      const close = () => { try { picker.hide(); } catch (e) {} host.remove(); };
      picker.addListener('choose', (items) => {
        close();
        done((items || []).filter((i) => i.type !== 'folder').map((i) =>
          item((i.shared_link && i.shared_link.url) || ('https://app.box.com/' + (i.type || 'file') + '/' + i.id), i.name, '')), '');
      });
      picker.addListener('cancel', () => { close(); done([], ''); });
      picker.show('0', token, { container: '#' + inner.id, maxSelectable: 10, canSetShareAccess: true, canUpload: false, logoUrl: 'box' });
    }).catch((e) => done(null, String(e && e.message || e)));
  };
  window.addEventListener('message', onMessage);
}

export function pl_media_onedrive(clientId, endpointHint, done) {
  loadScript(ONEDRIVE_SDK)
    .then(() => {
      const advanced = { redirectUri: window.location.origin + '/api/media/pickers/onedrive' };
      if (endpointHint) advanced.endpointHint = endpointHint;
      window.OneDrive.open({
        clientId,
        action: 'share',
        multiSelect: true,
        advanced,
        success: (files) => done(((files && files.value) || []).map((f) => {
          const link = (f.permissions && f.permissions[0] && f.permissions[0].link && f.permissions[0].link.webUrl) || f.webUrl;
          const th = f.thumbnails && f.thumbnails[0] && (f.thumbnails[0].medium || f.thumbnails[0].large);
          return item(link, f.name, th && th.url);
        }), ''),
        cancel: () => done([], ''),
        error: (e) => done(null, String((e && (e.message || e.errorCode)) || e)),
      });
    })
    .catch((e) => done(null, String(e && e.message || e)));
}
"#)]
extern "C" {
    pub fn pl_media_upload(
        url: &str,
        fields: &JsValue,
        file: &JsValue,
        on_progress: &JsValue,
        on_done: &JsValue,
    ) -> JsValue;
    pub fn pl_media_abort(xhr: &JsValue);
    pub fn pl_media_drag_has_files(ev: &JsValue) -> bool;
    pub fn pl_media_event_files(ev: &JsValue) -> js_sys::Array;
    pub fn pl_media_drop_effect(ev: &JsValue, effect: &str);
    pub fn pl_media_pick(accept: &str, multiple: bool, done: &JsValue);
    pub fn pl_media_object_url(file: &JsValue) -> String;
    pub fn pl_media_revoke(url: &str);
    pub fn pl_media_image_size(url: &str, done: &JsValue);
    pub fn pl_media_open(url: &str);
    pub fn pl_media_preload(provider: &str, key: &str);
    pub fn pl_media_dropbox(app_key: &str, done: &JsValue);
    pub fn pl_media_google(client_id: &str, api_key: &str, app_id: &str, done: &JsValue);
    pub fn pl_media_box(client_id: &str, done: &JsValue);
    pub fn pl_media_onedrive(client_id: &str, endpoint_hint: &str, done: &JsValue);
}

/// Files of a drop/paste event.
pub fn event_files(ev: &web_sys::Event) -> Vec<JsValue> {
    pl_media_event_files(ev.as_ref()).iter().collect()
}

/// Whether a drag event carries files.
pub fn drag_has_files(ev: &web_sys::Event) -> bool {
    pl_media_drag_has_files(ev.as_ref())
}

/// Pick files; `done(files)` (empty when cancelled: some browsers never call back).
pub fn pick_files(accept: &str, multiple: bool, done: impl FnOnce(Vec<JsValue>) + 'static) {
    let cb = Closure::once_into_js(move |files: js_sys::Array| done(files.iter().collect()));
    pl_media_pick(accept, multiple, &cb);
}

/// Natural size of an image URL.
pub fn image_size(url: &str, done: impl FnOnce(f64, f64) + 'static) {
    let cb = Closure::once_into_js(move |w: f64, h: f64| done(w, h));
    pl_media_image_size(url, &cb);
}
