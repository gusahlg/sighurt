// The user script of `download.rs`: runs in every top-level document before its own scripts, in
// the page's own world (Servo 0.7 has no other). See the module documentation there for what
// it is for and why a page gains no power from it.
//
// Servo 0.7 runs user scripts in top-level documents only, so this one also installs itself in
// every frame of the top's origin as the frame loads (and in theirs), and queues what they ask
// for in the top's queue: the adapter takes only that one, and keeps only addresses of the top
// document's origin.
(function () {
  'use strict';
  if (window.top !== window) return;

  var MARK = '\u0001sighurt-download'; // keep in step with `download::MARKER`
  var NAME = '__sighurtDownloads'; // keep in step with `download::TAKE`
  var QUEUE_MAX = 8; // items waiting to be taken
  var BLOBS_MAX = 32; // blobs remembered for URL.createObjectURL
  var BLOB_KEEP_MS = 30000; // how long a revoked blob stays readable
  var LIMIT = 64 * 1024 * 1024; // bytes of a page-made download
  var CHUNK = 0x6000; // a multiple of 3, so chunks encode to base64 one by one

  // Once in a window. A second <head> element in the document makes Servo run the user scripts
  // again (and before sig's patch of it, so did every document a page parsed): a second run
  // would wrap the page's functions again and queue into a queue nobody takes.
  if (Object.prototype.hasOwnProperty.call(window, NAME)) return;

  // References kept now, so a page that replaces them later changes nothing here.
  var debug = console.debug;
  var origin = location.origin;
  var installed = new WeakSet(); // documents

  var blobs = []; // { url, blob, until }: until is 0 while the URL is not revoked
  var queue = [];

  function forget() {
    var now = Date.now();
    blobs = blobs.filter(function (b) { return !b.until || b.until > now; });
    while (blobs.length > BLOBS_MAX) blobs.shift();
  }

  function put(item) {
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

  // An <a> or <area> of any window (instanceof would see only this window's constructors).
  function isLink(node) {
    return !!node && node.nodeType === 1 && node.namespaceURI === 'http://www.w3.org/1999/xhtml' &&
      (node.localName === 'a' || node.localName === 'area');
  }

  // Watches `win`'s document, this window's or a frame's of the same origin: link clicks,
  // detached anchors' clicks, blob URLs, and its own frames as they load.
  function install(win) {
    var doc = win.document;
    if (installed.has(doc)) return;
    installed.add(doc);
    var create = win.URL.createObjectURL;
    var revoke = win.URL.revokeObjectURL;
    var click = win.HTMLElement.prototype.click;
    var dispatch = win.EventTarget.prototype.dispatchEvent;
    var Blob = win.Blob;
    var winFetch = win.fetch;

    win.URL.createObjectURL = function (obj) {
      var url = create.apply(this, arguments);
      try {
        if (obj instanceof Blob) {
          blobs.push({ url: url, blob: obj, until: 0 });
          forget();
        }
      } catch (e) {}
      return url;
    };

    win.URL.revokeObjectURL = function (url) {
      try {
        blobs.forEach(function (b) {
          if (b.url === url && !b.until) b.until = Date.now() + BLOB_KEEP_MS;
        });
      } catch (e) {}
      return revoke.apply(this, arguments);
    };

    function blobOf(href) {
      for (var i = blobs.length - 1; i >= 0; i--) {
        if (blobs[i].url === href) return Promise.resolve(blobs[i].blob);
      }
      return winFetch.call(win, href).then(function (r) { return r.blob(); });
    }

    // What a download click on `el` asks for, or null when it is not one: a link with a
    // `download` attribute whose address is a blob, a data URL or of the top document's origin
    // (a cross-origin `download` is a plain navigation, by the specification).
    function download(el) {
      // Servo 0.7 has no `download` property: a script's `a.download = name` is a plain one.
      var named = isLink(el) && el.hasAttribute('download') ? el.getAttribute('download')
        : typeof el.download === 'string' ? el.download : null;
      if (!isLink(el) || named === null) return null;
      var url;
      try { url = new URL(String(el.href)); } catch (e) { return null; }
      var web = url.protocol === 'http:' || url.protocol === 'https:';
      if (web ? url.origin !== origin : url.protocol !== 'blob:' && url.protocol !== 'data:') {
        return null;
      }
      return { href: url.href, web: web, name: named ? named : null };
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

    function linkOf(event) {
      var path = event.composedPath ? event.composedPath() : [];
      for (var i = 0; i < path.length; i++) {
        if (isLink(path[i])) return path[i];
      }
      for (var n = event.target; n; n = n.parentNode) {
        if (isLink(n)) return n;
      }
      return null;
    }

    // A click in the document, which `a.click()` of a connected anchor reaches too.
    win.addEventListener('click', function (event) {
      try {
        var a = linkOf(event);
        if (a && handle(a)) event.preventDefault();
      } catch (e) {}
    }, true);

    // A detached anchor gets no event in the document: web apps save files with these.
    win.HTMLElement.prototype.click = function () {
      try { if (!this.isConnected && handle(this)) return; } catch (e) {}
      return click.apply(this, arguments);
    };
    win.EventTarget.prototype.dispatchEvent = function (event) {
      try {
        if (event && event.type === 'click' && this.nodeType === 1 && !this.isConnected &&
            handle(this)) {
          return true;
        }
      } catch (e) {}
      return dispatch.apply(this, arguments);
    };

    // A frame's document, now and each time one loads: installed when it has the top's origin.
    var watched = new WeakSet(); // frame elements
    function enter(element) {
      try {
        var inner = element.contentWindow;
        if (inner && inner.location.origin === origin) install(inner);
      } catch (e) {}
    }
    function frame(element) {
      if (!watched.has(element)) {
        watched.add(element);
        element.addEventListener('load', function () { enter(element); });
      }
      enter(element);
    }
    function frames(root) {
      try {
        var all = root.querySelectorAll('iframe, frame');
        for (var i = 0; i < all.length; i++) frame(all[i]);
      } catch (e) {}
    }
    frames(doc);
    try {
      // Only added elements are looked at, not the whole document on every change.
      new win.MutationObserver(function (records) {
        for (var r = 0; r < records.length; r++) {
          var added = records[r].addedNodes;
          for (var n = 0; n < added.length; n++) {
            var node = added[n];
            if (node.nodeType !== 1) continue;
            if (node.localName === 'iframe' || node.localName === 'frame') frame(node);
            else if (node.firstElementChild) frames(node);
          }
        }
      }).observe(doc, { childList: true, subtree: true });
    } catch (e) {}
  }

  install(window);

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
