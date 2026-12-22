  var KEY = { LEFT: 37, UP: 38, RIGHT: 39, DOWN: 40, ENTER: 13, BACK: 461, ESC: 27,
              PLAY: 415, PAUSE: 19, STOP: 413, FF: 417, RW: 412 };
  var params = location.search;
  // In the TV app this page comes from the app's folder (file://) and reaches sonorad on the
  // loopback; a laptop or a test gets it from sonorad itself. ?app makes a served page act as the app.
  var FROM_APP = location.protocol === 'file:';
  var IN_APP = FROM_APP || /[?&]app\b/.test(params);
  var API = FROM_APP ? 'http://127.0.0.1:8961' : '';
  // this run's secret, which bin/start.sh prints for this page alone and sonorad wants with all it is
  // asked (src/guard.rs); a laptop's page has its cookie instead
  var secret = '';
  function endpoint(path) { return API + '/api/' + path + (secret ? (path.indexOf('?') < 0 ? '?' : '&') + 'key=' + secret : ''); }
  function secretFrom(reply) {
    var said = /^key:(\w+)/m.exec(reply.stdoutString || '');
    if (said) secret = said[1];
  }
  // The icons are CSS masks, which newer engines fetch with CORS, and a page from the app's folder
  // may not be allowed its own files that way: there they come from sonorad (open to any origin),
  // once it answers (iconsFromSonorad). The fonts and the splash stay the folder's own.
  var ICONS = FROM_APP ? API + '/hi/' : 'hi/';
  // The TV app this page runs in: it carries sonorad, and its bin/start.sh starts it (splash.js).
  var APP_ID = 'com.lucariki.mareea';
  var START = window.splashStart ? window.splashStart.command : '';
  if (/[?&]lite\b/.test(params)) document.body.classList.add('lite');
  // The TV (Chromium 79 on a Mali GPU) gets a cheaper look: no blur, no backdrop-filter, no masks,
  // instant scrolling, an ambient painted from a few cover colours. ?tv forces it, ?notv turns it off.
  var TV = false;
  function setTv(on) {
    TV = !!on;
    document.body.classList.toggle('tv', TV);
    amb.url = null;
    each(document.querySelectorAll('.ly'), function (el) { el.style.opacity = ''; el.__o = null; });
    if (lyr) lyr.cur = -2;
  }
  // Audio reaches the speakers this much after the decoder reports it: pacat's ~95 ms buffer, the
  // sink's 50 ms and at most 23 ms in the pipe (see `sonorad pacat`). It was 500 with the full pipe
  // and pacat at 500 ms. The listener's own correction is added to it (Settings, Lyrics).
  var MEASURED_LAG = 170;
  var LAG = MEASURED_LAG;
  var IDLE_AFTER = 4000;
  var CHUNK = 100;
  // a list draws this many rows at once (about six fit under a page's header) and the rest of its
  // first chunk after that frame is up: 24 at once cost the TV ~25 ms more (bench pages)
  var FIRST_ROWS = 10;
  var ARTIST_TOP = 5;      // the songs at the top of an artist page, as sonorad sends them
  // costs the page-switch bench turns off one at a time (see pagesBench)
  var tune = {};
  // a song's menu (see "a song's menu" below): declared here, as usable() asks it from the start
  var HOLD = 550;
  var hold = { el: null, timer: null, mouse: false, swallow: false };
  var menu = { open: false, track: null, item: null, up: null, typed: null, info: null, from: null, armed: true, level: 'main' };
  var ROW_ANCHOR = 150;    // where on a song row the D-pad aims from when leaving it downwards

  // What the listener chose on the Settings page. sonorad keeps it and sends it on the socket, first
  // and at every change; until then its defaults stand.
  var set = {
    autoplay: true, upnext: true, idle_player: 1, lyrics: true, lyrics_words: true, lyrics_shift: 0,
    night: 'last', night_from: 1320, night_until: 420, night_light: 12, ambient: true, slider_max: 40, sleep_off: true, updates: true, welcomed: true,
    library_sort: 'recent'
  };

  // ---------- fit the 1920x1080 plane into any window ----------
  // At exactly 1920x1080 (the TV) the plane is not transformed at all, which keeps it off a layer.
  function fit() {
    var s = Math.min(window.innerWidth / 1920, window.innerHeight / 1080);
    var app = document.getElementById('app');
    app.style.setProperty('--s', s.toFixed(4));
    app.classList.toggle('unscaled', Math.abs(s - 1) < 0.002);
  }
  fit();
  window.addEventListener('resize', fit);

  // ---------- helpers ----------
  function $(id) { return document.getElementById(id); }

  function h(tag, props, children) {
    var el = document.createElement(tag);
    if (props) {
      Object.keys(props).forEach(function (k) {
        if (k === 'class') el.className = props[k];
        else if (k === 'text') el.textContent = props[k];
        else if (k === 'style') el.setAttribute('style', props[k]);
        else el.setAttribute(k, props[k]);
      });
    }
    (children || []).forEach(function (c) { if (c) el.appendChild(c); });
    return el;
  }

  function each(list, fn) { Array.prototype.forEach.call(list, fn); }
  function cssUrl(url) { return url ? 'url("' + String(url).replace(/"/g, '%22') + '")' : 'none'; }
  function icon(name) { return h('i', { class: 'icon', style: '--i:url(' + ICONS + name + '.svg)' }); }
  // The lists without a picture of their own: Mareea draws one, a sign on a wash of colour.
  var DRAWN = {
    liked: { cls: ' drawn-art liked-art', icon: 'heart-solid' },
    recent: { cls: ' drawn-art recent-art', icon: 'history' }
  };
  function drawnArt(item) { return DRAWN[item.kind] ? DRAWN[item.kind].cls : ''; }
  function setIcon(el, name) {
    if (el.__icon === name) return;
    el.__icon = name;
    el.style.setProperty('--i', 'url(' + ICONS + name + '.svg)');
  }
  // Text written only when it changed: the same text written again still replaces the text node,
  // which lays out and repaints its box. Every status (about one a second while playing) rewrote the
  // hero's titles and the dock's, a repaint landing in the middle of scrolling Home.
  function setText(el, text) {
    text = text === null || text === undefined ? '' : String(text);
    if (el.textContent !== text) el.textContent = text;
  }
  function replay(el, cls) { el.classList.remove(cls); void el.offsetWidth; el.classList.add(cls); }

  // Spotify album art comes as 64 px; ask the CDN for another size (same rule as Sonora's wire.rs).
  var ALBUM = 'https://i.scdn.co/image/ab67616d0000';
  var SIZE = { small: '4851', medium: '1e02', large: 'b273' };
  function sized(url, size) {
    if (url && url.indexOf(ALBUM) === 0 && url.length === ALBUM.length + 28) {
      return ALBUM + SIZE[size] + url.slice(ALBUM.length + 4);
    }
    return url;
  }

  function clock(ms) {
    var s = Math.max(0, Math.floor((ms || 0) / 1000));
    var m = Math.floor(s / 60);
    s = s % 60;
    return m + ':' + (s < 10 ? '0' : '') + s;
  }

  // ---------- talking to sonorad ----------
  var reachable = true;
  function online(ok) {
    if (ok === reachable) return;
    reachable = ok;
    $('offline').classList.toggle('hidden', ok);
    if (ok && !homeLoaded) loadHome();
    if (!ok) reviveSoon();
    splashSay(ok ? '' : 'Waiting for the music service');
  }

  // sonorad lives only while the app does, and bin/start.sh starts it again a few times when it
  // stops by itself. Past that, or once it ended while this page stayed open, the page on screen
  // starts it through Homebrew Channel (start.sh does nothing while it runs).
  var REVIVE_AFTER = 8000, REVIVE_AGAIN = 30000;
  var reviving = null;
  function reviveSoon() {
    if (!IN_APP || reviving) return;
    reviving = setTimeout(function () {
      reviving = null;
      if (reachable !== false) return;
      if (document.hidden) { reviveSoon(); return; }
      report('ui: sonorad is not answering, starting it again');
      luna('luna://org.webosbrew.hbchannel.service/exec', { command: START }, secretFrom);
      reviving = setTimeout(function () { reviving = null; if (reachable === false) reviveSoon(); }, REVIVE_AGAIN);
    }, REVIVE_AFTER);
  }

  // `timing`, when given, gets how long the answer took to start (wait) and to read and parse (parse).
  function api(path, timing) {
    var t0 = Date.now(), t1 = 0;
    return fetch(endpoint(path)).then(function (r) {
      online(true);
      // nobody is signed in any more: from the start again, which shows the sign-in
      if (r.status === 409 && IN_APP) location.reload();
      t1 = Date.now();
      if (!r.ok) return r.text().then(function (t) { throw new Error(t || ('HTTP ' + r.status)); });
      return r.text();
    }, function (e) { online(false); throw e; }).then(function (text) {
      var data = JSON.parse(text);
      if (timing) { timing.wait = t1 - t0; timing.parse = Date.now() - t1; timing.kb = Math.round(text.length / 1024); }
      return data;
    });
  }

  function post(path) {
    return fetch(endpoint(path), { method: 'POST' }).then(function (r) {
      online(true);
      if (!r.ok) return r.text().then(function (t) { throw new Error(t || ('HTTP ' + r.status)); });
      return r.json();
    }, function (e) { online(false); throw e; })
      .then(function (s) { render(s); return s; })
      .catch(function (e) { toast(said(e)); });
  }

  // Why a request failed, for the listener: in sonorad's words, or that it gave no answer to be read.
  function said(e) { return /^HTTP |fetch|JSON|NetworkError/i.test(e.message) ? 'The music service is not answering.' : e.message; }

  // Puts into `box`, in place of what did not load, why it did not and a button that asks again.
  function failed(box, what, e, again) {
    var button = h('button', { class: 'pill ghost try-again focusable', text: 'Try again' });
    button.addEventListener('click', again);
    box.innerHTML = '';
    box.appendChild(h('div', { class: 'empty', text: what + ' did not load. ' + said(e) }));
    box.appendChild(button);
    return button;
  }
  function focusLost() { var a = document.activeElement; return !a || a === document.body || !usable(a); }

  var toastTimer = null;
  function toast(text, ms) {
    var t = $('toast');
    endUndo();
    t.textContent = text;
    t.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { t.classList.remove('show'); }, ms || 3200);
  }

  // What was taken out can go back while its toast is there. The toast's button has the focus, so OK
  // undoes it; any other key goes on from `from`, where the focus was.
  var UNDO_FOR = 6000;
  var undo = { on: false, from: null, button: h('button', { id: 'undo', class: 'undo focusable', text: 'Undo' }), run: null };
  function toastUndo(text, run) {
    toast(text, UNDO_FOR);
    undo.on = true;
    undo.run = run;
    undo.from = document.activeElement;
    $('toast').appendChild(undo.button);
    $('toast').classList.add('asks');
    focus(undo.button, true);
    setTimeout(function () { if (undo.on && undo.run === run) endUndo(); }, UNDO_FOR);
  }
  function endUndo() {
    if (!undo.on) return;
    var held = document.activeElement === undo.button, from = refound(undo.from);
    undo.on = false;
    undo.from = null;
    $('toast').classList.remove('asks', 'show');
    if (held && !menu.open) focus(from && usable(from) ? from : player.open ? $('p-toggle') : activeTab(), true);
  }
  undo.button.addEventListener('click', function () { var run = undo.run; endUndo(); run(); });

  // The time that many minutes after midnight.
  function timeOf(min) { return Math.floor(min / 60) + ':' + (min % 60 < 10 ? '0' : '') + min % 60; }

  function tickClock() {
    var d = new Date();
    var now = timeOf(d.getHours() * 60 + d.getMinutes());
    setText($('clock'), now);
    setText($('p-nclock'), now);
  }
  tickClock();
  setInterval(tickClock, 10000);
