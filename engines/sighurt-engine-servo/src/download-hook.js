// The user script of `download.rs`: runs in every document before its own scripts, in the
// page's own world (Servo 0.7 has no other). See the module documentation there for what
// it is for and why a page gains no power from it.
(function () {
  'use strict';
  var MARK = '\u0001sighurt-download'; // keep in step with `download::MARKER`
  var NAME = '__sighurtDownloads'; // keep in step with `download::TAKE`
  var PUT = '__sighurtPut'; // the top-level document's queue, for its same-origin frames

  // The adapter takes only the top-level document's queue: a frame of the top's origin queues
  // there (the adapter keeps only addresses of that origin anyway); any other frame, nothing.
  var top = null;
  if (window.top !== window) {
    try {
      if (window.top.location.origin !== location.origin) return;
      top = window.top;
    } catch (e) { return; }
  }
  var QUEUE_MAX = 8; // items waiting to be taken
  var BLOBS_MAX = 32; // blobs remembered for URL.createObjectURL
  var BLOB_KEEP_MS = 30000; // how long a revoked blob stays readable
  var LIMIT = 64 * 1024 * 1024; // bytes of a page-made download
  var CHUNK = 0x6000; // a multiple of 3, so chunks encode to base64 one by one

  // References kept now, so a page that replaces them later changes nothing here.
  var debug = console.debug;
  var create = URL.createObjectURL;
  var revoke = URL.revokeObjectURL;
  var click = HTMLElement.prototype.click;
  var dispatch = EventTarget.prototype.dispatchEvent;

  var blobs = []; // { url, blob, until }: until is 0 while the URL is not revoked
  var queue = [];

  function forget() {
    var now = Date.now();
    blobs = blobs.filter(function (b) { return !b.until || b.until > now; });
    while (blobs.length > BLOBS_MAX) blobs.shift();
  }

  URL.createObjectURL = function (obj) {
    var url = create.apply(this, arguments);
    try {
      if (obj instanceof Blob) {
        blobs.push({ url: url, blob: obj, until: 0 });
        forget();
      }
    } catch (e) {}
    return url;
  };

  URL.revokeObjectURL = function (url) {
    try {
      blobs.forEach(function (b) {
        if (b.url === url && !b.until) b.until = Date.now() + BLOB_KEEP_MS;
      });
    } catch (e) {}
    return revoke.apply(this, arguments);
  };

  function put(item) {
    if (top) {
      try { top[PUT](item); } catch (e) {}
      return;
    }
    if (queue.length >= QUEUE_MAX) return;
    queue.push(item);
    debug.call(console, MARK);
  }

  function base64(bytes) {
    var out = [];
    for (var i = 0; i < bytes.length; i += CHUNK) {
      out.push(btoa(String.fromCharCode.apply(null, bytes.subarray(i, i + CHUNK))));
    }
    return out.join('');
  }

  function blobOf(href) {
    for (var i = blobs.length - 1; i >= 0; i--) {
      if (blobs[i].url === href) return Promise.resolve(blobs[i].blob);
    }
    return fetch(href).then(function (r) { return r.blob(); });
  }

  // What a download click on `el` asks for, or null when it is not one: an <a> or <area>
  // with a `download` attribute whose address is a blob, a data URL or the document's own
  // origin (a cross-origin `download` is a plain navigation, by the specification).
  function download(el) {
    if (!(el instanceof HTMLAnchorElement || el instanceof HTMLAreaElement)) return null;
    if (!el.hasAttribute('download')) return null;
    var url;
    try { url = new URL(String(el.href)); } catch (e) { return null; }
    var web = url.protocol === 'http:' || url.protocol === 'https:';
    if (web ? url.origin !== location.origin : url.protocol !== 'blob:' && url.protocol !== 'data:') {
      return null;
    }
    var name = el.getAttribute('download');
    return { href: url.href, web: web, name: name ? name : null };
  }

  // Queues the download of `el` when it is one, and says whether it was.
  function handle(el) {
    var d;
    try { d = download(el); } catch (e) { return false; }
    if (!d) return false;
    if (d.web) {
      put({ url: d.href, name: d.name });
      return true;
    }
    blobOf(d.href).then(function (blob) {
      if (blob.size > LIMIT) { put({ name: d.name, error: 'too large' }); return; }
      return blob.arrayBuffer().then(function (buffer) {
        put({ name: d.name, data: base64(new Uint8Array(buffer)) });
      });
    }).catch(function () {
      put({ name: d.name, error: 'unreadable' });
    });
    return true;
  }

  function anchorOf(event) {
    var path = event.composedPath ? event.composedPath() : [];
    for (var i = 0; i < path.length; i++) {
      if (path[i] instanceof HTMLAnchorElement || path[i] instanceof HTMLAreaElement) return path[i];
    }
    for (var n = event.target; n; n = n.parentNode) {
      if (n instanceof HTMLAnchorElement || n instanceof HTMLAreaElement) return n;
    }
    return null;
  }

  // A click in the document, which `a.click()` of a connected anchor reaches too.
  window.addEventListener('click', function (event) {
    try {
      var a = anchorOf(event);
      if (a && handle(a)) event.preventDefault();
    } catch (e) {}
  }, true);

  // A detached anchor gets no event in the document: web apps save files with these.
  HTMLElement.prototype.click = function () {
    try { if (!this.isConnected && handle(this)) return; } catch (e) {}
    return click.apply(this, arguments);
  };
  EventTarget.prototype.dispatchEvent = function (event) {
    try {
      if (event && event.type === 'click' && this instanceof Node && !this.isConnected && handle(this)) {
        return true;
      }
    } catch (e) {}
    return dispatch.apply(this, arguments);
  };

  if (top) return;

  Object.defineProperty(window, PUT, {
    value: function (item) { put(item); },
    writable: false,
    configurable: false,
    enumerable: false,
  });

  Object.defineProperty(window, NAME, {
    value: function () {
      var items = queue;
      queue = [];
      return items;
    },
    writable: false,
    configurable: false,
    enumerable: false,
  });
})();
