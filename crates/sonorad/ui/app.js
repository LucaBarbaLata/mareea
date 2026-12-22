// Mareea: UI over sonorad. Chromium 79: no optional chaining, no nullish coalescing.
(function () {
  'use strict';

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
  // The TV app this page runs in: it carries sonorad, and its bin/start.sh starts it.
  var APP_ID = 'com.lucariki.mareea';
  var START = 'sh /media/developer/apps/usr/palm/applications/' + APP_ID + '/bin/start.sh';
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
  var menu = { open: false, track: null, info: null, from: null, armed: true, level: 'main' };
  var ROW_ANCHOR = 150;    // where on a song row the D-pad aims from when leaving it downwards

  // What the listener chose on the Settings page. sonorad keeps it and sends it on the socket, first
  // and at every change; until then its defaults stand.
  var set = {
    autoplay: true, upnext: true, idle_player: 1, lyrics: true, lyrics_words: true, lyrics_shift: 0,
    night: 'last', night_light: 12, ambient: true, slider_max: 40, sleep_off: true, updates: true, welcomed: true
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
      .catch(function (e) { toast(e.message); });
  }

  var toastTimer = null;
  function toast(text, ms) {
    var t = $('toast');
    t.textContent = text;
    t.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { t.classList.remove('show'); }, ms || 3200);
  }

  function tickClock() {
    var d = new Date();
    $('clock').textContent = d.getHours() + ':' + (d.getMinutes() < 10 ? '0' : '') + d.getMinutes();
  }
  tickClock();
  setInterval(tickClock, 10000);

  // ---------- ambient light ----------
  // Desktop: the cover in a layer with a 90 px CSS blur. TV: the same picture, blurred once in a
  // small canvas and stretched over the screen, so the GPU never runs a full-screen blur.
  var amb = { url: null, front: 'a', timer: null };
  // What the ambient shows outside the player: the focused card's or song's cover, else the open
  // page's, else what plays, else the featured item. Every change of focus or track asks this,
  // so a status update never takes the light away from what has the focus. `moved`: the focus just
  // moved, so on the TV the light waits for it to rest (AMBIENT_REST).
  function ambientFocus(moved) {
    var el = document.activeElement;
    var cover = null;
    if (el && el.classList && el.classList.contains('card') && el.__item && el.__item.cover) cover = el.__item.cover;
    else if (el && el.classList && el.classList.contains('trk') && el.__track) cover = el.__track.cover;
    else if (view === 'detail' && detail.item && detail.item.cover) cover = detail.item.cover;
    else if (view === 'genre' && genre.item && genre.item.cover) cover = genre.item.cover;
    else if (playing()) cover = status.track.cover;
    else if (featured) cover = featured.item.cover;
    if (cover) ambient(cover, moved);
  }

  // On the TV a light that follows the focus waits for it to rest this long: each change rasters a
  // full-screen layer and crossfades two, and following every press of a walk down Home held the D-pad
  // at ~24 fps and 60 ms a press; waiting for the rest gave 31-35 fps and ~45 ms, and a song list
  // 57 fps instead of 39 (bench home-nav / list-nav, 2026-11-27). Anything else (a page opens, the
  // track changes) still lights up at once.
  var AMBIENT_REST = 600;
  function ambient(url, moved) {
    if (tune.noAmbient || !set.ambient) return;
    url = sized(url, 'small');
    if (!url || url === amb.url) return;
    clearTimeout(amb.timer);
    amb.timer = setTimeout(function () {
      amb.url = url;
      if (TV) {
        preblur(url, function (image) { if (amb.url === url) swapAmbient(image); });
        return;
      }
      var img = new Image();
      img.onload = function () { if (amb.url === url) swapAmbient(cssUrl(url)); };
      img.src = url;
    }, TV ? (moved ? AMBIENT_REST : 220) : 160);
  }

  function swapAmbient(image) {
    ambientIn = true;
    if (ambientDone) { var done = ambientDone; ambientDone = null; done(); }
    var back = amb.front === 'a' ? 'b' : 'a';
    $('amb-' + back).style.backgroundImage = image;
    $('amb-' + back).classList.add('on');
    $('amb-' + amb.front).classList.remove('on');
    amb.front = back;
  }

  // The splash waits for the first light (a little at most): blurring a cover reads the canvas back
  // from the GPU, which during the way out waited ~250 ms for it and stalled the page (trace on the
  // TV, 2026-12-16); under the splash it costs nothing anyone sees, and the light is there as the
  // black lifts.
  var ambientIn = false, ambientDone = null;
  function ambientShown(most) {
    return new Promise(function (done) {
      if (ambientIn || tune.noAmbient || !set.ambient) { done(); return; }
      ambientDone = done;
      setTimeout(done, most);
    });
  }

  // The desktop layer is 124% of the screen with the cover fitted over it; here it is 160x90 px,
  // so blur(90px) becomes blur(6px), and the screen is the 128x72 in its middle.
  var blurred = {};
  var blurredCount = 0;
  var LAYER_W = 160, LAYER_H = 90, OUT_W = 128, OUT_H = 72, SIGMA = 6;
  function preblur(url, done) {
    if (blurred[url]) { done(blurred[url]); return; }
    var img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = function () {
      var image = 'none';
      try { image = cssUrl(blurCover(img)); } catch (e) { /* a tainted canvas: no ambient */ }
      if (blurredCount++ > 80) { blurred = {}; blurredCount = 0; }
      blurred[url] = image;
      done(image);
    };
    img.onerror = function () { done('none'); };
    img.src = url;
  }

  function blurCover(img) {
    var layer = document.createElement('canvas');
    layer.width = LAYER_W; layer.height = LAYER_H;
    var g = layer.getContext('2d');
    var side = Math.max(LAYER_W, LAYER_H);
    var native = typeof g.filter === 'string';
    if (native) g.filter = 'blur(' + SIGMA + 'px) saturate(1.6) brightness(.62)';
    g.drawImage(img, (LAYER_W - side) / 2, (LAYER_H - side) / 2, side, side);
    if (!native) boxBlur(g);
    var out = document.createElement('canvas');
    out.width = OUT_W; out.height = OUT_H;
    out.getContext('2d').drawImage(layer, (LAYER_W - OUT_W) / 2, (LAYER_H - OUT_H) / 2, OUT_W, OUT_H, 0, 0, OUT_W, OUT_H);
    return out.toDataURL('image/png');
  }

  // Without canvas filters: three box passes each way approximate the gaussian, then the colour grade.
  function boxBlur(g) {
    var data = g.getImageData(0, 0, LAYER_W, LAYER_H);
    var px = data.data, w = LAYER_W, hgt = LAYER_H, r = 5, tmp = new Float32Array(px.length);
    for (var pass = 0; pass < 3; pass++) {
      run(px, tmp, w, hgt, 4, w * 4, r);
      run(tmp, px, hgt, w, w * 4, 4, r);
    }
    for (var i = 0; i < px.length; i += 4) {
      var c = grade(px[i], px[i + 1], px[i + 2]).split(',');
      px[i] = +c[0]; px[i + 1] = +c[1]; px[i + 2] = +c[2]; px[i + 3] = 255;
    }
    g.putImageData(data, 0, 0);
  }

  // One running-sum box blur along `len` pixels, `lines` times, clamped at the ends.
  function run(src, dst, len, lines, step, stride, r) {
    for (var l = 0; l < lines; l++) {
      var base = l * stride;
      for (var ch = 0; ch < 4; ch++) {
        var sum = 0;
        for (var k = -r; k <= r; k++) sum += src[base + Math.min(len - 1, Math.max(0, k)) * step + ch];
        for (var x = 0; x < len; x++) {
          dst[base + x * step + ch] = sum / (2 * r + 1);
          sum += src[base + Math.min(len - 1, x + r + 1) * step + ch] - src[base + Math.max(0, x - r) * step + ch];
        }
      }
    }
  }

  // What CSS saturate(1.6) brightness(.62) does to one colour.
  function grade(r, g, b) {
    var s = 1.6, k = 0.62;
    var R = (0.213 + 0.787 * s) * r + (0.715 - 0.715 * s) * g + (0.072 - 0.072 * s) * b;
    var G = (0.213 - 0.213 * s) * r + (0.715 + 0.285 * s) * g + (0.072 - 0.072 * s) * b;
    var B = (0.213 - 0.213 * s) * r + (0.715 - 0.715 * s) * g + (0.072 + 0.928 * s) * b;
    function c(v) { return Math.max(0, Math.min(255, Math.round(v * k))); }
    return c(R) + ',' + c(G) + ',' + c(B);
  }

  // ---------- views and the Back stack ----------
  var view = 'home';
  function activeTab() { return document.querySelector('.tab.active'); }
  var stack = [];   // views to go back to: { view, scroll, focus }

  function show(name, push) {
    var from = view;
    if (push && view !== name) stack.push({ view: view, scroll: $('main').scrollTop, focus: document.activeElement });
    if (!push) stack = [];
    view = name;
    // a view shown again starts its entrance animation by itself (display: none → shown restarts CSS
    // animations); replaying the class forced a layout of the page first, ~50 ms on the TV
    each(document.querySelectorAll('.view'), function (v) {
      v.classList.toggle('hidden', v.id !== 'view-' + name);
    });
    var tab = name === 'detail' || name === 'genre' ? rootOf() : name;
    var at = -1;
    each(document.querySelectorAll('.tab'), function (b, i) {
      var on = b.getAttribute('data-view') === tab;
      b.classList.toggle('active', on);
      if (on) at = i;
    });
    $('tabs').setAttribute('data-at', at);
    $('gear').classList.toggle('on', name === 'settings');
    $('main').scrollTop = 0;
    updateDock();
    if (name === 'library') loadLibrary();
    if (name === 'search') loadGenres();
    // coming back home, the rows rise in again: by themselves, as the view was display: none
  }

  function rootOf() {
    for (var i = stack.length - 1; i >= 0; i--) if (stack[i].view !== 'detail' && stack[i].view !== 'genre') return stack[i].view;
    return 'home';
  }

  function back() {
    var prev = stack.pop();
    if (!prev) return false;
    if (prev.view === 'detail' && prev.item && view === 'detail') { openItem(prev.item, { back: prev }); return true; }
    if (prev.view === 'genre' && prev.genre && view === 'genre') { openGenre(prev.genre, { back: prev }); return true; }
    var keep = stack;
    show(prev.view, false);
    stack = keep;
    $('main').scrollTop = prev.scroll;
    var el = refound(prev.focus);
    if (el && usable(el)) focus(el, true);
    else focusFirst();
    return true;
  }

  // `el`, or what stands for it now when its page was drawn again meanwhile (a list that changed).
  function refound(el) {
    if (!el || el.isConnected) return el;
    var key = focusKey(el), found = null;
    each($('view-' + view).querySelectorAll('.focusable'), function (x) { if (!found && focusKey(x) === key) found = x; });
    return found;
  }

  function focusFirst() {
    var first = {
      home: $('hero-play'),
      search: $('search-input'),
      library: document.querySelector('#' + shelfOn + ' .card') || document.querySelector('.chip.on'),
      detail: $('d-play'),
      genre: document.querySelector('#g-sections .card'),
      settings: document.querySelector('.set-cat.on')
    }[view];
    focus(first || activeTab());
  }

  each(document.querySelectorAll('.tab'), function (b) {
    b.addEventListener('click', function () {
      show(b.getAttribute('data-view'), false);
      if (b.getAttribute('data-view') === 'search') focus($('search-input'));
    });
  });

  // ---------- status ----------
  var status = null;
  var featured = null;   // { item, section } shown while nothing plays
  var clockBase = { pos: 0, at: 0 };
  var seeking = null;    // { id, to, at, until }: a seek asked for and not yet seen in a status
  var shownTrack = null;
  var nowKey = null;     // track id + playing, to mark the playing row only when it changes

  function playing() { return !!(status && status.track && status.state !== 'idle'); }
  function running() { return !!(status && (status.state === 'playing' || status.state === 'loading')); }
  function currentId() { return status && status.track ? status.track.id : null; }
  // Another of the account's devices (a phone) plays: the status is its playback, and the server
  // sends the controls there. `{ device, kind }`, or null while the TV shows its own playback.
  function remote() { return status && status.remote ? status.remote : null; }

  function position() {
    if (!status) return 0;
    var pos = clockBase.pos;
    if (status.state === 'playing') pos += Date.now() - clockBase.at;
    var dur = status.duration_ms || 0;
    return dur ? Math.min(pos, dur) : pos;
  }

  function render(s) {
    if (!s) return;
    // an answer to a POST can come in after the socket's news of what it did: older than what is
    // drawn, it is dropped (pausing drew "playing" again, and the lyrics ran on through the pause)
    if (status && typeof s.seq === 'number' && typeof status.seq === 'number' && s.seq < status.seq) return;
    var prevIndex = status ? status.index : -1, prevOrder = status ? status.order : 0;
    status = s;
    clockBase = { pos: s.position_ms || 0, at: Date.now() };
    // a seek just asked for: what comes in before it lands does not pull the clock back
    if (seeking && s.track && seeking.id === s.track.id && Date.now() < seeking.until) {
      var expect = seeking.to + (s.state === 'playing' ? Date.now() - seeking.at : 0);
      if (Math.abs(clockBase.pos - expect) > 2500) clockBase = { pos: expect, at: Date.now() };
      else seeking = null;
    } else seeking = null;
    var id = currentId();
    var changed = id !== shownTrack;
    shownTrack = id;
    renderHero(changed);
    updateDock();
    renderPlayer(changed);
    renderWhere();
    renderSleep();
    var now = id + ':' + playing();
    if (now !== nowKey) { nowKey = now; markNow(); }
    if (changed && id) loadLyrics(id);
    if (changed) hideUpNext();
    if (changed && id) tintFor(sized(s.track.cover, 'small'), function (t) { if (currentId() === id) applyTint(t); });
    // the order changes without the song too: shuffle, or the queue edited in one of Spotify's apps
    if ((changed || prevIndex !== s.index || prevOrder !== s.order) && player.queueOn) loadQueue(true);
    if (!playing() && player.open) closePlayer();
    renderJam(s.jam);
    jamNotes(s.jam);
    if (menu.open && menu.level === 'jam') drawJam(true);
    tryShowPlayer();
    tick();
  }

  // ---------- the playing cover's colour: a dark tone of its hue for the dock and the Jam pill, a bright one for the bars ----------
  var tints = {};
  var GREY = { bg: '44,44,48', fill: '245,245,247', tile: '58,58,64' };
  function tintFor(url, done) {
    if (!url) { done(GREY); return; }
    if (tints[url]) { done(tints[url]); return; }
    var img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = function () {
      var t = GREY;
      try {
        var c = document.createElement('canvas');
        c.width = 10; c.height = 10;
        var g = c.getContext('2d');
        g.drawImage(img, 0, 0, 10, 10);
        t = dominant(g.getImageData(0, 0, 10, 10).data);
      } catch (e) { /* a tainted canvas: grey */ }
      tints[url] = t;
      done(t);
    };
    img.onerror = function () { done(GREY); };
    img.src = url;
  }

  // The average colour weighted towards saturated mid-tone pixels, so a colourful detail wins over grey.
  function dominant(d) {
    var r = 0, g = 0, b = 0, w = 0;
    for (var i = 0; i < d.length; i += 4) {
      var R = d[i] / 255, G = d[i + 1] / 255, B = d[i + 2] / 255;
      var hi = Math.max(R, G, B), lo = Math.min(R, G, B), l = (hi + lo) / 2;
      var s = hi === lo ? 0 : (hi - lo) / (1 - Math.abs(2 * l - 1));
      var weight = 0.05 + s * Math.max(0, 1 - Math.abs(l - 0.5) * 1.4);
      r += R * weight; g += G * weight; b += B * weight; w += weight;
    }
    var hsl = toHsl(r / w, g / w, b / w);
    return {
      // 30% lightness, at most 72% saturation: white text stays readable on it
      bg: fromHsl(hsl[0], Math.min(0.72, hsl[1] * 1.25), 0.3),
      // 66% lightness, a little more saturated: a bar that reads on black and on the dark tone; a grey cover keeps white bars
      fill: hsl[1] < 0.12 ? GREY.fill : fromHsl(hsl[0], Math.min(0.85, Math.max(0.45, hsl[1] * 1.4)), 0.66),
      tile: tileTone(d)
    };
  }

  // A genre tile's colour: the strongest hue of the picture, not the average (which turns a face on a
  // pink background brown). Pixels go into twelve hue buckets weighted by saturation away from black
  // and white; the heaviest bucket's colour at 42% lightness, vivid like Spotify's tiles, still under
  // white text. A picture with no real colour gets a quiet grey.
  function tileTone(d) {
    var buckets = [], total = 0, best = null, k;
    for (k = 0; k < 12; k++) buckets.push({ r: 0, g: 0, b: 0, w: 0 });
    for (var i = 0; i < d.length; i += 4) {
      var R = d[i] / 255, G = d[i + 1] / 255, B = d[i + 2] / 255;
      var hsl = toHsl(R, G, B);
      var w = hsl[1] * Math.max(0, 1 - Math.abs(hsl[2] - 0.5) * 1.6);
      if (w <= 0) continue;
      // skin weighs less: most tiles are a face on a coloured ground, and the ground is the colour
      if (hsl[0] >= 10 && hsl[0] <= 50 && hsl[1] < 0.75) w *= 0.3;
      var bucket = buckets[Math.floor(hsl[0] / 30) % 12];
      bucket.r += R * w; bucket.g += G * w; bucket.b += B * w; bucket.w += w;
      total += w;
    }
    for (k = 0; k < 12; k++) if (!best || buckets[k].w > best.w) best = buckets[k];
    if (total < 4) return GREY.tile;
    var top = toHsl(best.r / best.w, best.g / best.w, best.b / best.w);
    return fromHsl(top[0], Math.min(0.8, Math.max(0.5, top[1] * 1.2)), 0.42);
  }

  function toHsl(r, g, b) {
    var hi = Math.max(r, g, b), lo = Math.min(r, g, b), h = 0, s = 0, l = (hi + lo) / 2;
    if (hi !== lo) {
      var d = hi - lo;
      s = d / (1 - Math.abs(2 * l - 1));
      h = hi === r ? ((g - b) / d) % 6 : hi === g ? (b - r) / d + 2 : (r - g) / d + 4;
      h *= 60;
      if (h < 0) h += 360;
    }
    return [h, s, l];
  }

  function fromHsl(h, s, l) {
    var c = (1 - Math.abs(2 * l - 1)) * s, x = c * (1 - Math.abs((h / 60) % 2 - 1)), m = l - c / 2;
    var rgb = h < 60 ? [c, x, 0] : h < 120 ? [x, c, 0] : h < 180 ? [0, c, x] : h < 240 ? [0, x, c] : h < 300 ? [x, 0, c] : [c, 0, x];
    return rgb.map(function (v) { return Math.round((v + m) * 255); }).join(',');
  }

  var tintShown = null;
  function applyTint(t) {
    tintShown = t.bg + ' / ' + t.fill;
    $('dock').style.backgroundColor = 'rgba(' + t.bg + ',' + (TV ? '.94' : '.72') + ')';
    $('p-jam').style.backgroundColor = 'rgba(' + t.bg + ',.55)';
    // every Home bar (the hero's line, the dock's line, the hero's eq) reads it; CSS fades it between songs
    $('app').style.setProperty('--tint-fill', 'rgb(' + t.fill + ')');
  }

  // ---------- a while on Home with nothing pressed while music plays: the full-screen player opens ----------
  var lastInput = Date.now();
  ['keydown', 'mousedown', 'mousemove', 'wheel'].forEach(function (type) {
    document.addEventListener(type, function () { lastInput = Date.now(); }, { capture: true, passive: true });
  });
  // coming back to the app counts as input, or the player would open at once after a long while away
  document.addEventListener('visibilitychange', function () { if (!document.hidden) lastInput = Date.now(); });
  document.addEventListener('webOSRelaunch', function () { lastInput = Date.now(); });
  setInterval(function () {
    if (player.open || benching || view !== 'home' || document.hidden || !running()) return;
    if (wizard.open || !set.idle_player || Date.now() - lastInput < set.idle_player * 60000) return;
    openPlayer(heroVisible ? $('hero-art') : $('dock-art'));
    report('ui: opened the player after ' + set.idle_player + ' min idle on Home');
  }, 5000);

  // ---------- "Up next": the next track, shown once per track in its last 15 s ----------
  var UPNEXT_AT = 15000, UPNEXT_FOR = 9000;
  var upnext = { shownFor: null, timer: null };
  function checkUpNext(pos) {
    var next = status && status.next;
    var key = next && currentId() ? currentId() + '>' + next.id : null;
    if (!key) { hideUpNext(); return; }
    var left = (status.duration_ms || 0) - pos;
    if (!set.upnext || !running() || !status.duration_ms || left > UPNEXT_AT || left < 1500 || upnext.shownFor === key) return;
    upnext.shownFor = key;
    showUpNext(next, UPNEXT_FOR);
  }

  function showUpNext(next, ms) {
    $('un-art').style.backgroundImage = cssUrl(sized(next.cover, 'medium'));
    $('un-title').textContent = next.name;
    $('un-artist').textContent = next.artists;
    $('upnext').classList.add('show');
    document.body.classList.add('upnext-on');
    clearTimeout(upnext.timer);
    upnext.timer = setTimeout(hideUpNext, ms);
  }

  function hideUpNext() { clearTimeout(upnext.timer); $('upnext').classList.remove('show'); document.body.classList.remove('upnext-on'); }

  // Progress bars are scaled, not resized, so a tick never lays the page out again.
  function bar(el, ratio) { el.style.transform = 'scaleX(' + Math.max(0, Math.min(1, ratio)).toFixed(4) + ')'; }

  function tick() {
    if (!playing()) return;
    var pos = position();
    var dur = status.duration_ms || 0;
    var ratio = dur ? pos / dur : 0;
    var text = clock(pos);
    checkUpNext(pos);
    if (player.open) {
      if (!seekDrag.active) {
        if ($('p-pos').textContent !== text) $('p-pos').textContent = text;
        bar($('p-seek-fill'), ratio);
        $('p-seek-knob').style.left = (ratio * 100).toFixed(2) + '%';
      }
      return;
    }
    if ($('hero-pos').textContent !== text) $('hero-pos').textContent = text;
    bar($('hero-fill'), ratio);
    bar($('dock-fill'), ratio);
  }
  setInterval(tick, 250);

  function connect() {
    var ws;
    try { ws = new WebSocket('ws://' + (FROM_APP ? '127.0.0.1:8961' : location.host) + '/ws' + (secret ? '?key=' + secret : '')); }
    catch (e) { setTimeout(connect, 3000); return; }
    ws.onopen = function () { online(true); };
    ws.onmessage = function (m) {
      var msg;
      try { msg = JSON.parse(m.data); } catch (e) { return; }
      if (msg && msg.perf) bench(msg.perf);
      // a play started from another device opens the player only while the app is on screen
      else if (msg && msg.open === 'player') { if (!document.hidden) showPlayer(); }
      else if (msg && msg.list) listChanged(msg.list);
      else if (msg && msg.toast) toast(msg.toast, 6000);
      else if (msg && msg.settings) applySettings(msg.settings);
      else render(msg);
    };
    // without the socket, poll the state so the UI keeps moving; api() raises the offline screen
    ws.onclose = function () { api('state').then(render).catch(function () {}); setTimeout(connect, 2000); };
  }

  // ---------- hero ----------
  function renderHero(changed) {
    var hero = $('hero');
    var art;
    var cls = 'hero';
    if (playing()) {
      var t = status.track;
      cls += ' playing' + (running() ? '' : ' paused');
      setText($('hero-kicker'), remote()
        ? (running() ? 'Playing on ' : 'Paused on ') + remote().device
        : running() ? 'Now playing' : 'Paused');
      setText($('hero-title'), t.name);
      setText($('hero-artist'), t.artists);
      setText($('hero-album'), t.album);
      setText($('hero-play-label'), running() ? 'Pause' : 'Resume');
      setIcon($('hero-play-icon'), running() ? 'pause-solid' : 'play-solid');
      setText($('hero-dur'), clock(status.duration_ms));
      art = t.cover;
    } else if (featured) {
      cls += ' featured';
      var by = featured.item.subtitle || '';
      setText($('hero-kicker'), featured.section);
      setText($('hero-title'), featured.item.name);
      setText($('hero-artist'), featured.item.kind === 'album' ? by : '');
      setText($('hero-album'), featured.item.kind === 'album' || !by ? '' : 'By ' + by);
      setText($('hero-play-label'), 'Play');
      setIcon($('hero-play-icon'), 'play-solid');
      art = featured.item.cover;
    } else {
      return;
    }
    hero.className = cls;
    if (changed) replay(hero, 'swap');
    if (hero.__art !== art) {
      hero.__art = art;
      $('hero-art').style.backgroundImage = cssUrl(sized(art, 'large'));
      $('hero-glow').style.backgroundImage = cssUrl(sized(art, 'medium'));
    }
    // the ambient follows the focus; here it only moves when what plays (or is featured) changed
    if (changed && !player.open) ambientFocus();
  }

  $('hero-play').addEventListener('click', function () {
    if (playing()) post('toggle');
    else if (featured) playItem(featured.item);
  });
  $('hero-prev').addEventListener('click', function () { post('prev'); });
  $('hero-next').addEventListener('click', function () { post('next'); });
  $('hero-cover').addEventListener('click', function () {
    if (playing()) openPlayer($('hero-art'));
    else if (featured) openItem(featured.item);
  });
  $('hero-open').addEventListener('click', function () { openPlayer($('hero-art')); });

  // ---------- dock (mini player while the hero is out of view) ----------
  var heroVisible = true;
  function updateDock() {
    var on = playing() && (view !== 'home' || !heroVisible);
    $('dock').classList.toggle('off', !on);
    if (!playing()) return;
    var t = status.track;
    setText($('dock-title'), t.name);
    setText($('dock-artist'), remote() ? t.artists + ' · on ' + remote().device : t.artists);
    var dockArt = $('dock-art');
    if (dockArt.__cover !== t.cover) { dockArt.__cover = t.cover; dockArt.style.backgroundImage = cssUrl(sized(t.cover, 'medium')); }
    setIcon($('dock-toggle-icon'), running() ? 'pause-solid' : 'play-solid');
  }
  if ('IntersectionObserver' in window) {
    new IntersectionObserver(function (entries) {
      heroVisible = entries[0].intersectionRatio > 0.25;
      document.body.classList.toggle('hero-away', entries[0].intersectionRatio === 0);
      updateDock();
    }, { root: $('main'), threshold: [0, 0.25, 0.5] }).observe($('hero'));
  }
  $('dock-open').addEventListener('click', function () { openPlayer($('dock-art')); });
  $('dock-prev').addEventListener('click', function () { post('prev'); });
  $('dock-next').addEventListener('click', function () { post('next'); });
  $('dock-toggle').addEventListener('click', function () { post('toggle'); });

  // ---------- track rows ----------
  // Renders `tracks` into `box` a chunk at a time; reaching the end of a chunk draws the next.
  // The first FIRST_ROWS go in at once, the rest of the first chunk right after that frame.
  function trackList(box, tracks, onPick, opts) {
    opts = opts || {};
    box.innerHTML = '';
    // the queue's box keeps its own class: it scrolls in the player, the pages scroll as a whole
    box.className = box.id === 'q-list' ? 'q-list tracklist' : 'tracklist';
    box.style.height = '';
    box.__ensure = null;
    var drawn = 0;
    var token = {};
    box.__list = token;
    function more(upto) {
      var end = Math.min(tracks.length, upto || drawn + CHUNK);
      if (end <= drawn) return;
      var rows = document.createDocumentFragment();
      var made = [];
      for (var i = drawn; i < end; i++) { var el = row(tracks[i], i); made.push(el); rows.appendChild(el); }
      box.appendChild(rows);
      drawn = end;
      // the covers go in once the rows are on screen: drawn with them they held a page ~50 ms on the TV
      afterFrame(function () {
        made.forEach(function (el) { if (el.__thumb) el.__thumb.style.backgroundImage = cssUrl(sized(el.__track.cover, 'small')); });
      });
      var tail = box.querySelector('.list-more');
      if (tail) tail.parentNode.removeChild(tail);
      if (drawn < tracks.length) box.appendChild(h('div', { class: 'list-more', text: (tracks.length - drawn) + ' more' }));
    }
    function row(t, i) {
      var thumb = opts.thumbs === false ? null : h('span', { class: 'thumb' });
      var el = h('button', { class: 'trk focusable' }, [
        h('span', { class: 'n' }, [h('span', { class: 'num', text: String((opts.offset || 0) + i + 1) }), h('span', { class: 'eqs' }, [h('i'), h('i'), h('i')])]),
        thumb,
        h('span', { class: 'tt' }, [h('b', { text: t.name }), h('i', { text: t.artists })]),
        opts.album === false ? null : h('span', { class: 'al', text: t.album }),
        h('span', { class: 'du', text: clock(t.duration_ms) })
      ]);
      el.__track = t;
      el.__thumb = thumb;
      el.__index = i;
      el.__more = function () { if (i >= drawn - 12 && drawn < tracks.length) more(); };
      el.addEventListener('click', function () { onPick(i, t, el); });
      if (playing() && t.id === currentId()) el.classList.add('now');
      return el;
    }
    if (tracks.length > WINDOW_MIN) { windowed(box, tracks, row, token); return; }
    more(Math.max(FIRST_ROWS, opts.first || 0));
    if (drawn < Math.min(tracks.length, CHUNK)) afterFrame(function () { if (box.__list === token) more(CHUNK); });
  }

  // A long list (Liked Songs, a big playlist) keeps only ~60 rows around the focus, or around what
  // is on screen while the pointer scrolls, in a box as tall as every row: each row sits at its own
  // place, so the scroll and the D-pad (which steps to the next row in the page) stay as they were.
  // `box.__ensure(i)` draws the rows around row i.
  var WINDOW_MIN = 150, WINDOW_BEFORE = 20, WINDOW_AFTER = 40, WINDOW_EDGE = 8, ROW_STRIDE = 88, ROW_TOP = 10;
  function windowed(box, tracks, row, token) {
    box.classList.add('windowed');
    box.style.height = (ROW_TOP + tracks.length * ROW_STRIDE) + 'px';
    var shown = {};      // index -> row
    var from = 0, to = 0;
    function draw(a, b) {
      var keep = document.activeElement;
      Object.keys(shown).forEach(function (k) {
        var i = +k;
        if ((i < a || i >= b) && shown[i] !== keep) { box.removeChild(shown[i]); delete shown[i]; }
      });
      var made = [];
      for (var i = a; i < b; i++) {
        if (shown[i]) continue;
        var el = row(tracks[i], i);
        el.style.top = (ROW_TOP + i * ROW_STRIDE) + 'px';
        el.__more = ensureAt(i);
        box.insertBefore(el, after(i));
        shown[i] = el;
        made.push(el);
      }
      from = a; to = b;
      afterFrame(function () {
        made.forEach(function (el) { if (el.__thumb && el.isConnected) el.__thumb.style.backgroundImage = cssUrl(sized(el.__track.cover, 'small')); });
      });
    }
    // the first drawn row after index i, to keep the rows in the page in list order
    function after(i) {
      var next = null, at = Infinity;
      Object.keys(shown).forEach(function (k) { if (+k > i && +k < at) { at = +k; next = shown[k]; } });
      return next;
    }
    function ensure(i) {
      if (box.__list !== token) return;
      i = Math.max(0, Math.min(tracks.length - 1, i));
      var nearStart = i - from < WINDOW_EDGE && from > 0;
      var nearEnd = to - i <= WINDOW_EDGE && to < tracks.length;
      if (i >= from && i < to && !nearStart && !nearEnd) return;
      draw(Math.max(0, i - WINDOW_BEFORE), Math.min(tracks.length, i + WINDOW_AFTER));
    }
    function ensureAt(i) { return function () { ensure(i); }; }
    box.__ensure = ensure;
    draw(0, Math.min(tracks.length, FIRST_ROWS));
    afterFrame(function () { if (box.__list === token) draw(0, Math.min(tracks.length, WINDOW_AFTER)); });
  }

  // the pointer scrolls a long list: the rows around the middle of the screen are drawn
  var windowTick = false;
  $('main').addEventListener('scroll', function () {
    var box = $('d-list');
    if (windowTick || view !== 'detail' || !box.__ensure) return;
    windowTick = true;
    requestAnimationFrame(function () {
      windowTick = false;
      if (!box.__ensure) return;
      var scale = parseFloat(getComputedStyle($('app')).getPropertyValue('--s')) || 1;
      var m = $('main').getBoundingClientRect(), b = box.getBoundingClientRect();
      box.__ensure(Math.floor(((m.top + m.height / 2 - b.top) / scale - ROW_TOP) / ROW_STRIDE));
    });
  }, { passive: true });

  // Runs `fn` once the frame being prepared is on screen.
  function afterFrame(fn) { requestAnimationFrame(function () { setTimeout(fn, 0); }); }

  // ---------- ghosts: grey stand-ins shaped like the rows and cards they wait for ----------
  // The whole block breathes (one opacity animation on one layer) and goes away with it.
  var GHOST_W = [38, 52, 31, 45, 27, 41, 34, 48];
  function skBar(width) { return h('span', { class: 'sk-bar', style: width ? 'width:' + width + '%' : '' }); }
  function ghostRows(n, opts) {
    opts = opts || {};
    // with `opts.cls` the rows go inside a block that breathes already
    var box = h('div', { class: opts.cls || 'ghosts' });
    for (var i = 0; i < n; i++) {
      box.appendChild(h('div', { class: 'trk sk' }, [
        h('span', { class: 'n' }, [skBar()]),
        opts.thumbs === false ? null : h('span', { class: 'thumb' }),
        h('span', { class: 'tt' }, [skBar(GHOST_W[i % GHOST_W.length]), skBar(GHOST_W[(i + 3) % GHOST_W.length] * 0.6)]),
        opts.album === false ? null : h('span', { class: 'al' }, [skBar(GHOST_W[(i + 5) % GHOST_W.length] + 10)]),
        h('span', { class: 'du' }, [skBar()])
      ]));
    }
    return box;
  }

  function ghostCards(n, round) {
    var r = h('div', { class: 'row' });
    for (var i = 0; i < n; i++) r.appendChild(h('div', { class: 'card' + (round ? ' round-art' : '') }, [h('div', { class: 'art' }), h('div', { class: 'title' })]));
    return h('div', { class: 'section skeleton' }, [h('h2'), r]);
  }

  function ghostTitle() { return h('div', { class: 'results-title' }, [h('span', { class: 'sk-bar sk-head' })]); }

  // ---------- track lists: read once a minute at most, and ahead of time when a card keeps the focus ----------
  var LIST_FRESH = 60000, PREFETCH_AFTER = 200;
  var lists = {};          // api path -> { at, p }
  var prefetchTimer = null;
  function listPath(item) { return item.kind === 'liked' ? 'liked' : item.kind + '/' + encodeURIComponent(item.id); }

  // The list at `path`, the one already asked for when it is younger than `maxAge` (default a minute).
  function getList(path, maxAge) {
    var hit = lists[path];
    if (hit && Date.now() - hit.at < (maxAge || LIST_FRESH)) return hit.p;
    var keys = Object.keys(lists);
    if (keys.length > 24) keys.forEach(function (k) { if (Date.now() - lists[k].at >= LIST_FRESH) delete lists[k]; });
    var entry = { at: Date.now(), p: null, timing: {} };
    entry.p = api(path, entry.timing).catch(function (e) { if (lists[path] === entry) delete lists[path]; throw e; });
    lists[path] = entry;
    return entry.p;
  }

  // sonorad read a list again and it changed: forget it, and draw it again if its page is up,
  // keeping the scroll and, when its element is still there, the focus
  function listChanged(path) {
    var shelf = { playlists: 'library-grid', albums: 'albums-grid', artists: 'artists-grid' }[path];
    if (shelf) { loadShelf(shelf, true); return; }
    delete lists[path];
    if (path === 'liked') infos = {};
    if (view !== 'detail' || !detail.item || listPath(detail.item) !== path) return;
    var item = detail.item;
    getList(path).then(function (data) {
      if (detail.item !== item) return;
      var box = $('d-list'), had = document.activeElement, scroll = $('main').scrollTop;
      // the row that has the focus, or gets it back once the menu or the player over the page closes
      var held = [had, menu.open && menu.from, player.open && player.returnFocus].filter(function (el) { return el && box.contains(el); })[0];
      var key = focusKey(held);
      if (held && held.__track && item.kind !== 'artist') {
        // its song may be further up or down now, and the scroll goes with it; gone, the next one has its place
        var at = placeOf(data, held.__index, held.__track.id);
        if (at < 0) at = Math.min(held.__index, data.length - 1);
        else scroll += (at - held.__index) * ROW_STRIDE;
        key = 'trk:' + at;
      }
      // as many rows as were drawn, at once, so the scroll and the focused row are there to go back to
      var drawn = box.querySelectorAll('.trk').length;
      if (item.kind === 'artist') renderArtist(item, data); else renderTracks(item, data, drawn);
      $('main').scrollTop = scroll;
      if (key && key.indexOf('trk:') === 0 && box.__ensure) box.__ensure(+key.slice(4));
      var now = byKey(key) || $('d-play');
      if (menu.open && menu.from === held) menu.from = now;
      if (player.open && player.returnFocus === held) player.returnFocus = now;
      if (!had || !had.isConnected) focus(now, true);
      report('ui: ' + path + ' changed, drawn again');
    }).catch(function () { /* the page keeps what it shows */ });
  }

  // Where the song `id` is in `tracks`, the closest to row `i`; -1 when it is gone.
  function placeOf(tracks, i, id) {
    var best = -1;
    tracks.forEach(function (t, k) { if (t.id === id && (best < 0 || Math.abs(k - i) < Math.abs(best - i))) best = k; });
    return best;
  }

  function prefetch(item) {
    clearTimeout(prefetchTimer);
    if (!item || !/^(playlist|album|artist|liked|genre)$/.test(item.kind)) return;
    prefetchTimer = setTimeout(function () { getList(listPath(item)).catch(function () {}); }, PREFETCH_AFTER);
  }

  function markNow() {
    var id = currentId();
    each(document.querySelectorAll('.trk'), function (el) {
      el.classList.toggle('now', !!id && el.__track && el.__track.id === id && playing());
    });
  }

  // ---------- detail pages ----------
  var detail = { item: null, tracks: [], count: 0 };
  var KIND = { playlist: 'Playlist', album: 'Album', artist: 'Artist', liked: 'Playlist', radio: 'Song radio' };

  // `opts.back` is the Back stack entry a page is drawn again for: its scroll and focus come back.
  function openItem(item, opts) {
    opts = opts || {};
    if (item.kind === 'track') { playItem(item); return; }
    if (item.kind === 'genre') { openGenre(item); return; }
    // from one page to another (an artist's album): Back draws the first one again
    if (view === 'detail' && detail.item && !opts.back) {
      stack.push({ view: 'detail', item: detail.item, scroll: $('main').scrollTop, focusKey: focusKey(document.activeElement) });
    }
    detail = { item: item, tracks: [], count: 0 };
    var art = $('d-art');
    art.className = 'd-art' + (item.kind === 'artist' ? ' round-art' : '') + (item.kind === 'liked' ? ' liked-art' : '');
    art.innerHTML = '';
    if (item.kind === 'liked') { art.style.backgroundImage = ''; art.appendChild(icon('heart-solid')); }
    else art.style.backgroundImage = cssUrl(sized(item.cover, 'large'));
    $('d-kind').textContent = item.kind === 'radio' && item.id.indexOf(':') > 0 ? 'Radio' : KIND[item.kind] || '';
    $('d-title').textContent = item.name;
    $('d-sub').textContent = item.kind === 'artist' ? '' : item.by !== undefined ? item.by : item.subtitle || '';
    var box = $('d-list');
    forgetCards(box);
    box.innerHTML = '';
    box.__list = null;
    if (item.kind === 'artist') {
      box.className = 'artist-page';
      box.appendChild(h('div', { class: 'ghosts' }, [ghostTitle(), ghostRows(ARTIST_TOP, { cls: 'tracklist' })]));
      box.appendChild(ghostCards(6));
    } else {
      box.className = 'tracklist';
      box.appendChild(ghostRows(8, { thumbs: item.kind !== 'album', album: item.kind !== 'album' }));
    }
    var t0 = Date.now(), ghosts = 0;
    drawSave();
    if (opts.back) $('main').scrollTop = 0; else show('detail', true);
    focus($('d-play'), !!opts.back);
    ambient(item.cover);
    afterFrame(function () { ghosts = Date.now() - t0; });
    getList(listPath(item), opts.back ? Infinity : 0).then(function (data) {
      if (detail.item !== item) return;
      var t1 = Date.now();
      var n = item.kind === 'artist' ? renderArtist(item, data) : renderTracks(item, data);
      if (opts.back) {
        $('main').scrollTop = opts.back.scroll;
        focus(byKey(opts.back.focusKey) || $('d-play'), true);
      }
      var t2 = Date.now();
      afterFrame(function () {
        lastOpen = { total: Date.now() - t0 };
        var asked = lists[listPath(item)];
        var how = asked && asked.timing && asked.timing.kb ? ' (wait ' + asked.timing.wait + ', read+parse ' + asked.timing.parse + ' of ' + asked.timing.kb + ' kB)' : '';
        report('ui: opened ' + item.kind + ' (' + n + ' songs): ghosts on screen ' + (ghosts || '-') + ' ms, data ' + (t1 - t0) + ' ms' + how + ', rows ' + (t2 - t1) + ' ms, on screen ' + (Date.now() - t0) + ' ms');
      });
    }).catch(function (e) {
      if (detail.item !== item) return;
      box.innerHTML = '';
      box.className = 'tracklist';
      box.appendChild(h('div', { class: 'empty', text: 'Could not load the songs: ' + e.message }));
    });
  }

  var lastOpen = null;   // how long the last page took to be on screen, for the bench
  function songs(n) { return n + (n === 1 ? ' song' : ' songs'); }

  // A playlist, an album or Liked Songs: every song, a chunk at a time. Answers how many.
  // `first`: how many rows to draw at once, when more than FIRST_ROWS.
  function renderTracks(item, tracks, first) {
    var box = $('d-list');
    detail.tracks = tracks;
    detail.count = tracks.length;
    // `by` (who made a library playlist) stands in for a subtitle that counts songs already
    var by = item.kind === 'liked' ? '' : item.by !== undefined ? item.by : item.subtitle;
    $('d-sub').textContent = (by ? by + ', ' : '') + songs(tracks.length);
    if (!tracks.length) { box.innerHTML = ''; box.appendChild(h('div', { class: 'empty', text: 'Nothing playable here.' })); return 0; }
    // picking a song plays it and opens the full-screen player, the cover flying from its row
    trackList(box, tracks, function (i, t, el) {
      playFrom(item, i, false, el.querySelector('.thumb') || $('d-art'), t);
    }, { thumbs: item.kind !== 'album' && !tune.noThumbs, album: item.kind !== 'album', first: first });
    return tracks.length;
  }

  // An artist: the most played songs, then their own albums, the most popular first.
  // The songs are the first of what Play queues, so a row plays the artist from that song.
  function renderArtist(item, page) {
    var box = $('d-list');
    forgetCards(box);
    box.innerHTML = '';
    box.className = 'artist-page';
    detail.tracks = page.top;
    detail.count = page.count;
    $('d-sub').textContent = songs(page.count) + (page.listeners ? ', ' + people(page.listeners) + ' monthly listeners' : '');
    if (!page.top.length && !page.albums.length) { box.appendChild(h('div', { class: 'empty', text: 'Nothing playable here.' })); return 0; }
    if (page.top.length) {
      box.appendChild(h('div', { class: 'results-title', text: 'Popular' }));
      var list = h('div');
      box.appendChild(list);
      trackList(list, page.top, function (i, t, el) {
        playFrom(item, i, false, el.querySelector('.thumb') || $('d-art'), t);
      }, { album: true });
    }
    if (page.albums.length) {
      box.appendChild(h('div', { class: 'results-title', text: 'Albums' }));
      var grid = h('div', { class: 'grid' });
      page.albums.forEach(function (a) {
        var what = a.kind === 'ep' ? 'EP' : 'Album';
        grid.appendChild(card({ kind: 'album', id: a.id, name: a.name, by: item.name, subtitle: a.year ? a.year + ' \u00b7 ' + what : what, cover: a.cover }, true));
      });
      box.appendChild(grid);
    }
    if (page.bio) {
      box.appendChild(h('div', { class: 'results-title', text: 'About' }));
      var bio = h('button', { class: 'bio focusable' }, [h('span', { text: page.bio })]);
      bio.addEventListener('click', function () { bio.classList.toggle('open'); focus(bio); });
      box.appendChild(bio);
    }
    return page.count;
  }

  // 1234567 as "1.2 million", 45678 as "45,678".
  function people(n) {
    if (n >= 1e6) return (n / 1e6).toFixed(n < 1e7 ? 1 : 0).replace('.0', '') + ' million';
    return String(n).replace(/\B(?=(\d{3})+$)/g, ',');
  }

  // What names a focused element across a redraw of its page, for the Back stack.
  function focusKey(el) {
    if (!el) return null;
    if (el.__item) return 'card:' + el.__item.kind + ':' + el.__item.id;
    if (el.__track) return 'trk:' + el.__index;
    return el.id ? '#' + el.id : null;
  }

  function byKey(key) {
    if (!key) return null;
    if (key.charAt(0) === '#') return $(key.slice(1));
    var found = null;
    each(document.querySelectorAll('#d-list .focusable'), function (el) { if (!found && focusKey(el) === key) found = el; });
    return found;
  }

  // `from`, when given, is where the cover flies from into the full-screen player once it plays.
  // `track` is the song shown at `index`: sonorad's list may have changed since this page was drawn.
  // Shuffle goes with the play; asked for on its own it went to the phone while that played.
  function playFrom(item, index, shuffle, from, track) {
    post('play?kind=' + encodeURIComponent(item.kind) + '&id=' + encodeURIComponent(item.id || '') + '&index=' + index +
      (track ? '&track=' + encodeURIComponent(track.id) : '') + '&shuffle=' + !!shuffle)
      .then(function (s) { if (from && s) openPlayer(from); });
  }

  $('d-play').addEventListener('click', function () { if (detail.item) playFrom(detail.item, 0, false); });
  $('d-shuffle').addEventListener('click', function () {
    if (!detail.item) return;
    var n = detail.count || detail.tracks.length;
    playFrom(detail.item, n ? Math.floor(Math.random() * n) : 0, true);
  });

  // ---------- cards ----------
  // `lazy`: the cover loads when the card nears the screen (a grid of a hundred cards); 'row': its
  // row paints it (see `row`). A playlist without a picture shows `item.covers` as a 2x2 mosaic.
  function card(item, lazy) {
    var mosaic = !item.cover && item.covers && item.covers.length >= MOSAIC;
    var cover = sized(item.cover || (item.covers && item.covers[0]), 'medium');
    var art = h('div', { class: 'art' + (item.kind === 'liked' ? ' liked-art' : '') + (mosaic ? ' mosaic' : '') });
    if (item.kind === 'liked') art.appendChild(icon('heart-solid'));
    if (mosaic) item.covers.slice(0, MOSAIC).forEach(function () { art.appendChild(h('i')); });
    var glow = item.kind === 'liked' ? null : h('div', { class: 'glow' });
    var el = h('button', { class: 'card focusable' + (item.kind === 'artist' ? ' round-art' : '') }, [
      glow,
      art,
      h('div', { class: 'title', text: item.name }),
      h('div', { class: 'sub', text: item.subtitle || '' })
    ]);
    el.__item = item;
    el.__paint = function () {
      if (item.kind === 'liked') return;
      if (mosaic) each(art.children, function (tile, i) { tile.style.backgroundImage = cssUrl(sized(item.covers[i], 'medium')); });
      else art.style.backgroundImage = cssUrl(cover);
      glow.style.backgroundImage = cssUrl(cover);
    };
    // a 'row' card is painted by its row
    if (lazy !== 'row') { if (lazy && lazyCovers) lazyCovers.observe(el); else el.__paint(); }
    el.addEventListener('click', function () {
      replay(el, 'pressed');
      setTimeout(function () { el.classList.remove('pressed'); }, 160);
      openItem(item);
    });
    return el;
  }

  // Cards of a long grid get their covers once near the screen (600 px ahead): the library's
  // hundred-odd covers all at once kept the TV busy for seconds.
  var MOSAIC = 4;
  var lazyCovers = 'IntersectionObserver' in window ? new IntersectionObserver(function (entries) {
    entries.forEach(function (e) {
      if (!e.isIntersecting) return;
      lazyCovers.unobserve(e.target);
      e.target.__paint();
    });
  }, { root: $('main'), rootMargin: '600px 0px' }) : null;

  // Cards about to be dropped stop being watched (the observer would keep them alive).
  function forgetCards(box) {
    if (lazyCovers) each(box.querySelectorAll('.card'), function (el) { lazyCovers.unobserve(el); });
  }

  function playItem(item) {
    if (item.kind === 'genre') { openGenre(item); return; }
    toast('Starting ' + item.name);
    post('play?kind=' + encodeURIComponent(item.kind) + '&id=' + encodeURIComponent(item.id || ''));
  }

  // A row's covers all load once it is a screen away (1100 px), so moving along it never shows a gap
  // and the D-pad does not wait on decoding (500 px put it in the middle of the moves), while the rows
  // far down Home (two hundred covers, ~70 MB decoded) wait until scrolled towards.
  function row(title, items) {
    var r = h('div', { class: 'row' });
    items.forEach(function (item) { r.appendChild(card(item, 'row')); });
    var section = h('div', { class: 'section' }, [h('h2', { text: title }), r]);
    if (lazyRows) lazyRows.observe(section); else paintRow(section);
    return section;
  }

  function paintRow(section) {
    section.__painted = true;
    each(section.querySelectorAll('.card'), function (el) { if (el.__paint) el.__paint(); });
  }

  var lazyRows = 'IntersectionObserver' in window ? new IntersectionObserver(function (entries) {
    entries.forEach(function (e) {
      if (!e.isIntersecting) return;
      lazyRows.unobserve(e.target);
      paintRow(e.target);
    });
  }, { root: $('main'), rootMargin: '1100px 0px' }) : null;

  // ---------- home ----------
  var homeLoaded = false, homeShownOnce = false;
  var HOME_FIRST = 3;   // rows whose cards are built at once; the others as they near the screen
  function skeleton(box) {
    forgetRows(box);
    box.innerHTML = '';
    for (var s = 0; s < 2; s++) box.appendChild(ghostCards(7));
  }

  // Home's and a genre page's rows, windowed like long song lists: every heading is there at once, but
  // only a row near the screen holds its cards (the first HOME_FIRST at once, the others when they come
  // within ROW_WINDOW of it); one further away is emptied to its fixed height and drops its layer, so
  // the TV keeps ~6 of Home's 16 rows of covers instead of all of them. A row keeps its sideways scroll.
  var ROW_WINDOW = '800px 0px';
  var rowWindow = 'IntersectionObserver' in window ? new IntersectionObserver(function (entries) {
    entries.forEach(function (e) {
      if (e.isIntersecting) buildRow(e.target);
      // a page that is hidden reports every row away: they stay, so Back finds the focused card again
      else if (e.boundingClientRect.height) dropRow(e.target);
    });
  }, { root: $('main'), rootMargin: ROW_WINDOW }) : null;

  function drawRows(box, sections) {
    sections.forEach(function (section, i) {
      var r = h('div', { class: 'row' });
      var el = h('div', { class: 'section windowed' }, [h('h2', { text: section.title }), r]);
      el.__items = section.items;
      box.appendChild(el);
      if (i < HOME_FIRST || !rowWindow) buildRow(el);
      if (rowWindow) rowWindow.observe(el);
    });
  }

  function buildRow(section) {
    if (section.__built) return;
    section.__built = true;
    var r = section.querySelector('.row');
    section.__items.forEach(function (item) {
      var c = card(item, 'row');
      r.appendChild(c);
      c.__paint();
    });
    r.classList.add('built');
    if (section.__left) r.scrollLeft = section.__left;
  }

  function dropRow(section) {
    if (!section.__built || section.contains(document.activeElement)) return;
    var r = section.querySelector('.row');
    section.__left = r.scrollLeft;
    section.__built = false;
    r.classList.remove('built');
    r.innerHTML = '';
  }

  // The card of a windowed page that `key` (focusKey) names, its row built first if it was emptied.
  function rowCard(box, key) {
    var found = null;
    if (!key) return null;
    each(box.querySelectorAll('.section.windowed'), function (section) {
      if (found || !section.__items) return;
      var has = section.__items.some(function (item) { return 'card:' + item.kind + ':' + item.id === key; });
      if (!has) return;
      buildRow(section);
      each(section.querySelectorAll('.card'), function (el) { if (!found && focusKey(el) === key) found = el; });
    });
    return found;
  }

  // Rows about to be dropped stop being watched, like cards (the observers would keep them alive).
  function forgetRows(box) {
    each(box.querySelectorAll('.section'), function (section) {
      if (lazyRows) lazyRows.unobserve(section);
      if (rowWindow) rowWindow.unobserve(section);
    });
    forgetCards(box);
  }

  var homeAskedAt = -1;
  // Home that did not load is asked for again by itself, less and less often.
  var HOME_AGAIN = [3000, 6000, 12000, 30000];
  var homeTries = 0, homeTimer = null;
  function loadHome() {
    clearTimeout(homeTimer);
    if (homeAskedAt < 0 && window.performance && performance.timing) homeAskedAt = Date.now() - performance.timing.navigationStart;
    skeleton($('sections'));
    var asked = Date.now();
    return api('home').then(function (sections) {
      var data = Date.now() - asked;
      homeLoaded = true;
      homeTries = 0;
      var box = $('sections');
      box.innerHTML = '';
      // new rows rise in by themselves under .reveal (replaying the class forced a layout)
      box.classList.add('reveal');
      sections.forEach(function (section) {
        if (!featured && section.items.length) featured = { item: section.items[0], section: section.title };
      });
      drawRows(box, sections);
      var built = Date.now() - asked - data;
      renderHero(!playing());
      if (!homeShownOnce) {
        homeShownOnce = true;
        homeDrawnAt = Date.now();
        splashReady();
        var pt = window.performance && performance.timing;
        var drawn = pt ? Date.now() - pt.navigationStart : -1;
        afterFrame(function () {
          if (!pt) return;
          var fonts = document.fonts && document.fonts.status;
          // where the home request's time went, and what else the page asked for before it
          var all = performance.getEntriesByType ? performance.getEntriesByType('resource') : [];
          var homeAsk = all.filter(function (e) { return /\/api\/home$/.test(e.name); })[0];
          var before = homeAsk ? all.filter(function (e) { return e.startTime <= homeAsk.startTime; }) : [];
          var net = homeAsk ? ' [home request: waited for a connection ' + Math.round(homeAsk.requestStart - homeAsk.startTime) + ', server ' + Math.round(homeAsk.responseStart - homeAsk.requestStart) +
            ', body ' + Math.round(homeAsk.responseEnd - homeAsk.responseStart) + ' ms, in at ' + Math.round(homeAsk.responseEnd) + ' ms, after ' + before.length + ' files]' : '';
          report('ui: started, home on screen ' + (Date.now() - pt.navigationStart) + ' ms after the page was asked for: html ' + (pt.responseEnd - pt.navigationStart) +
            ', dom ready ' + (pt.domContentLoadedEventEnd - pt.navigationStart) + ', home asked ' + homeAskedAt + ' (data ' + data + ', rows ' + built + '), home drawn ' + drawn + ' ms, fonts ' + fonts + net);
        });
      }
      // the library and the genres are read while Home is looked at, so their tabs open at once
      setTimeout(function () { loadLibrary(); }, 1500);
      setTimeout(function () { loadGenres(); }, 2500);
      if (!document.activeElement || document.activeElement === document.body) focus($('hero-play'));
    }).catch(function (e) {
      // with sonorad away, its coming back asks (online())
      if (!reachable) { $('sections').innerHTML = ''; return; }
      if (!homeTries) toast('Home did not load, trying again: ' + e.message);
      homeTimer = setTimeout(function () { if (!homeLoaded) loadHome(); }, HOME_AGAIN[Math.min(homeTries++, HOME_AGAIN.length - 1)]);
    });
  }

  // ---------- library: playlists, saved albums and followed artists, a shelf each ----------
  // They are read once in the background after Home (so the tab opens at once) and again when sonorad
  // says they changed; ghosts stand in while the first read is out.
  var LIKED = { kind: 'liked', id: '', name: 'Liked Songs', subtitle: 'Playlist', cover: null };
  var ownLists = {};      // the playlists of the listener's that take songs, by id -> name
  var savedAlbums = {};   // the saved albums, by id
  var followed = {};      // the followed artists, by id
  var shelves = {
    'library-grid': {
      path: 'playlists', name: 'Playlists', loaded: false, ask: null, lead: [LIKED],
      items: function (lists) {
        ownLists = {};
        return lists.map(function (p) {
          if (p.editable) ownLists[p.id] = p.name;
          return { kind: 'playlist', id: p.id, name: p.name, by: p.owner, subtitle: p.owner + (p.track_count ? ', ' + p.track_count + ' songs' : ''), cover: p.cover, covers: p.covers };
        });
      }
    },
    'albums-grid': {
      path: 'albums', name: 'Albums', loaded: false, ask: null, lead: [], none: 'No saved albums yet. Open an album and press Save.',
      items: function (albums) {
        savedAlbums = {};
        return albums.map(function (a) {
          savedAlbums[a.id] = true;
          return { kind: 'album', id: a.id, name: a.name, subtitle: a.artists, cover: a.cover };
        });
      }
    },
    'artists-grid': {
      path: 'artists', name: 'Artists', loaded: false, ask: null, lead: [], none: 'You follow no artists yet. Open one and press Follow.',
      items: function (artists) {
        followed = {};
        return artists.map(function (a) { followed[a.id] = true; return artistItem(a); });
      }
    }
  };
  var shelfOn = 'library-grid';

  function loadShelf(id, again) {
    var shelf = shelves[id], grid = $(id);
    if ((shelf.loaded && !again) || shelf.ask) { if (shelf.ask && again) shelf.stale = true; return; }
    if (!shelf.loaded) {
      grid.innerHTML = '';
      shelf.lead.forEach(function (item) { grid.appendChild(card(item)); });
      for (var i = shelf.lead.length; i < 12; i++) grid.appendChild(h('div', { class: 'card skeleton' }, [h('div', { class: 'art' }), h('div', { class: 'title' })]));
    }
    shelf.ask = api(shelf.path).then(function (list) {
      shelf.ask = null;
      shelf.loaded = true;
      drawShelf(grid, shelf, shelf.items(list));
      if (shelf.stale) { shelf.stale = false; loadShelf(id, true); }
      drawSave();
    }, function (e) {
      shelf.ask = null;
      if (!shelf.loaded) { grid.innerHTML = ''; shelf.lead.forEach(function (item) { grid.appendChild(card(item)); }); }
      if (view === 'library' && shelfOn === id) toast(shelf.name + ' did not load: ' + e.message);
    });
  }

  function loadLibrary() { Object.keys(shelves).forEach(function (id) { loadShelf(id); }); }

  function drawShelf(grid, shelf, items) {
    var had = document.activeElement;
    var key = had && grid.contains(had) ? focusKey(had) : null;
    var scroll = $('main').scrollTop;
    forgetCards(grid);
    grid.innerHTML = '';
    shelf.lead.forEach(function (item) { grid.appendChild(card(item)); });
    items.forEach(function (item) { grid.appendChild(card(item, true)); });
    if (!grid.children.length) grid.appendChild(h('div', { class: 'empty', text: shelf.none }));
    if (!key) return;
    var found = null;
    each(grid.children, function (el) { if (!found && focusKey(el) === key) found = el; });
    if (view === 'library') $('main').scrollTop = scroll;
    if (found || view === 'library') focus(found || grid.querySelector('.card') || document.querySelector('.chip.on'), true);
  }

  each(document.querySelectorAll('.chip'), function (chip) {
    chip.addEventListener('click', function () {
      shelfOn = chip.getAttribute('data-shelf');
      each(document.querySelectorAll('.chip'), function (c) { c.classList.toggle('on', c === chip); });
      Object.keys(shelves).forEach(function (id) { $(id).classList.toggle('hidden', id !== shelfOn); });
      loadShelf(shelfOn);
    });
  });

  // An album's page: into the Library's albums or out of them. An artist's: followed or not. Both, and a
  // playlist's, have a radio.
  function drawSave() {
    var kind = detail.item ? detail.item.kind : '', id = detail.item && detail.item.id;
    var saved = kind === 'album' ? !!savedAlbums[id] : !!followed[id];
    $('d-save').classList.toggle('hidden', kind !== 'album' && kind !== 'artist');
    setText($('d-save-label'), kind === 'artist' ? (saved ? 'Following' : 'Follow') : saved ? 'Saved' : 'Save');
    setIcon($('d-save-icon'), kind === 'artist' ? (saved ? 'following' : 'follow') : saved ? 'heart-solid' : 'heart');
    $('d-radio').classList.toggle('hidden', !RADIO_OF[kind]);
  }

  var RADIO_OF = { album: 'Songs like this album', playlist: 'Songs like this playlist', artist: 'With similar artists' };
  $('d-radio').addEventListener('click', function () {
    var item = detail.item;
    openItem({ kind: 'radio', id: item.kind + ':' + item.id, name: item.name + ' Radio', by: RADIO_OF[item.kind], cover: item.cover });
  });

  $('d-save').addEventListener('click', function () {
    var item = detail.item, artist = item.kind === 'artist', kept = artist ? followed : savedAlbums, save = !kept[item.id];
    post((artist ? 'artist/follow' : 'album/save') + '?id=' + encodeURIComponent(item.id) + '&saved=' + save).then(function (s) {
      if (!s) return;
      kept = artist ? followed : savedAlbums;   // the shelf may have been read again meanwhile
      if (save) kept[item.id] = true; else delete kept[item.id];
      drawSave();
      if (artist) toast(save ? 'Following ' + item.name : 'No longer following ' + item.name);
      else toast(save ? 'Saved to your albums' : 'Removed from your albums');
    });
  });

  // ---------- genres: Search's tiles while its box is empty, and a genre's own page ----------
  // Read in the background after Home (sonorad keeps them, so it answers at once) or when Search
  // opens first. A tile wears its cover's colour; the colours are remembered, so the next start
  // draws them before the covers are in.
  var genresLoaded = false, genresAsk = null;
  var GENRE_GHOSTS = 10;
  var tileTints = (function () { try { return JSON.parse(localStorage.getItem('music.tiles') || '{}') || {}; } catch (e) { return {}; } })();
  var tileSave = null;
  function loadGenres() {
    if (genresLoaded || genresAsk) return;
    var grid = $('genre-grid');
    grid.innerHTML = '';
    var ghosts = h('div', { class: 'genre-grid ghosts' });
    for (var i = 0; i < GENRE_GHOSTS; i++) ghosts.appendChild(h('div', { class: 'genre' }));
    grid.appendChild(ghosts);
    genresAsk = api('genres').then(function (list) {
      genresAsk = null;
      genresLoaded = true;
      forgetCards(grid);
      grid.innerHTML = '';
      list.forEach(function (item) { grid.appendChild(genreTile(item)); });
      if (!list.length) grid.appendChild(h('div', { class: 'empty', text: 'No genres to browse right now.' }));
    }, function (e) {
      genresAsk = null;
      grid.innerHTML = '';
      if (view === 'search') toast('Genres did not load: ' + e.message);
    });
  }

  // A Spotify-like tile: the name top left on the cover's colour, the cover tilted in the corner.
  // It is a `.card` in a grid, so the D-pad, the prefetch and the ambient treat it like one.
  function genreTile(item) {
    var art = h('div', { class: 'g-art' });
    var el = h('button', { class: 'card genre focusable' }, [h('div', { class: 'g-name', text: item.name }), art]);
    el.__item = item;
    var known = item.cover && tileTints[item.cover];
    if (known) el.style.backgroundColor = 'rgb(' + known + ')';
    el.__paint = function () {
      if (!item.cover) return;
      art.style.backgroundImage = cssUrl(item.cover);
      if (known) return;
      tintFor(item.cover, function (t) {
        el.style.backgroundColor = 'rgb(' + t.tile + ')';
        if (t === GREY) return;
        tileTints[item.cover] = t.tile;
        clearTimeout(tileSave);
        tileSave = setTimeout(function () { try { localStorage.setItem('music.tiles', JSON.stringify(tileTints)); } catch (e) { /* not kept */ } }, 2000);
      });
    };
    if (lazyCovers) lazyCovers.observe(el); else el.__paint();
    el.addEventListener('click', function () {
      replay(el, 'pressed');
      setTimeout(function () { el.classList.remove('pressed'); }, 160);
      openGenre(item);
    });
    return el;
  }

  var genre = { item: null };
  // `opts.back` is the Back stack entry the page is drawn again for (from one genre to another).
  function openGenre(item, opts) {
    opts = opts || {};
    if (view === 'genre' && genre.item && !opts.back) {
      stack.push({ view: 'genre', genre: genre.item, scroll: $('main').scrollTop, focusKey: focusKey(document.activeElement) });
    }
    genre.item = item;
    $('g-title').textContent = item.name;
    var box = $('g-sections');
    forgetRows(box);
    box.innerHTML = '';
    box.appendChild(ghostCards(7));
    box.appendChild(ghostCards(7));
    if (opts.back) $('main').scrollTop = 0; else show('genre', true);
    // nothing on the page takes the focus until its rows are in: the tab it belongs to holds it
    var holder = activeTab();
    if (holder) focus(holder, true);
    ambient(item.cover);
    getList(listPath(item), opts.back ? Infinity : 0).then(function (page) {
      if (genre.item !== item) return;
      if (page.name) $('g-title').textContent = page.name;
      forgetRows(box);
      box.innerHTML = '';
      if (!page.sections.length) { box.appendChild(h('div', { class: 'empty', text: 'Nothing to show here yet.' })); return; }
      drawRows(box, page.sections);
      if (opts.back) {
        $('main').scrollTop = opts.back.scroll;
        focus(rowCard(box, opts.back.focusKey) || box.querySelector('.card'), true);
      } else if (!document.activeElement || document.activeElement === holder || document.activeElement === document.body) {
        focus(box.querySelector('.card'), true);
      }
    }).catch(function (e) {
      if (genre.item !== item) return;
      box.innerHTML = '';
      box.appendChild(h('div', { class: 'empty', text: 'Could not load this genre: ' + e.message }));
    });
  }

  // ---------- search ----------
  var searchTimer = null;
  var lastQuery = '';
  var SEARCH_FIRST = 6;   // the songs shown before "Show more"
  $('search-input').addEventListener('input', function () {
    clearTimeout(searchTimer);
    var q = this.value.trim();
    searchTimer = setTimeout(function () { runSearch(q); }, 450);
  });

  function runSearch(q) {
    if (q === lastQuery) return;
    lastQuery = q;
    var box = $('search-results');
    forgetRows(box);
    box.innerHTML = '';
    $('search-genres').classList.toggle('hidden', !!q);
    if (!q) { loadGenres(); return; }
    box.appendChild(h('div', { class: 'ghosts' }, [ghostTitle(), ghostRows(6, { cls: 'tracklist' })]));
    box.appendChild(ghostCards(6, true));
    box.appendChild(ghostCards(6));
    api('search?q=' + encodeURIComponent(q)).then(function (found) {
      if (q !== lastQuery) return;
      box.innerHTML = '';
      var any = false;
      if (found.tracks.length) {
        any = true;
        box.appendChild(h('div', { class: 'results-title', text: 'Songs' }));
        var list = h('div');
        box.appendChild(list);
        var pick = function (i, t, el) {
          post('play?kind=search&q=' + encodeURIComponent(q) + '&index=' + i + '&track=' + encodeURIComponent(t.id))
            .then(function (s) { if (s) openPlayer(el.querySelector('.thumb')); });
        };
        trackList(list, found.tracks.slice(0, SEARCH_FIRST), pick, { album: true });
        if (found.tracks.length > SEARCH_FIRST) {
          var more = h('button', { class: 'pill ghost show-more focusable', text: 'Show more' });
          more.addEventListener('click', function () {
            trackList(list, found.tracks, pick, { album: true, first: found.tracks.length });
            box.removeChild(more);
            focus(list.children[SEARCH_FIRST]);
          });
          box.appendChild(more);
        }
      }
      if (found.artists.length) { any = true; box.appendChild(row('Artists', found.artists.map(function (a) { return { kind: 'artist', id: a.id, name: a.name, subtitle: 'Artist', cover: a.cover }; }))); }
      if (found.albums.length) { any = true; box.appendChild(row('Albums', found.albums.map(function (a) { return { kind: 'album', id: a.id, name: a.name, subtitle: a.artists, cover: a.cover }; }))); }
      if (found.playlists.length) { any = true; box.appendChild(row('Playlists', found.playlists.map(function (p) { return { kind: 'playlist', id: p.id, name: p.name, subtitle: p.owner, cover: p.cover }; }))); }
      if (!any) box.appendChild(h('div', { class: 'empty', text: 'Nothing found for "' + q + '".' }));
    }).catch(function (e) {
      if (q !== lastQuery) return;
      lastQuery = null;   // the same words can be asked again
      box.innerHTML = '';
      box.appendChild(h('div', { class: 'empty', text: 'Search failed: ' + e.message }));
      var again = h('button', { class: 'pill ghost focusable', text: 'Try again' });
      again.addEventListener('click', function () { runSearch(q); focus($('search-input')); });
      box.appendChild(again);
    });
  }

  // ---------- full-screen player ----------
  var player = { open: false, el: $('player'), idleTimer: null, returnFocus: null, lyricsOn: true, queueOn: false, night: false, nightTimer: null };

  function renderPlayer(changed) {
    if (!playing()) return;
    var t = status.track;
    if (changed) {
      $('p-art').style.backgroundImage = cssUrl(sized(t.cover, 'large'));
      $('p-glow').style.backgroundImage = cssUrl(sized(t.cover, 'medium'));
      $('p-title').textContent = t.name;
      $('p-artist').textContent = t.artists;
      $('p-ntitle').textContent = t.name;
      $('p-nartist').textContent = t.artists;
      if (player.open) { replay($('p-cover'), 'swap'); replay($('p-meta'), 'swap'); ambient(t.cover); }
    }
    setText($('p-dur'), clock(status.duration_ms));
    setIcon($('p-toggle-icon'), running() ? 'pause-solid' : 'play-solid');
    $('p-toggle').setAttribute('aria-label', running() ? 'Pause' : 'Play');
    $('p-shuffle').classList.toggle('on', !!status.shuffle);
    $('p-repeat').classList.toggle('on', !!status.repeat && status.repeat !== 'off');
    setIcon($('p-repeat-icon'), status.repeat === 'one' ? 'repeat-one' : 'repeat');
    $('p-like').classList.toggle('on', !!status.liked);
    $('p-like').setAttribute('aria-label', status.liked ? 'Remove from Liked Songs' : 'Add to Liked Songs');
    setIcon($('p-like-icon'), status.liked ? 'heart-solid' : 'heart');
    var v = typeof status.volume === 'number' ? status.volume : 1;
    bar($('p-vol-fill'), v);
    $('p-vol-knob').style.left = (v * 100) + '%';
    setIcon($('p-vol-icon'), v === 0 ? 'volume-mute' : v < 0.5 ? 'volume-low' : 'volume-high');
  }

  // The cover flies from wherever it was opened into the player (and back on close).
  function fly(fromEl, reverse, done) {
    var flyer = $('p-fly');
    var scale = parseFloat(getComputedStyle($('app')).getPropertyValue('--s')) || 1;
    var target = flyer.getBoundingClientRect();
    var src = fromEl && fromEl.getBoundingClientRect();
    if (!src || !src.width || !target.width) { if (done) done(); return; }
    var transform = 'translate(' + ((src.left - target.left) / scale) + 'px,' + ((src.top - target.top) / scale) + 'px) scale(' + (src.width / target.width) + ')';
    flyer.classList.remove('flying');
    flyer.style.transform = reverse ? '' : transform;
    void flyer.offsetWidth;
    flyer.classList.add('flying');
    flyer.style.transform = reverse ? transform : '';
    setTimeout(function () { flyer.classList.remove('flying'); if (done) done(); }, 640);
  }

  function openPlayer(fromEl) {
    if (!playing() || player.open) return;
    var t0 = Date.now();
    // filled while still closed, so it does not replay its swap animations (each forced a layout)
    renderPlayer(true);
    player.open = true;
    player.returnFocus = document.activeElement;
    setNight(storedNight(), false);
    // night mode is dim until a key: opening is one, so it does not fade in dim and then brighten
    if (player.night) wake();
    var el = player.el;
    el.classList.remove('parked', 'active');
    el.classList.toggle('lyrics-off', !player.lyricsOn);
    el.classList.toggle('queue-on', player.queueOn);
    // it was laid out while parked at opacity 0, so the fade starts without a forced layout
    document.body.classList.add('player-open');
    el.classList.add('shown');
    ambient(status.track.cover);
    // the lyrics of the playing track are drawn already when it started; only a missing sheet is asked for
    var sheet = lyricsCache[status.track.id];
    if (sheet && lyr.id !== sheet.id) renderLyrics(sheet); else if (!sheet) loadLyrics(status.track.id);
    lyr.cur = -2;   // the lines move to where the song is now on the first sync
    if (player.queueOn) loadQueue();
    // in night mode the cover sits in its corner, so it appears there instead of flying in
    fly(player.night ? null : fromEl, false, function () { wake(); focus($('p-toggle')); });
    loop();
    var script = Date.now() - t0;
    afterFrame(function () { report('ui: player opened: script ' + script + ' ms, first frame ' + (Date.now() - t0) + ' ms'); });
  }

  // ---------- another device plays: its name in the player's top left corner and over the queue ----------
  var DEVICE_ICONS = { phone: 'device-phone', tablet: 'device-phone', tv: 'device-tv', speaker: 'device-speaker' };
  function renderWhere() {
    var r = playing() ? remote() : null;
    player.el.classList.toggle('remote', !!r);
    $('hero-here').classList.toggle('hidden', !r);
    $('p-here').classList.toggle('off', !r);
    // the button that brought the music here goes away under the focus
    if (!r && document.activeElement === $('hero-here')) focus($('hero-play'), true);
    if (!r && document.activeElement === $('p-here')) focus($('p-toggle'), true);
    setText($('q-head'), r ? 'Up next on ' + r.device : 'Up next');
    if (!r) return;
    setText($('p-where-name'), (running() ? 'Playing on ' : 'Paused on ') + r.device);
    setIcon($('p-where-icon'), DEVICE_ICONS[r.kind] || 'device-other');
  }

  function playHere() {
    var r = remote();
    if (r) post('here').then(function (s) { if (s) toast('Moving the music here from ' + r.device); });
  }
  $('hero-here').addEventListener('click', playHere);
  $('p-here').addEventListener('click', playHere);

  // ---------- the sleep timer: how long is left, beside its button ----------
  var sleepAt = 0;       // when it is up; 0 without one
  function renderSleep() {
    var s = status && status.sleep;
    sleepAt = s ? Date.now() + s.left_ms : 0;
    tickSleep();
  }
  function sleepText() {
    if (!sleepAt) return '';
    var left = sleepAt - Date.now();
    return left <= 0 ? 'After this song' : left < 60000 ? '1 min' : Math.round(left / 60000) + ' min';
  }
  function tickSleep() {
    setText($('p-sleep-left'), sleepText());
    $('p-sleep').classList.toggle('timed', !!sleepAt);
  }
  setInterval(tickSleep, 5000);

  // ---------- Spotify Jam: the people listening along, shown in the player's corner ----------
  var JAM_FACES = 6;
  var JAM_TINTS = ['#5e5ce6', '#ff9f0a', '#30d158', '#ff375f', '#64d2ff', '#bf5af2'];
  var jamKey = null;
  var jamFaces = 0;     // how many faces were shown, so only new ones animate
  // A Jam shows only with someone in it besides the listener: Spotify keeps a session with just the
  // host open by itself (its Wi-Fi Jam broadcast, `WIFI_BROADCAST_CHANGED`) when nobody started one.
  function renderJam(members) {
    if (members && !members.some(function (m) { return !m.you; })) members = null;
    var key = members ? members.map(function (m) { return m.name + '|' + (m.image || ''); }).join(',') : '';
    if (key === jamKey) return;
    jamKey = key;
    player.el.classList.toggle('jam', !!(members && members.length));
    if (!members || !members.length) { jamFaces = 0; return; }
    var faces = $('p-jam-faces');
    faces.innerHTML = '';
    members.slice(0, JAM_FACES).forEach(function (m, i) { faces.appendChild(face(m, i)); });
    if (members.length > JAM_FACES) faces.appendChild(h('div', { class: 'p-face more', text: '+' + (members.length - JAM_FACES) }));
    var names = members.map(function (m) { return m.you ? 'You' : m.name.split(' ')[0]; });
    // faces that were not there before pop in
    each(faces.children, function (face, i) { if (i >= jamFaces) face.classList.add('pop'); });
    jamFaces = members.length;
    $('p-jam-sub').textContent = names.length <= 3 ? names.join(', ') : names.slice(0, 2).join(', ') + ' and ' + (names.length - 2) + ' others';
  }

  // Someone's picture, or their initial on the `i`th tint.
  function face(m, i) {
    var el = h('div', { class: 'p-face' });
    if (m.image) el.style.backgroundImage = cssUrl(m.image);
    else { el.textContent = (m.name || '?').charAt(0).toUpperCase(); el.style.backgroundColor = JAM_TINTS[i % JAM_TINTS.length]; }
    return el;
  }

  // Someone joined or left: one card at a time, 4.5 s each. The first list seen (start, reconnect)
  // is taken as it is, and the listener's own coming and going is not announced.
  var jamSeen = null;      // id -> member of the last list, null outside a Jam
  var jamQueue = [];
  var jamTimer = null;
  function jamNotes(members) {
    var now = null;
    if (members && members.length) {
      now = {};
      members.forEach(function (m) { now[m.id || m.name] = m; });
    }
    if (jamSeen && now) {
      members.forEach(function (m) { if (!jamSeen[m.id || m.name] && !m.you) jamQueue.push({ m: m, what: 'joined the Jam' }); });
      Object.keys(jamSeen).forEach(function (k) { if (!now[k] && !jamSeen[k].you) jamQueue.push({ m: jamSeen[k], what: 'left the Jam' }); });
      nextJamNote();
    }
    jamSeen = now;
  }

  function nextJamNote() {
    if (menu.open && menu.level === 'jam') jamQueue = [];   // the sheet lists them, and lies under the card
    if (jamTimer || !jamQueue.length) return;
    var note = jamQueue.shift();
    var face = $('jn-face');
    face.textContent = '';
    face.style.backgroundImage = note.m.image ? cssUrl(note.m.image) : '';
    face.style.backgroundColor = note.m.image ? '' : JAM_TINTS[(note.m.name || '').length % JAM_TINTS.length];
    if (!note.m.image) face.textContent = (note.m.name || '?').charAt(0).toUpperCase();
    $('jn-name').textContent = note.m.name;
    $('jn-what').textContent = note.what;
    $('jamnote').classList.add('show');
    jamTimer = setTimeout(function () {
      $('jamnote').classList.remove('show');
      setTimeout(function () { jamTimer = null; nextJamNote(); }, 500);
    }, 4500);
  }

  // Playback started here from another device (Spotify Connect): open the full-screen player as soon
  // as the new track is in. Also asked by the launch that brought the app up (?open=player or launch params).
  var wantPlayer = 0;      // when the player was asked for; the ask lapses after 15 s
  function showPlayer() { wantPlayer = Date.now(); tryShowPlayer(); }
  function tryShowPlayer() {
    if (!wantPlayer || !playing() || wizard.open) return;
    var fresh = Date.now() - wantPlayer < 15000;
    wantPlayer = 0;
    if (!fresh) return;
    if (player.open) return;
    openPlayer(view === 'home' && heroVisible ? $('hero-art') : $('dock-art'));
    report('ui: opened the player for a playback started elsewhere');
  }
  function launchedForPlayer() {
    try {
      var p = window.PalmSystem && window.PalmSystem.launchParams;
      return !!p && JSON.parse(p).open === 'player';
    } catch (e) { return false; }
  }
  document.addEventListener('webOSRelaunch', function () { if (launchedForPlayer()) showPlayer(); });

  function closePlayer() {
    if (!player.open) return;
    player.open = false;
    clearTimeout(player.idleTimer);
    var el = player.el;
    var to = heroVisible && view === 'home' ? $('hero-art') : $('dock-art');
    el.classList.remove('active');
    document.body.classList.remove('player-open', 'player-night', 'player-active');
    fly(to, true);
    el.classList.remove('shown');
    setTimeout(function () {
      if (!player.open) { el.classList.add('parked'); $('p-fly').style.transform = ''; }
    }, 650);
    var back = refound(player.returnFocus);
    if (back && usable(back, true)) focus(back, true); else focusFirst();
    ambientFocus();
  }

  // A key or the pointer shows the controls, and in night mode brings the dimmed screen back to full
  // brightness; IDLE_AFTER later they hide and the night dims again (body.player-active, for the cards
  // outside the player).
  function wake() {
    if (!player.open) return;
    player.el.classList.add('active');
    document.body.classList.add('player-active');
    clearTimeout(player.idleTimer);
    player.idleTimer = setTimeout(function () {
      if (seekDrag.active) { wake(); return; }
      stopAim();
      player.el.classList.remove('active');
      document.body.classList.remove('player-active');
    }, aim.on ? AIM_IDLE : IDLE_AFTER);
  }

  function bump(el) { replay(el, 'bump'); }
  $('p-close').addEventListener('click', closePlayer);
  $('p-toggle').addEventListener('click', function () { bump(this); post('toggle'); });
  $('p-prev').addEventListener('click', function () { bump(this); post('prev'); });
  $('p-next').addEventListener('click', function () { bump(this); post('next'); });
  $('p-shuffle').addEventListener('click', function () { bump(this); post('shuffle?on=' + !(status && status.shuffle)); });
  $('p-repeat').addEventListener('click', function () {
    bump(this);
    var next = { off: 'all', all: 'one', one: 'off' }[(status && status.repeat) || 'off'];
    post('repeat?mode=' + next);
  });
  $('p-like').addEventListener('click', function () {
    replay(this, 'pop');
    var add = !(status && status.liked), id = currentId();
    delete lists.liked;
    post('like?saved=' + add).then(function (s) {
      if (!s) return;
      likedNow(id, add);
      toast(add ? 'Added to Liked Songs' : 'Removed from Liked Songs');
    });
  });
  $('p-lyrics-btn').addEventListener('click', function () {
    // night mode has no lyrics: asking for them leaves it
    if (player.night) { setNight(false, true); player.lyricsOn = false; }
    player.lyricsOn = !player.lyricsOn;
    if (player.lyricsOn) setQueue(false);
    this.classList.toggle('on', player.lyricsOn);
    player.el.classList.toggle('lyrics-off', !player.lyricsOn);
    applyLayout();
  });
  $('p-queue-btn').addEventListener('click', function () { setQueue(!player.queueOn); });
  $('p-night-btn').addEventListener('click', function () { setNight(!player.night, true); wake(); });

  // ---------- night mode ----------
  var NIGHT_KEY = 'music.night';
  function storedNight() {
    if (set.night !== 'last') return set.night === 'always';
    try { return localStorage.getItem(NIGHT_KEY) === '1'; } catch (e) { return false; }
  }

  // `remember` keeps the choice for the next time the player opens.
  function setNight(on, remember) {
    player.night = !!on;
    if (remember) { try { localStorage.setItem(NIGHT_KEY, player.night ? '1' : '0'); } catch (e) { /* private mode */ } }
    if (player.night && player.queueOn) setQueue(false);
    player.el.classList.toggle('night', player.night);
    document.body.classList.toggle('player-night', player.night && player.open);
    $('p-night-btn').classList.toggle('on', player.night);
    $('p-night-btn').setAttribute('aria-label', player.night ? 'Leave night mode' : 'Night mode');
    setIcon($('p-night-icon'), player.night ? 'moon-solid' : 'moon');
    if (!player.night) { player.el.style.removeProperty('--nx'); player.el.style.removeProperty('--ny'); }
    lyr.cur = -2;   // the lyrics catch up when they come back
  }

  // The TV's screen saver: when its 130 s timer runs out, tvpowerd asks its registered clients and
  // a single `ack: false` cancels it. It only takes an answer from the connection that registered,
  // which a luna-send from sonorad never is, so the app registers through its own Luna connection
  // (PalmServiceBridge) and refuses while something plays in the full-screen player and the app is in front.
  var SAVER = 'luna://com.webos.service.tvpower/power/';
  var SAVER_CLIENT = APP_ID;
  var saverBridge = null;   // kept alive: dropping it ends the subscription
  function luna(uri, params, onReply) {
    if (typeof window.PalmServiceBridge !== 'function') return null;
    var bridge = new window.PalmServiceBridge();
    bridge.onservicecallback = function (msg) {
      var reply = null;
      try { reply = JSON.parse(msg); } catch (e) { /* not JSON */ }
      if (onReply) onReply(reply || {}, msg);
    };
    bridge.call(uri, JSON.stringify(params));
    return bridge;
  }

  function guardScreenSaver() {
    saverBridge = luna(SAVER + 'registerScreenSaverRequest', { subscribe: true, clientName: SAVER_CLIENT }, function (r, raw) {
      if (!r.timestamp) {
        report('ui: screen saver subscription ' + String(raw).slice(0, 160));
        return;
      }
      // only over the full-screen player, night mode included: a page left standing is what the saver is for
      var block = running() && player.open && !document.hidden;
      luna(SAVER + 'responseScreenSaverRequest', { clientName: SAVER_CLIENT, ack: !block, timestamp: String(r.timestamp) }, function (a, rawAnswer) {
        report('ui: screen saver asked, ' + (block ? 'refused' : 'allowed') + ', tvpower said ' + String(rawAnswer).slice(0, 160));
      });
    });
    if (!saverBridge) report('ui: no PalmServiceBridge, the screen saver cannot be held off from the app');
  }

  // against OLED burn-in: the night layout drifts by a few px every minute
  setInterval(function () {
    if (!player.open || !player.night) return;
    player.el.style.setProperty('--nx', (Math.round(Math.random() * 16) - 8) + 'px');
    player.el.style.setProperty('--ny', (Math.round(Math.random() * 12) - 6) + 'px');
  }, 60000);

  function setQueue(on) {
    if (on && player.night) setNight(false, true);
    player.queueOn = on;
    $('p-queue-btn').classList.toggle('on', on);
    player.el.classList.toggle('queue-on', on);
    if (on) {
      player.lyricsOn = true;
      $('p-lyrics-btn').classList.remove('on');
      player.el.classList.remove('lyrics-off');
      loadQueue();
    } else {
      $('p-lyrics-btn').classList.toggle('on', player.lyricsOn);
    }
    applyLayout();
  }

  var queueOf = null;   // the song the list was last drawn for
  var queueAsk = 0;
  // `moves`: the list is up and changed, so its rows move to where they are now
  function loadQueue(moves) {
    var ask = ++queueAsk;
    api('queue?limit=60').then(function (q) {
      if (ask !== queueAsk) return;   // asked again since
      var list = $('q-list'), id = currentId(), was = moves ? rowsSeen(list) : null;
      var keep = document.activeElement && document.activeElement.closest('#q-list');
      // the focus stays on its row while the same song plays, else it goes to the new song
      var row = keep && queueOf === id ? [].indexOf.call(list.querySelectorAll('.trk'), document.activeElement.closest('.trk')) : 0;
      var top = queueOf === id ? list.scrollTop : 0;
      queueOf = id;
      trackList(list, q.tracks, function (i, t) { post('jump?index=' + (q.offset + i) + '&track=' + encodeURIComponent(t.id)); }, {
        offset: q.offset, album: false,
        first: Math.max(row, Math.ceil(top / ROW_STRIDE)) + 12   // the rows on screen at once, however far down it is
      });
      var rows = list.querySelectorAll('.trk');
      list.scrollTop = top;
      if (keep) focus(rows[Math.max(0, Math.min(row, rows.length - 1))], true);
      if (was) moveRows(list, was);
    }).catch(function () { /* the next status update retries */ });
  }

  // The rows of `list` by song (and which time it is listed), with where they are and whether on screen.
  function rowsSeen(list) {
    var box = list.getBoundingClientRect(), seen = {}, times = {};
    [].forEach.call(list.querySelectorAll('.trk'), function (el) {
      var at = el.getBoundingClientRect(), id = el.__track.id;
      seen[id + '#' + (times[id] = (times[id] || 0) + 1)] = { el: el, at: at, up: at.bottom > box.top && at.top < box.bottom };
    });
    return seen;
  }

  // The rows drawn anew slide from where they `was` to where they are; a song that came slides in
  // from the side, one that went slides out. Transform and opacity only, on the ~10 rows on screen:
  // the TV does those without painting. Another list altogether is just there.
  var ROW_OUT = 170;
  function moveRows(list, was) {
    if (!list.animate) return;
    var now = rowsSeen(list), panel = $('p-queue'), box = panel.getBoundingClientRect(), tall = box.height, key;
    if (!Object.keys(now).some(function (k) { return was[k] && was[k].up; })) return;
    // the rows close the gap once the song that left it is nearly gone, or the two would overlap
    var gone = Object.keys(was).filter(function (k) { return !now[k] && was[k].up; });
    var how = { duration: 380, easing: 'cubic-bezier(.2, .8, .2, 1)', delay: gone.length ? ROW_OUT * .6 : 0, fill: 'backwards' };
    for (key in now) {
      var row = now[key], old = was[key];
      if (!old) {
        if (row.up) row.el.animate([{ opacity: 0, transform: 'translateX(60px)' }, { opacity: 1, transform: 'none' }], how);
      } else if (row.up || old.up) {
        // from no further than off the panel's edge, however far down the list it was
        var dy = Math.max(-tall, Math.min(tall, old.at.top - row.at.top));
        if (Math.abs(dy) > 1) row.el.animate([{ transform: 'translateY(' + dy + 'px)' }, { transform: 'none' }], how);
      }
    }
    gone.forEach(function (k) { rowOut(panel, box, was[k]); });
  }

  function rowOut(panel, box, gone) {
    var el = gone.el;
    el.classList.remove('focusable');
    el.tabIndex = -1;
    el.style.cssText = 'position:absolute;margin:0;pointer-events:none;left:' + (gone.at.left - box.left) + 'px;top:' + (gone.at.top - box.top) + 'px;width:' + gone.at.width + 'px';
    panel.appendChild(el);
    var out = el.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateX(60px)' }], { duration: ROW_OUT, easing: 'ease-out', fill: 'forwards' });
    out.onfinish = out.oncancel = function () { if (el.parentNode) el.parentNode.removeChild(el); };
  }

  // sliders: D-pad left/right steps, pointer click jumps
  var seekDrag = { active: false, target: 0, timer: null, held: 0, pointer: false };
  // The seek bar: 5 s a press, 15 s once a key has been held a while; it shows where it goes at once
  // and asks for it when the presses stop (or the pointer lets go).
  var SEEK_STEP = 5000, SEEK_FAST = 15000, SEEK_FAST_AFTER = 6, SEEK_SETTLE = 450;
  function showSeek(to) {
    var ratio = to / status.duration_ms;
    bar($('p-seek-fill'), ratio);
    $('p-seek-knob').style.left = (ratio * 100).toFixed(2) + '%';
    setText($('p-pos'), clock(to));
  }

  function seekTo(to) {
    if (!status || !status.duration_ms) return;
    to = Math.max(0, Math.min(status.duration_ms - 1000, Math.round(to)));
    seeking = { id: currentId(), to: to, at: Date.now(), until: Date.now() + 3000 };
    clockBase = { pos: to, at: Date.now() };
    seekDrag.active = false;
    lyr.cur = -2;
    post('seek?ms=' + to);
  }

  function nudge(slider, dir, held) {
    if (slider.id === 'p-seek') {
      if (!status || !status.duration_ms) return;
      var base = seekDrag.active ? seekDrag.target : position();
      seekDrag.held = held ? seekDrag.held + 1 : 0;
      seekDrag.active = true;
      seekDrag.target = Math.max(0, Math.min(status.duration_ms - 1000, base + dir * (seekDrag.held >= SEEK_FAST_AFTER ? SEEK_FAST : SEEK_STEP)));
      showSeek(seekDrag.target);
      clearTimeout(seekDrag.timer);
      seekDrag.timer = setTimeout(function () { seekTo(seekDrag.target); }, SEEK_SETTLE);
    } else {
      var v = status && typeof status.volume === 'number' ? status.volume : 1;
      var step = status && status.volume_step ? status.volume_step : 0.1;
      post('volume?v=' + Math.max(0, Math.min(1, Math.round((v + dir * step) / step) * step)).toFixed(3));
    }
  }
  $('p-vol').addEventListener('click', function (e) {
    var r = this.getBoundingClientRect();
    post('volume?v=' + Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)).toFixed(2));
  });
  // the pointer drags the seek bar: the time follows it, and the seek goes out when it lets go
  function seekRatio(e) {
    var r = $('p-seek').querySelector('.track').getBoundingClientRect();
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
  }
  $('p-seek').addEventListener('mousedown', function (e) {
    if (e.button !== 0 || !status || !status.duration_ms) return;
    e.preventDefault();
    clearTimeout(seekDrag.timer);
    seekDrag.pointer = true;
    seekDrag.active = true;
    seekDrag.target = seekRatio(e) * status.duration_ms;
    showSeek(seekDrag.target);
  });
  document.addEventListener('mousemove', function (e) {
    if (!seekDrag.pointer || !status || !status.duration_ms) return;
    seekDrag.target = seekRatio(e) * status.duration_ms;
    showSeek(seekDrag.target);
  });
  document.addEventListener('mouseup', function () {
    if (!seekDrag.pointer) return;
    seekDrag.pointer = false;
    seekTo(seekDrag.target);
  });

  // ---------- lyrics ----------
  var lyricsCache = {};
  var lyr = { id: null, lines: [], els: [], cur: -2, mid: -2, aimed: false, synced: false };

  // A sheet is kept only once every source had its say: with one that did not answer, or sonorad not
  // answering, the song is asked about again while it plays, and the next time it comes up.
  var LYRICS_AGAIN = [10000, 30000];
  var lyricsTimer = null;
  function loadLyrics(id, tries) {
    clearTimeout(lyricsTimer);
    if (lyricsCache[id]) { if (currentId() === id) renderLyrics(lyricsCache[id]); return; }
    function none(sheet) {
      if (currentId() !== id) return;
      renderLyrics(sheet);
      var wait = LYRICS_AGAIN[tries || 0];
      if (wait) lyricsTimer = setTimeout(function () { if (currentId() === id) loadLyrics(id, (tries || 0) + 1); }, wait);
    }
    api('lyrics?id=' + encodeURIComponent(id)).then(function (sheet) {
      if (sheet.again) { none(sheet); return; }
      lyricsCache[id] = sheet;
      if (currentId() === id) renderLyrics(sheet);
    }, function () { none({ id: id, synced: false, lines: [], plain: null }); });
  }

  // Lines as they are drawn: instrumental breaks of 6 s or more become a row of dots.
  function arrange(sheet) {
    var out = [];
    var prevEnd = 0;
    sheet.lines.forEach(function (l, i) {
      if (!l.t || !l.t.trim()) { out.push({ gap: true, s: l.s, e: sheet.lines[i + 1] ? sheet.lines[i + 1].s : l.s + 8000 }); prevEnd = l.s; return; }
      if (l.s - prevEnd >= 6000 && (i === 0 || sheet.lines[i - 1].e)) out.push({ gap: true, s: prevEnd, e: l.s });
      out.push(l);
      prevEnd = l.e || l.s;
    });
    return out;
  }

  // Fills `box` with the line's words and returns their spans, kept so the sync never queries.
  function words(box, l, into) {
    if (set.lyrics_words && l.w && l.w.length) {
      l.w.forEach(function (w) { var span = h('span', { class: 'w', text: w.t }); span.__w = w; span.__st = ''; box.appendChild(span); into.push(span); });
    } else {
      box.textContent = l.t;
    }
  }

  function renderLyrics(sheet) {
    var box = $('p-lines');
    box.innerHTML = '';
    box.className = 'lines';
    box.style.transform = '';
    lyr = { id: sheet.id, lines: [], els: [], cur: -2, mid: -2, aimed: false, synced: !!sheet.synced };
    stopAim();
    var has = (sheet.synced && sheet.lines.length) || !!sheet.plain;
    player.el.classList.toggle('no-lyrics', !has);
    applyLayout();
    $('p-lyrics').classList.toggle('can-aim', !!has && lyr.synced);
    if (!has) return;
    if (sheet.synced) {
      lyr.lines = arrange(sheet);
      lyr.lines.forEach(function (l) {
        var el = h('div', { class: 'ly' + (l.counter ? ' counter' : '') + (l.gap ? ' gap' : '') });
        if (l.gap) {
          el.appendChild(h('span', { class: 'dots' }, [h('i'), h('i'), h('i')]));
        } else {
          var main = h('div', { class: 'main' });
          el.__words = [];
          words(main, l, el.__words);
          el.appendChild(main);
          (l.bg || []).forEach(function (b) { var bg = h('div', { class: 'bgv' }); words(bg, b, el.__words); el.appendChild(bg); });
        }
        box.appendChild(el);
        lyr.els.push(el);
      });
    } else {
      box.classList.add('plain');
      sheet.plain.split('\n').forEach(function (text) { box.appendChild(h('div', { class: 'ly', text: text || ' ' })); });
    }
    box.appendChild(creditNote(sheet));
  }

  // Where the words came from, after the last verse (as in Sonora): the source, the writers when
  // named, and the service when its terms ask for it.
  function creditNote(sheet) {
    var lines = [];
    if (sheet.source) lines.push('Lyrics from ' + sheet.source);
    if (sheet.writers && sheet.writers.length) lines.push('Written by ' + sheet.writers.join(', '));
    if (sheet.credit) lines.push('Via ' + sheet.credit);
    return h('div', { class: 'ly-credit' }, lines.map(function (text) { return h('div', { text: text }); }));
  }

  function applyLayout() {
    var lone = (player.el.classList.contains('no-lyrics') || !player.lyricsOn) && !player.queueOn;
    player.el.classList.toggle('lone', lone);
  }

  function syncLyrics() {
    var box = $('p-lines');
    var plain = box.classList.contains('plain');
    if (!lyr.lines.length && !plain) return;
    // LAG is the TV's own way to its speakers; a song another device plays is heard there
    var pos = position() - (remote() ? 0 : LAG);
    if (plain) {
      var over = box.scrollHeight - 700;
      if (over > 0 && status.duration_ms) box.style.transform = 'translateY(' + (180 - over * Math.min(1, pos / status.duration_ms)) + 'px)';
      return;
    }
    var cur = -1;
    for (var i = 0; i < lyr.lines.length; i++) { if (lyr.lines[i].s <= pos) cur = i; else break; }
    var mid = aim.on ? aim.at : cur;   // the line in the middle of the screen
    if (cur !== lyr.cur || mid !== lyr.mid || aim.on !== lyr.aimed) {
      lyr.cur = cur;
      lyr.mid = mid;
      lyr.aimed = aim.on;
      lyr.els.forEach(function (el, j) {
        var d = j - cur;
        el.classList.toggle('aim', aim.on && j === mid);
        el.classList.toggle('cur', d === 0);
        el.classList.toggle('past', d < 0);
        el.classList.toggle('near', d > 0 && d <= 2);
        el.classList.toggle('far', d < -1 || d > 2);
        if (TV) { var o = aim.on ? (j === mid ? '1' : Math.abs(j - mid) <= 5 ? '.5' : '.1') : fade(d); if (el.__o !== o) { el.__o = o; el.style.opacity = o; } }
      });
      var anchor = mid < 0 ? lyr.els[0] : lyr.els[mid];
      if (anchor) box.style.transform = 'translateY(' + (440 - anchor.offsetTop) + 'px)';
    }
    var el = lyr.els[cur];
    if (!el || !el.__words) return;
    el.__words.forEach(function (span) {
      var w = span.__w;
      var st = pos >= w.e ? 'done' : pos <= w.s ? '' : 'run';
      if (st === 'run') {
        span.style.backgroundPosition = (100 - (pos - w.s) / Math.max(1, w.e - w.s) * 100).toFixed(1) + '% 0';
      } else if (st !== span.__st) {
        span.style.backgroundPosition = '';
      }
      if (st !== span.__st) { span.classList.toggle('done', st === 'done'); span.__st = st; }
    });
  }

  // ---------- the lyrics as a way through the song ----------
  // Focused, the lines stop following the song: Up and Down pick one and OK plays from it, after which
  // they follow again. The pointer clicks the line itself, its wheel picks like Up and Down.
  var aim = { on: false, at: 0 };
  var AIM_LEAD = 80;        // the song goes to this long before the line is sung, not to lose its first sound
  var AIM_IDLE = 9000;      // reading takes longer than finding a button (IDLE_AFTER)
  function canAim() {
    return player.open && lyr.synced && lyr.lines.length > 0 && !!(status && status.duration_ms) &&
      player.lyricsOn && !player.queueOn && !player.night && !player.el.classList.contains('no-lyrics');
  }

  // The sung line next to `i` towards `dir`, or `i` when there is none.
  function sungLine(i, dir) {
    for (var k = i + dir; k >= 0 && k < lyr.lines.length; k += dir) if (!lyr.lines[k].gap) return k;
    return i;
  }

  function startAim() {
    if (aim.on || !canAim()) return;
    var at = Math.max(0, lyr.cur);
    if (lyr.lines[at].gap) at = sungLine(at, 1) !== at ? sungLine(at, 1) : sungLine(at, -1);
    aim.on = true;
    aim.at = at;
    $('p-lyrics').classList.add('aiming');
  }

  function stopAim() {
    if (!aim.on) return;
    aim.on = false;
    $('p-lyrics').classList.remove('aiming');
    if (document.activeElement === $('p-lyrics')) focus($('p-toggle'), true);
  }

  function jumpTo(i) {
    if (!lyr.lines[i] || lyr.lines[i].gap) return;
    stopAim();
    seekTo(lyr.lines[i].s - AIM_LEAD);
  }

  $('p-lyrics').addEventListener('focus', startAim);
  $('p-lyrics').addEventListener('blur', stopAim);
  $('p-lyrics').addEventListener('click', function (e) {
    var line = e.target.closest ? e.target.closest('.ly') : null;
    if (line && canAim()) jumpTo(lyr.els.indexOf(line));
  });
  $('p-lyrics').addEventListener('wheel', function (e) {
    if (!canAim() || !e.deltaY) return;
    wake();
    if (!aim.on) focus($('p-lyrics'), true);
    aim.at = sungLine(aim.at, e.deltaY > 0 ? 1 : -1);
  }, { passive: true });

  // Says whether the key was one for the line picked.
  function aimKey(k, held) {
    if (k === KEY.UP || k === KEY.DOWN) aim.at = sungLine(aim.at, k === KEY.DOWN ? 1 : -1);
    else if (k === KEY.ENTER) { if (!held) jumpTo(aim.at); }
    else if (k === KEY.BACK || k === KEY.ESC || k === KEY.LEFT) stopAim();
    else return k === KEY.RIGHT;
    return true;
  }

  // On the TV the lines fade out towards the edges by opacity (a mask would cost a render pass).
  function fade(d) {
    if (d === 0) return '1';
    if (d < 0) return d === -1 ? '.3' : d === -2 ? '.22' : d === -3 ? '.12' : '.05';
    return d <= 2 ? '.46' : d <= 4 ? '.3' : d === 5 ? '.16' : '.07';
  }

  // Every frame on a desktop; about 20 times a second on the TV, where each step repaints a word.
  var lastSync = 0;
  function loop(t) {
    if (!player.open) return;
    if (status && !player.queueOn && !player.night && (!TV || !t || t - lastSync >= 48)) { lastSync = t || 0; syncLyrics(); }
    requestAnimationFrame(loop);
  }

  // ---------- spatial navigation (D-pad) + Magic Remote pointer ----------
  function usable(el, outsidePlayer) {
    if (!el || !el.isConnected || el.offsetParent === null || el.closest('.off') || el.closest('.hidden')) return false;
    if (wizard.open) return false;
    if (el.closest('#menu')) return menu.open;
    if (menu.open) return false;
    var inPlayer = !!el.closest('#player');
    if (outsidePlayer) return !inPlayer;
    if (el.id === 'p-lyrics' && !canAim()) return false;
    if (inPlayer && !player.queueOn && el.closest('#p-queue')) return false;
    return player.open ? inPlayer : !inPlayer;
  }
  function focusedCard() { var a = document.activeElement; return a && a.classList.contains('card') ? a : null; }

  function focus(el, instant) {
    if (!el) return;
    el.focus({ preventScroll: true });
    var behavior = instant ? 'auto' : 'smooth';
    if (el.classList.contains('card') || el.classList.contains('trk') || el.classList.contains('set-row') || el.classList.contains('bio')) {
      el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: behavior });
      if (el.__more) el.__more();
    } else if (el.closest('#hero') || el.closest('.d-head') || el.closest('.search-box') || el.closest('.chips') || el.closest('.set-cats') || el.closest('#top')) {
      $('main').scrollTo({ top: 0, behavior: behavior });
    }
  }

  // the row the focus is in lights its heading
  var litSection = null;
  function lightSection(el) {
    var section = el && el.closest ? el.closest('.section') : null;
    if (section === litSection) return;
    if (litSection) litSection.classList.remove('lit');
    if (section) section.classList.add('lit');
    litSection = section;
  }

  document.addEventListener('focusin', function (e) {
    if (player.open) return;
    var el = e.target;
    lightSection(el);
    prefetch(el.classList && el.classList.contains('card') ? el.__item : null);
    ambientFocus(true);
  });

  function move(dir) {
    var cur = document.activeElement;
    var inPlace = cur && cur.classList && cur.classList.contains('focusable') && usable(cur);
    // the lyrics are as tall as the screen, so nothing lies below them for the geometry to find
    if (inPlace && dir === 'up' && canAim() && ((cur.id === 'p-seek' && !remote()) || cur.closest('.p-tools'))) { focus($('p-lyrics')); return; }
    // the few places a press can reach first; every focusable element only when they hold nothing
    var near = inPlace ? nearby(cur, dir) : null;
    var best = near && near.length ? nearest(cur, dir, near) : null;
    if (!best) {
      var items = focusables(document);
      if (!inPlace || items.indexOf(cur) < 0) { focus(items[0]); return; }
      best = nearest(cur, dir, items);
    }
    if (best) focus(best);
  }

  function focusables(root) {
    return Array.prototype.filter.call(root.querySelectorAll('.focusable'), function (el) { return usable(el); });
  }

  // Where a press from `cur` can land, so the geometry measures a handful of elements instead of
  // every card on the page (~19 ms a press on the TV's home): the next or previous song of a
  // list, the cards of the same row, the cards of the row above or below. Null: look everywhere.
  function nearby(cur, dir) {
    var vertical = dir === 'up' || dir === 'down';
    // the Library's shelves lie further left than its tab, and come before the cards under it
    if (cur.classList.contains('tab') && dir === 'down' && view === 'library') return [document.querySelector('.chip.on')];
    // the gear is across the screen from the tabs, with whole rows nearer
    if (cur.classList.contains('tab') && dir === 'right' && !cur.nextElementSibling) return [$('gear')];
    if (cur.id === 'gear') return dir === 'left' ? [document.querySelector('.tab:last-child')] : null;
    if (cur.classList.contains('tab')) return null;
    if (cur.classList.contains('trk')) {
      if (!vertical) return null;
      var sib = dir === 'down' ? cur.nextElementSibling : cur.previousElementSibling;
      return sib && sib.classList.contains('trk') && sib.classList.contains('focusable') && usable(sib) ? [sib] : null;
    }
    if (!cur.classList.contains('card')) return null;
    if (!vertical) return focusables(cur.parentNode);
    var section = cur.closest('.section');
    if (!section || cur.parentNode.classList.contains('grid')) return null;
    var next = dir === 'down' ? section.nextElementSibling : section.previousElementSibling;
    return next ? focusables(next) : null;
  }

  // The element of `items` a press towards `dir` lands on: the nearest that way, straight ahead first.
  function nearest(cur, dir, items) {
    var a = cur.getBoundingClientRect();
    // a song row is as wide as the page: leaving it downwards aims at its start, so the D-pad
    // lands on the first card under a list (an artist's most popular album)
    var ax = cur.classList.contains('trk') && dir === 'down' ? a.left + ROW_ANCHOR : a.left + a.width / 2, ay = a.top + a.height / 2;
    var best = null, bestScore = Infinity;
    items.forEach(function (el) {
      if (el === cur) return;
      var b = el.getBoundingClientRect();
      var bx = b.left + b.width / 2, by = b.top + b.height / 2;
      var primary, secondary;
      if (dir === 'right') { if (b.left < a.right - 12) return; primary = b.left - a.right; secondary = Math.abs(by - ay); }
      else if (dir === 'left') { if (b.right > a.left + 12) return; primary = a.left - b.right; secondary = Math.abs(by - ay); }
      else if (dir === 'down') { if (b.top < a.bottom - 12) return; primary = b.top - a.bottom; secondary = across(b, ax, bx); }
      else { if (b.bottom > a.top + 12) return; primary = a.top - b.bottom; secondary = across(b, ax, bx); }
      var score = Math.max(0, primary) + secondary * 2;
      if (score < bestScore) { bestScore = score; best = el; }
    });
    return best;
  }

  // Up and down: a box straight under the focus (a song row the width of the page) counts as
  // no step sideways, so it wins over a card off to the side that is a little nearer.
  function across(b, ax, bx) { return ax >= b.left && ax <= b.right ? 0 : Math.abs(bx - ax); }

  function exitApp() {
    if (window.PalmSystem && typeof window.PalmSystem.platformBack === 'function') window.PalmSystem.platformBack();
    else window.close();
  }

  document.addEventListener('keydown', function (e) {
    var k = e.keyCode;
    var dirs = {}; dirs[KEY.LEFT] = 'left'; dirs[KEY.RIGHT] = 'right'; dirs[KEY.UP] = 'up'; dirs[KEY.DOWN] = 'down';
    var media = k === KEY.PLAY || k === KEY.PAUSE || k === KEY.STOP || k === KEY.FF || k === KEY.RW;
    var active = document.activeElement;
    var typing = active && active.tagName === 'INPUT';

    if (wizard.open) { wizardKey(e, k); return; }
    if (menu.open) { menuKey(e, k); return; }

    if (player.open && aim.on && aimKey(k, e.repeat)) { e.preventDefault(); wake(); return; }
    if (player.open) {
      if (k === KEY.BACK || k === KEY.ESC) {
        e.preventDefault();
        if (player.queueOn) { setQueue(false); focus($('p-queue-btn')); }
        else if (player.night) { setNight(false, true); focus($('p-toggle')); }
        else closePlayer();
        return;
      }
      var asleep = !player.el.classList.contains('active');
      wake();
      if (asleep && !media) {
        // the first press only brings the controls back
        e.preventDefault();
        if (!active || !active.closest('#player')) focus($('p-toggle'));
        return;
      }
      if ((k === KEY.LEFT || k === KEY.RIGHT) && active && active.classList.contains('slider')) {
        e.preventDefault(); nudge(active, k === KEY.RIGHT ? 1 : -1, e.repeat); return;
      }
    }

    if (typing) {
      if (k === KEY.LEFT || k === KEY.RIGHT) return;            // the caret moves
      if (k === KEY.ENTER) { e.preventDefault(); active.blur(); var r = document.querySelector('#search-results .focusable'); focus(r || $('search-input')); return; }
      if (k === KEY.BACK || k === KEY.ESC) { e.preventDefault(); active.blur(); focus(activeTab()); return; }
    }

    if (view === 'settings' && !player.open && settingsKey(active, k)) { e.preventDefault(); return; }
    if (dirs[k]) { e.preventDefault(); move(dirs[k]); return; }
    if (k === KEY.ENTER) {
      // a held OK is one press: its repeats would press whatever has the focus by then
      if (e.repeat) { e.preventDefault(); return; }
      // on a song OK acts when it is let go: held, it opens the song's menu instead
      if (active && songOf(active)) { e.preventDefault(); if (hold.el !== active) holdStart(active, false); return; }
      if (active && active.classList.contains('focusable') && !active.classList.contains('slider')) { e.preventDefault(); active.click(); }
      return;
    }
    if (media) {
      e.preventDefault();
      if (e.repeat) return;
      var fc = focusedCard();
      if ((k === KEY.PLAY) && fc && fc.__item && !player.open) { playItem(fc.__item); return; }
      if (k === KEY.FF) post('next');
      else if (k === KEY.RW) post('prev');
      else if (k === KEY.STOP) { if (running()) post('pause'); }
      else post('toggle');
      return;
    }
    if (k === KEY.BACK || k === KEY.ESC) {
      e.preventDefault();
      if (back()) return;
      if (view !== 'home') { show('home', false); focus($('hero-play')); return; }
      if ($('main').scrollTop > 0) { focus($('hero-play')); return; }
      if (IN_APP) exitApp();
    }
  });

  document.addEventListener('keyup', function (e) {
    if (e.keyCode !== KEY.ENTER) return;
    menu.armed = true;
    if (!hold.el || hold.mouse) return;
    var el = hold.el, pending = !!hold.timer;
    holdCancel();
    if (pending) el.click();
  });

  // the pointer's button held on a song opens its menu too; the click that ends that press is not a pick
  document.addEventListener('mousedown', function (e) {
    if (e.button !== 0 || menu.open) return;
    var el = e.target.closest ? e.target.closest('.trk, .card') : null;
    if (el && songOf(el)) holdStart(el, true);
  }, true);
  document.addEventListener('mouseup', function () {
    if (hold.mouse && hold.timer) holdCancel();
    // the click this press brings (if any) comes in this same task; nothing later is swallowed
    if (hold.swallow) setTimeout(function () { hold.swallow = false; }, 0);
  }, true);
  document.addEventListener('click', function (e) {
    if (!hold.swallow) return;
    hold.swallow = false;
    e.stopPropagation();
    e.preventDefault();
  }, true);

  document.addEventListener('mousemove', function () { if (player.open) wake(); });
  document.addEventListener('mouseover', function (e) {
    var el = e.target.closest ? e.target.closest('.focusable') : null;
    // not the lyrics: they would stop and turn to the line picked just as the pointer reaches for one
    if (el && el !== document.activeElement && usable(el) && el.tagName !== 'INPUT' && el.id !== 'p-lyrics') el.focus({ preventScroll: true });
  });

  // ---------- a song's menu: hold OK (or the pointer's button) on a song, or the player's "more" ----------
  // Play next, add to queue, like, add to a playlist, the song's radio, its album and its artists. Asked
  // for the song's details (liked, artists with pictures) as the press starts, so they are in when it opens.
  var infos = {};   // song id -> promise of /api/track/{id}

  // The song an element stands for, when holding OK there opens its menu.
  function songOf(el) {
    if (!el || !el.classList) return null;
    if (el.classList.contains('trk') && el.__track) return el.__track;
    if (el.classList.contains('card') && el.__item && el.__item.kind === 'track') {
      var it = el.__item;
      return { id: it.id, name: it.name, artists: it.subtitle, cover: it.cover, album: '', album_id: null };
    }
    return null;
  }

  function trackInfo(id) {
    if (!infos[id]) infos[id] = api('track/' + encodeURIComponent(id)).catch(function (e) { delete infos[id]; throw e; });
    return infos[id];
  }

  // A like made here goes into what the menu was told of the song; one made in another app has the
  // songs asked about again (listChanged).
  function likedNow(id, saved) {
    if (infos[id]) infos[id].then(function (info) { info.liked = saved; }).catch(function () {});
  }

  function holdStart(el, mouse) {
    holdCancel();
    var t = songOf(el);
    hold.el = el;
    hold.mouse = mouse;
    trackInfo(t.id).catch(function () {});
    hold.timer = setTimeout(function () {
      hold.timer = null;
      hold.el = null;
      hold.swallow = mouse;
      openMenu(t, el, mouse);
    }, HOLD);
  }

  function holdCancel() { clearTimeout(hold.timer); hold.timer = null; hold.el = null; }

  // `fromPointer`: opened with the pointer, so OK can pick at once; held OK must be let go first
  function openMenu(t, from, fromPointer) {
    if (!t || !t.id) return;
    menu.track = t;
    menu.from = from;
    // a song of a playlist of the listener's, on its page, can leave it
    var page = detail.item;
    menu.list = $('d-list').contains(from) && page.kind === 'playlist' && ownLists[page.id] !== undefined ? page : null;
    menu.info = null;
    menu.armed = !!fromPointer;
    $('m-art').className = 'm-art';
    $('m-art').style.backgroundImage = cssUrl(sized(t.cover, 'medium'));
    $('m-title').textContent = t.name;
    $('m-sub').textContent = t.artists || '';
    showMenu();
    menuMain();
    trackInfo(t.id).then(function (info) {
      if (menu.track !== t) return;
      menu.info = info;
      if (menu.level === 'main') menuMain(true);
    }).catch(function () { /* the menu works without: no artist to go to, like as the player knows it */ });
  }

  function showMenu() {
    menu.open = true;
    $('menu').classList.add('open');
    if (player.open) { wake(); clearTimeout(player.idleTimer); }
  }

  // The sleep timer's sheet: after so many minutes the song that plays is the last one, and at its
  // end the music stops and the TV turns off, unless Settings say it is to stay on.
  var SLEEP_MINUTES = [15, 30, 45, 60, 90];
  function SLEEPS() { return set.sleep_off ? 'the TV turns off' : 'the music stops'; }
  function openSleep(from) {
    menu.track = null;
    menu.list = null;
    menu.info = null;
    menu.from = from;
    menu.armed = true;
    $('m-art').className = 'm-art drawn';
    $('m-art').style.backgroundImage = '';
    setIcon($('m-icon'), 'timer');
    $('m-title').textContent = 'Sleep timer';
    $('m-sub').textContent = sleepAt ? (sleepAt > Date.now() ? 'In ' + sleepText() : sleepText()) : set.sleep_off ? 'The music stops and the TV turns off' : 'The music stops, the TV stays on';
    showMenu();
    var rows = SLEEP_MINUTES.map(function (min) {
      return { icon: 'timer', label: min + ' minutes', run: function () { setSleep('min=' + min, 'After ' + min + ' minutes, once the song ends, ' + SLEEPS()); } };
    });
    if (!remote() && running()) rows.push({ icon: 'music', label: 'End of this song', run: function () { setSleep('song=true', 'Once this song ends, ' + SLEEPS()); } });
    if (sleepAt) rows.unshift({ icon: 'check', label: 'Turn the timer off', run: function () { setSleep('min=0', 'Sleep timer off'); } });
    menuRows(rows, 'sleep');
  }
  function setSleep(query, text) {
    closeMenu();
    post('sleep?' + query).then(function (s) { if (s) toast(text); });
  }
  $('p-sleep').addEventListener('click', function () { openSleep($('p-sleep')); });

  // The Jam's sheet: starting one, the code that invites to it with who is in it, and ending it.
  var jamAsk = null;       // runs while a Jam asked for has not come
  function openJam(from) {
    menu.track = null;
    menu.list = null;
    menu.info = null;
    menu.from = from;
    menu.armed = true;
    $('m-art').className = 'm-art drawn';
    $('m-art').style.backgroundImage = '';
    setIcon($('m-icon'), 'jam');
    $('m-title').textContent = 'Jam';
    showMenu();
    drawJam();
  }

  var jamDrawn = null;
  function jamState() {
    var s = status || {}, others = (s.jam || []).filter(function (m) { return !m.you; });
    return { link: s.jam_link || null, people: s.jam || [], others: others, inside: !!s.jam_link || others.length > 0 };
  }
  function drawJam(changed) {
    var jam = jamState(), rows = [], key = JSON.stringify([jam.link, jam.people, !!jamAsk]);
    if (changed && key === jamDrawn) return;
    jamDrawn = key;
    if (jam.link) { clearTimeout(jamAsk); jamAsk = null; }
    $('m-sub').textContent = !jam.inside ? 'Listen together' : !jam.others.length ? 'Nobody has joined yet' : jam.others.length === 1 ? 'You and ' + jam.others[0].name : 'You and ' + jam.others.length + ' others';
    if (jam.link) {
      rows.push({ qr: endpoint('jam/qr?of=' + encodeURIComponent(jam.link)) });
      rows.push({ note: 'Scan it with a phone to join', center: true });
    } else if (!jam.inside) {
      rows.push({ note: 'Friends scan a code with their phone, hear what plays here and add songs to it.' });
      rows.push(jamAsk ? { note: 'Starting\u2026' } : { key: 'start', icon: 'jam', label: 'Start a Jam', run: startJam });
    }
    if (jam.inside) {
      jam.others.slice(0, 4).forEach(function (m, i) { rows.push({ person: m, at: i + 1 }); });
      if (jam.others.length > 4) rows.push({ note: 'and ' + (jam.others.length - 4) + ' more' });
      // the focus waits here, not on what ends it for everyone
      rows.push({ key: 'done', icon: 'check', label: 'Done', run: function () { closeMenu(); } });
      rows.push({ key: 'end', icon: 'playlist-remove', label: jam.link ? 'End the Jam' : 'Leave the Jam', run: function () {
        closeMenu();
        post('jam/end').then(function (s) { if (s) toast(jam.link ? 'The Jam has ended' : 'You left the Jam'); });
      } });
    }
    menuRows(rows, 'jam', changed);
  }

  function startJam() {
    post('jam/start').then(function (s) {
      if (!s) return;
      clearTimeout(jamAsk);
      jamAsk = setTimeout(function () {
        jamAsk = null;
        if (menu.open && menu.level === 'jam') drawJam(true);
      }, 10000);
      if (menu.open && menu.level === 'jam') drawJam(true);
    });
  }
  $('p-jam-btn').addEventListener('click', function () { openJam($('p-jam-btn')); });

  function closeMenu(keepFocus) {
    if (!menu.open) return;
    menu.open = false;
    $('menu').classList.remove('open');
    if (player.open) wake();
    if (!keepFocus && menu.from && usable(menu.from)) focus(menu.from, true);
    else if (!keepFocus && player.open) focus($('p-toggle'));
  }

  // One row: { icon, label, run, more (a list follows), thumb, round, back }
  function menuRows(rows, level, keepFocus) {
    var box = $('m-list');
    var had = document.activeElement && box.contains(document.activeElement) ? document.activeElement.__key : null;
    menu.level = level;
    $('menu').classList.toggle('typing', level === 'new');
    box.innerHTML = '';
    rows.forEach(function (r) {
      if (r.note) { box.appendChild(h('div', { class: 'm-note' + (r.center ? ' center' : ''), text: r.note })); return; }
      if (r.qr) { box.appendChild(h('div', { class: 'm-qr', style: 'background-image:' + cssUrl(r.qr) })); return; }
      if (r.person) { box.appendChild(h('div', { class: 'm-person' }, [face(r.person, r.at), h('span', { text: r.person.name }), r.person.host ? h('i', { text: 'Host' }) : null])); return; }
      if (r.input !== undefined) {
        var field = h('input', { class: 'm-input focusable', type: 'text', autocomplete: 'off', spellcheck: 'false', 'aria-label': r.label });
        field.value = r.input;
        box.appendChild(field);
        return;
      }
      var lead = r.thumb !== undefined ? h('i', { class: 'm-thumb' + (r.round ? ' round-art' : '') }) : icon(r.icon);
      if (r.thumb) lead.style.backgroundImage = cssUrl(sized(r.thumb, 'small'));
      var el = h('button', { class: 'm-item focusable' + (r.back ? ' back' : '') }, [lead, h('span', { text: r.label }), r.more ? h('i', { class: 'icon chev', style: '--i:url(' + ICONS + 'chevron-right.svg)' }) : null]);
      el.__key = r.key || r.label;
      el.__back = !!r.back;
      el.__more = !!r.more;
      el.addEventListener('click', function () { r.run(); });
      box.appendChild(el);
    });
    var again = null;
    if (keepFocus && had) each(box.children, function (el) { if (!again && el.__key === had) again = el; });
    var first = again || box.querySelector('.m-input') || box.querySelector('.m-item:not(.back)') || box.querySelector('.m-item');
    if (first) { first.focus({ preventScroll: true }); first.scrollIntoView({ block: 'nearest' }); }
    if (first && first.tagName === 'INPUT') first.select();   // typing replaces the name offered
    box.scrollTop = again ? box.scrollTop : 0;
  }

  function menuMain(keepFocus) {
    var t = menu.track, info = menu.info;
    // what plays has its heart in the status, whoever set it
    var liked = status && status.track && status.track.id === t.id ? !!status.liked : !!(info && info.liked);
    var artists = info ? info.artists : [];
    var albumId = (info && info.album_id) || t.album_id;
    var rows = [
      { key: 'next', icon: 'next', label: 'Play next', run: function () { queueSong(t, true); } },
      { key: 'queue', icon: 'queue-add', label: 'Add to queue', run: function () { queueSong(t, false); } },
      { key: 'like', icon: liked ? 'heart-solid' : 'heart', label: liked ? 'Remove from Liked Songs' : 'Add to Liked Songs', run: function () { likeSong(t, !liked); } },
      { key: 'playlist', icon: 'playlist-add', label: 'Add to playlist', more: true, run: menuPlaylists },
      menu.list ? { key: 'remove', icon: 'playlist-remove', label: 'Remove from this playlist', run: function () { removeFromPlaylist(t, menu.list); } } : null,
      { key: 'radio', icon: 'radio', label: 'Go to song radio', run: function () { songRadio(t); } }
    ].filter(Boolean);
    if (albumId) rows.push({ key: 'album', icon: 'album', label: 'Go to album', run: function () { goTo({ kind: 'album', id: albumId, name: (info && info.album) || t.album, subtitle: t.artists, cover: (info && info.cover) || t.cover }); } });
    if (artists.length === 1) rows.push({ key: 'artist', icon: 'artist', label: 'Go to artist', run: function () { goTo(artistItem(artists[0])); } });
    if (artists.length > 1) rows.push({ key: 'artist', icon: 'artist', label: 'Go to artists', more: true, run: menuArtists });
    menuRows(rows, 'main', keepFocus);
  }

  function artistItem(a) { return { kind: 'artist', id: a.id, name: a.name, subtitle: 'Artist', cover: a.cover }; }

  function menuArtists() {
    var rows = [{ icon: 'chevron-right', label: 'Back', back: true, run: function () { menuMain(); } }];
    menu.info.artists.forEach(function (a) { rows.push({ thumb: a.cover || null, round: true, label: a.name, key: a.id, run: function () { goTo(artistItem(a)); } }); });
    menuRows(rows, 'artists');
  }

  function menuPlaylists() {
    var t = menu.track;
    menuRows([{ icon: 'chevron-right', label: 'Back', back: true, run: function () { menuMain(); } }, { note: 'Loading your playlists\u2026' }], 'playlists');
    api('playlists').then(function (lists) {
      if (!menu.open || menu.track !== t || menu.level !== 'playlists') return;
      var mine = lists.filter(function (p) { return p.editable; });
      var rows = [{ icon: 'chevron-right', label: 'Back', back: true, run: function () { menuMain(); } },
        { icon: 'add', label: 'New playlist', more: true, run: menuNewPlaylist }];
      mine.forEach(function (p) {
        rows.push({ thumb: p.cover || (p.covers && p.covers[0]) || null, label: p.name, key: p.id, run: function () { addToPlaylist(t, p); } });
      });
      menuRows(rows, 'playlists');
    }).catch(function (e) { toast('Playlists did not load: ' + e.message); menuMain(); });
  }

  // A new playlist with the song in it, named after it unless another name is typed.
  function menuNewPlaylist() {
    var t = menu.track;
    menuRows([{ icon: 'chevron-right', label: 'Back', back: true, run: menuPlaylists },
      { input: t.name, label: 'Name of the playlist' },
      { icon: 'check', label: 'Create', run: function () { createPlaylist(t, $('m-list').querySelector('.m-input').value.trim()); } }], 'new');
  }

  function createPlaylist(t, name) {
    if (!name) { toast('The playlist needs a name'); return; }
    closeMenu();
    post('playlist/new?name=' + encodeURIComponent(name) + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (s) toast('Made ' + name + ' with ' + t.name);
    });
  }

  function removeFromPlaylist(t, p) {
    closeMenu();
    post('playlist/remove?playlist=' + encodeURIComponent(p.id) + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (s) toast('Removed from ' + p.name);
    });
  }

  function queueSong(t, next) {
    closeMenu();
    post('queue/add?id=' + encodeURIComponent(t.id) + (next ? '&next=true' : '')).then(function (s) {
      if (s) toast(s.remote ? 'Added to the queue on ' + s.remote.device + ': ' + t.name
        : next ? 'Playing next: ' + t.name : 'Added to queue: ' + t.name);
      if (s && player.queueOn) loadQueue();
    });
  }

  function likeSong(t, saved) {
    closeMenu();
    post('like?saved=' + saved + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (!s) return;
      likedNow(t.id, saved);
      toast(saved ? 'Added to Liked Songs' : 'Removed from Liked Songs');
    });
  }

  function addToPlaylist(t, p) {
    closeMenu();
    post('playlist/add?playlist=' + encodeURIComponent(p.id) + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (s) toast('Added to ' + p.name);
    });
  }

  // The song's radio opens as a list, like a playlist: Play (or a song in it) starts it.
  function songRadio(t) {
    goTo({ kind: 'radio', id: t.id, name: t.name + ' Radio', by: 'With ' + t.artists + ' and more', cover: t.cover });
  }

  // An album or an artist page, from wherever the menu was opened (the player closes first).
  function goTo(item) {
    closeMenu(true);
    if (player.open) closePlayer();
    openItem(item);
  }

  function menuKey(e, k) {
    var box = $('m-list');
    var typing = document.activeElement && document.activeElement.classList.contains('m-input');
    if (typing && [KEY.UP, KEY.DOWN, KEY.ENTER, KEY.BACK, KEY.ESC].indexOf(k) < 0) return;   // the name is typed
    e.preventDefault();
    var items = Array.prototype.slice.call(box.querySelectorAll('.m-item, .m-input'));
    var at = items.indexOf(document.activeElement);
    var root = menu.level === 'main' || menu.level === 'sleep' || menu.level === 'jam';
    if (k === KEY.BACK || k === KEY.ESC || (k === KEY.LEFT && !root)) {
      if (menu.level === 'new') menuPlaylists(); else if (!root) menuMain(); else closeMenu();
      return;
    }
    if (k === KEY.ENTER && typing) { if (!e.repeat) createPlaylist(menu.track, document.activeElement.value.trim()); return; }
    if (k === KEY.UP || k === KEY.DOWN) {
      var next = items[Math.max(0, Math.min(items.length - 1, (at < 0 ? 0 : at + (k === KEY.DOWN ? 1 : -1))))];
      if (next) { next.focus({ preventScroll: true }); next.scrollIntoView({ block: 'nearest' }); }
      return;
    }
    if (k === KEY.RIGHT && items[at] && items[at].__more) { items[at].click(); return; }
    // OK picks only once the press that opened the menu was let go
    if (k === KEY.ENTER && menu.armed && !e.repeat && items[at]) items[at].click();
  }

  $('p-more').addEventListener('click', function () { if (status && status.track) openMenu(status.track, $('p-more'), true); });

  // ---------- settings: categories on the left, the rows of the focused one on the right ----------
  // A row is a switch (its value is true or false), a choice (`options`: [value, text]), a step
  // (`step`: a number moved by Left and Right), something to do (`run`) or a fact (`fact`: its text).
  function minutes(n) { return n === 1 ? '1 minute' : n + ' minutes'; }
  function percent(n) { return [n, n + '%']; }
  var CATEGORIES = [
    { name: 'Playback', icon: 'play', rows: function () { return [
      { key: 'autoplay', label: 'Autoplay', note: 'When the queue runs out, songs like the last one go on' },
      { key: 'upnext', label: '\u201cUp next\u201d card', note: 'Shows the next song in the last seconds of this one' },
      { key: 'idle_player', label: 'Open the player by itself', note: 'On Home, while music plays and no key is pressed', options: [[0, 'Never']].concat([1, 3, 5, 10].map(function (n) { return [n, 'After ' + minutes(n)]; })) }
    ]; } },
    { name: 'Lyrics', icon: 'mic', rows: function () { return [
      { key: 'lyrics', label: 'Show lyrics', note: 'When the player opens. Its own button still turns them on and off' },
      { key: 'lyrics_words', label: 'Word by word', note: 'Where the song has it. Otherwise the whole line lights up' },
      { key: 'lyrics_shift', label: 'Timing', note: 'Left if the words come too late, right if they come too early', step: 10, min: -500, max: 500,
        text: function (n) { return !n ? 'As measured' : Math.abs(n) + ' ms ' + (n < 0 ? 'earlier' : 'later'); } }
    ]; } },
    { name: 'Display', icon: 'device-tv', rows: function () { return [
      { key: 'night', label: 'Open in night mode', note: 'The dark player: a small cover, the title and no lyrics', options: [['last', 'As I left it'], ['always', 'Always'], ['never', 'Never']] },
      { key: 'night_light', label: 'Night mode brightness', note: 'How bright it stays until a key is pressed', options: [6, 12, 20, 35, 50].map(percent) },
      { key: 'ambient', label: 'Cover in the background', note: 'The blurred cover behind the app. Off, the background is black' }
    ]; } },
    { name: 'Volume and sleep', icon: 'volume-high', rows: function () { return [
      { key: 'slider_max', label: 'Highest volume from the app', note: 'The volume bar in the player stops here. The remote goes further', options: [20, 30, 40, 50, 60, 80].map(percent).concat([[100, 'No limit']]) },
      { key: 'sleep_off', label: 'Sleep timer turns the TV off', note: 'Only when Mareea is on the screen. Off, just the music stops' }
    ]; } },
    { name: 'Spotify', icon: 'user', about: true, rows: function (a) { return [
      { label: 'Account', fact: a.account },
      { label: 'This TV in Spotify', fact: a.device },
      { label: 'Plays through', fact: a.soloist ? 'Spotify Soloist, lossless' : 'librespot, 320 kbps' },
      a.soloist ? { label: 'Songs kept on the TV', fact: gigabytes(a.cache_mb) + ' of ' + gigabytes(a.cache_max_mb) } : null,
      a.soloist ? { label: 'Clear the kept songs', note: 'They are fetched again when they play. What plays now stays', run: clearCache, text: 'Clear' } : null,
      a.soloist
        ? { label: 'Remove lossless', note: 'Gives its room on the TV back. Songs then play at 320 kbps', run: removeLossless, text: 'Remove' }
        : { label: 'Lossless', note: 'An add-on from Spotify, set up with your phone', run: function () { openLossless(false); }, text: 'Set up' }
    ]; } },
    { name: 'About', icon: 'info', about: true, rows: function (a) { return [
      { label: 'Mareea', fact: a.version + (newer ? '' : newer === null ? ', the newest' : '') },
      newer ? { label: 'Mareea ' + newer.version + ' is out', note: 'Homebrew Channel installs it, ' + newer.size_mb + ' MB. Mareea closes meanwhile', run: offerUpdate, text: 'Update' } : null,
      { key: 'updates', label: 'Look for updates', note: 'Asks GitHub for the newest version at every start' },
      { label: 'Build', fact: a.commit ? a.commit + ', ' + a.date : 'Unknown' },
      { label: 'Built on', fact: 'Sonora ' + a.sonora },
      a.soloist ? { label: 'Spotify Soloist', fact: a.soloist } : null,
      a.loader ? { label: 'TV app', fact: a.loader } : null,
      a.tv ? { label: 'TV', fact: a.tv.model + ', webOS ' + a.tv.webos + ', firmware ' + a.tv.firmware } : null,
      { label: 'Running for', fact: span(a.uptime_s) },
      { label: 'Memory', fact: a.memory_mb + ' MB' + (a.soloist ? ' and Soloist ' + a.soloist_mb + ' MB' : '') + (a.memory_free_mb ? ', ' + gigabytes(a.memory_free_mb) + ' free on the TV' : '') },
      a.disk_free_mb ? { label: 'Storage', fact: gigabytes(a.disk_free_mb) + ' free' } : null,
      a.address ? { label: 'On a laptop or phone', fact: a.address.replace('http://', '') } : null,
      a.address && a.token ? { label: 'The first time, add', fact: '/?token=' + a.token } : null,
      { words: 'Made for this TV on top of Sonora (GPL-3.0-or-later) and librespot (MIT). Icons by Hugeicons (MIT) and Lucide (ISC), set in Inter (OFL). Not made by or with Spotify or LG.' }
    ]; } }
  ];
  function gigabytes(mb) { return mb < 1000 ? mb + ' MB' : (mb / 1024).toFixed(1) + ' GB'; }
  function span(s) {
    var d = Math.floor(s / 86400), hrs = Math.floor(s % 86400 / 3600), min = Math.floor(s % 3600 / 60);
    return d ? d + (d === 1 ? ' day, ' : ' days, ') + hrs + ' h' : hrs ? hrs + ' h ' + min + ' min' : min + ' min';
  }

  var category = null;   // the one whose rows are shown
  var about = null;      // what sonorad last said of itself
  CATEGORIES.forEach(function (c) {
    c.el = h('button', { class: 'set-cat focusable' }, [icon(c.icon), h('span', { text: c.name })]);
    c.el.__cat = c;
    c.el.addEventListener('focus', function () { showCategory(c); });
    c.el.addEventListener('click', function () { focus($('set-rows').querySelector('.set-row')); });
    $('set-cats').appendChild(c.el);
  });

  function showCategory(c) {
    if (category === c) return;
    category = c;
    CATEGORIES.forEach(function (x) { x.el.classList.toggle('on', x === c); });
    drawCategory();
    if (c.about) loadAbout();
  }

  function loadAbout() {
    api('about').then(function (a) {
      about = a;
      if (view === 'settings' && category && category.about) drawCategory();
    }).catch(function (e) { toast('Could not read this: ' + e.message); });
  }

  function drawCategory() {
    var box = $('set-rows'), had = document.activeElement;
    var at = box.contains(had) ? Array.prototype.indexOf.call(box.children, had) : -1;
    box.innerHTML = '';
    if (category.about && !about) { box.appendChild(h('div', { class: 'empty', text: 'Reading\u2026' })); return; }
    category.rows(about).forEach(function (row) { if (row) box.appendChild(setRow(row)); });
    if (at >= 0) focus(box.children[Math.min(at, box.children.length - 1)], true);
  }

  function setRow(row) {
    if (row.words) return h('button', { class: 'set-row fact words focusable' }, [h('span', { class: 'set-text' }, [h('i', { text: row.words })])]);
    var value = h('span', { class: 'set-value' });
    var el = h('button', { class: 'set-row focusable' + (row.fact !== undefined ? ' fact' : '') }, [
      h('span', { class: 'set-text' }, [h('b', { text: row.label }), row.note ? h('i', { text: row.note }) : null]), value]);
    el.__row = row;
    el.__value = value;
    drawValue(el);
    el.addEventListener('click', function () {
      if (row.run) row.run();
      else if (row.options) nudgeSetting(row, 1, true);
      else if (row.key && !row.step) change(row.key, !set[row.key]);
    });
    return el;
  }

  function drawValue(el) {
    var row = el.__row, value = el.__value;
    value.innerHTML = '';
    if (row.fact !== undefined) { value.textContent = row.fact; return; }
    if (row.run) { value.textContent = row.text; return; }
    if (!row.options && !row.step) { value.appendChild(h('span', { class: 'switch' + (set[row.key] ? ' on' : '') })); return; }
    var at = place(row), text = row.step ? row.text(set[row.key]) : at < 0 ? String(set[row.key]) : row.options[at][1];
    value.appendChild(h('i', { class: 'icon' + (canNudge(row, -1) ? '' : ' end'), style: '--i:url(' + ICONS + 'chevron-right.svg)' }));
    value.appendChild(h('span', { text: text }));
    value.appendChild(h('i', { class: 'icon' + (canNudge(row, 1) ? '' : ' end'), style: '--i:url(' + ICONS + 'chevron-right.svg)' }));
  }

  function place(row) {
    var at = -1;
    (row.options || []).forEach(function (o, i) { if (o[0] === set[row.key]) at = i; });
    return at;
  }
  function canNudge(row, dir) {
    if (row.step) return dir < 0 ? set[row.key] > row.min : set[row.key] < row.max;
    return !!row.options[place(row) + dir];
  }

  // Left and Right move a choice or a step and stop at its ends; OK (`around`) goes round a choice.
  function nudgeSetting(row, dir, around) {
    if (row.step) { change(row.key, Math.max(row.min, Math.min(row.max, set[row.key] + dir * row.step))); return; }
    var at = place(row) + dir;
    if (around) at = at % row.options.length;
    if (row.options[at]) change(row.key, row.options[at][0]);
  }

  // Shown at once, sent when the presses stop, so a held key moves a step without a request each.
  var changes = {}, changeTimer = null;
  function change(key, value) {
    if (set[key] === value) return;
    var now = {};
    Object.keys(set).forEach(function (k) { now[k] = set[k]; });
    now[key] = value;
    changes[key] = value;
    applySettings(now);
    clearTimeout(changeTimer);
    changeTimer = setTimeout(function () {
      var sent = JSON.stringify(changes);
      changes = {};
      fetch(endpoint('settings'), { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: sent }).then(function (r) {
        if (!r.ok) return r.text().then(function (t) { throw new Error(t); });
      }).catch(function (e) {
        toast('Not saved: ' + e.message);
        api('settings').then(applySettings).catch(function () {});
      });
    }, 350);
  }

  function applySettings(now) {
    var was = set;
    // a change made here and not sent yet stands over older news
    set = now;
    Object.keys(changes).forEach(function (k) { set[k] = changes[k]; });
    var override = /[?&]lag=(-?\d+)/.exec(params);
    LAG = override ? +override[1] : MEASURED_LAG + set.lyrics_shift;
    lyr.cur = -2;
    $('app').style.setProperty('--night-light', set.night_light / 100);
    document.body.classList.toggle('no-ambient', !set.ambient);
    if (set.ambient && !was.ambient) { amb.url = null; ambientFocus(); }
    if (set.lyrics !== was.lyrics) {
      player.lyricsOn = set.lyrics;
      $('p-lyrics-btn').classList.toggle('on', set.lyrics && !player.queueOn);
      player.el.classList.toggle('lyrics-off', !set.lyrics);
      applyLayout();
    }
    if (set.lyrics_words !== was.lyrics_words && lyricsCache[lyr.id]) renderLyrics(lyricsCache[lyr.id]);
    each($('set-rows').children, function (el) { if (el.__row && el.__row.key) drawValue(el); });
  }

  function clearCache() {
    toast('Clearing\u2026');
    fetch(endpoint('cache/clear'), { method: 'POST' }).then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); }).then(function (c) {
      toast(c.freed_mb ? 'Cleared ' + gigabytes(c.freed_mb) : 'Nothing to clear');
      loadAbout();
    }).catch(function (e) { toast('Could not clear them: ' + e.message); });
  }

  // Left and Right on a row that takes them, Left or Back from the others to their category.
  // Says whether the key was one of these.
  function settingsKey(active, k) {
    if (!active) return false;
    if (active.__cat) {
      if (k !== KEY.RIGHT) return false;
      focus($('set-rows').querySelector('.set-row'));
      return true;
    }
    if (!active.classList.contains('set-row')) return false;
    var row = active.__row, moves = row && (row.options || row.step);
    if (k === KEY.BACK || k === KEY.ESC || (k === KEY.LEFT && !moves)) { focus(category.el); return true; }
    if (k === KEY.LEFT || k === KEY.RIGHT) { if (moves) nudgeSetting(row, k === KEY.RIGHT ? 1 : -1); return true; }
    var next = k === KEY.DOWN ? active.nextElementSibling : k === KEY.UP ? active.previousElementSibling : null;
    if (next) focus(next);
    return !!next || k === KEY.DOWN;
  }

  $('gear').addEventListener('click', function () {
    if (view === 'settings') return;
    about = null;
    category = null;
    show('settings', true);
    focus(CATEGORIES[0].el, true);
  });

  // ---------- frame meter (?fps) and the bench sonorad starts (POST /api/perf?tv=0|1) ----------
  // rAF intervals stand in for frame times: a busy main thread or a GPU behind both stretch them.
  function meter() {
    var m = { frames: 0, long: 0, worst: 0, gaps: [], on: true, t0: performance.now(), last: 0 };
    function frame(t) {
      if (!m.on) return;
      if (m.last) { var dt = t - m.last; m.gaps.push(dt); if (dt > 50) m.long++; if (dt > m.worst) m.worst = dt; }
      m.last = t;
      m.frames++;
      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
    m.stop = function () {
      m.on = false;
      var span = performance.now() - m.t0;
      var sorted = m.gaps.slice().sort(function (a, b) { return a - b; });
      var p95 = sorted.length ? sorted[Math.floor(sorted.length * 0.95)] : 0;
      return { fps: +(m.frames * 1000 / Math.max(1, span)).toFixed(1), p95: Math.round(p95), worst: Math.round(m.worst), long: m.long };
    };
    return m;
  }

  if (/[?&]fps\b/.test(params)) {
    var fpsBox = h('div', { class: 'fps' });
    document.body.appendChild(fpsBox);
    (function round() {
      var m = meter();
      setTimeout(function () { var r = m.stop(); fpsBox.textContent = r.fps + ' fps, p95 ' + r.p95 + ' ms'; round(); }, 2000);
    })();
  }

  function report(text) { fetch(endpoint('perf'), { method: 'POST', body: text }).catch(function () {}); }

  // There is no inspector on the TV: script errors land in sonorad's log.
  window.addEventListener('error', function (e) {
    report('error ' + e.message + ' at ' + String(e.filename).replace(/^.*\//, '') + ':' + e.lineno + ':' + e.colno);
  });

  function box(id) {
    var r = $(id).getBoundingClientRect();
    return Math.round(r.left) + ',' + Math.round(r.top) + ' ' + Math.round(r.width) + 'x' + Math.round(r.height);
  }

  // Steps through the UI the way the remote would and posts frame rates per phase to sonorad's log.
  var benching = false;
  function bench(opts) {
    if (benching) return;
    benching = true;
    if (opts.pages) { pagesBench(); return; }
    if (opts.sheets) { sheetsBench(); return; }
    var keepTv = TV;
    if (typeof opts.tv === 'boolean') setTv(opts.tv);
    var label = TV ? 'tv' : 'full';
    var keys = null;
    // JS per press, and press → the frame it changed being done (what the eye waits for)
    function press(dir) {
      var t0 = performance.now();
      move(dir);
      var dt = performance.now() - t0;
      keys.n++; keys.total += dt; keys.worst = Math.max(keys.worst, dt);
      var counted = keys;
      afterFrame(function () { var f = performance.now() - t0; counted.frame += f; counted.frameWorst = Math.max(counted.frameWorst, f); });
    }
    function presses(list, every) {
      return function (done) {
        var i = 0;
        (function next() {
          if (i >= list.length) { setTimeout(done, 700); return; }
          press(list[i++]);
          setTimeout(next, every);
        })();
      };
    }
    function wait(ms) { return function (done) { setTimeout(done, ms); }; }
    function act(fn) { return function (done) { fn(); done(); }; }
    // Home → Search → Library → Home, each switch timed to the frame it is on screen; `cls` on the body meanwhile
    function tabRound(cls) {
      return function (done) {
        var order = ['search', 'library', 'home'], times = [];
        if (cls) document.body.classList.add(cls);
        (function next() {
          var name = order.shift();
          if (!name) {
            if (cls) document.body.classList.remove(cls);
            out.push((cls || 'glide') + ' ' + times.join(' '));
            focus($('hero-play'), true);
            setTimeout(done, 300);
            return;
          }
          var t0 = performance.now();
          show(name, false);
          afterFrame(function () { times.push(name + ' ' + Math.round(performance.now() - t0)); });
          setTimeout(next, 900);
        })();
      };
    }
    var steps = [
      ['', act(function () { if (player.open) closePlayer(); show('home', false); focus($('hero-play'), true); })],
      ['', wait(1200)],
      ['home-idle', wait(3000)],
      ['home-nav', presses(['down', 'right', 'right', 'right', 'right', 'right', 'right', 'down', 'left', 'left', 'left', 'down', 'right', 'right', 'up', 'up', 'up', 'up'], 280)],
      ['', act(function () { openItem({ kind: 'liked', id: '', name: 'Liked Songs', subtitle: 'Playlist', cover: null }); })],
      ['', wait(3500)],
      ['', act(function () {
        var rows = document.querySelectorAll('#d-list .trk');
        var r0 = rows[0] && rows[0].getBoundingClientRect(), r1 = rows[1] && rows[1].getBoundingClientRect();
        out.push('list-layout ' + rows.length + ' rows, first ' + (r0 ? Math.round(r0.left) + ',' + Math.round(r0.top) + ' ' + Math.round(r0.width) + 'x' + Math.round(r0.height) : 'none') +
          ', second at ' + (r1 ? Math.round(r1.left) + ',' + Math.round(r1.top) : 'none'));
      })],
      ['list-nav', presses(['down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'down', 'up', 'up', 'up', 'up'], 220)],
      ['', act(function () { back(); show('home', false); focus($('hero-play'), true); })],
      ['', wait(800)],
      // the tab pill sliding: Home → Search → Library → Home
      ['tabs', tabRound('')],
      // the same without the pill's slide and the tabs' colour fade, to see what they cost
      ['tabs-still', tabRound('no-glide')],
      // Search's genre tiles: moving over them, then one genre's page
      ['', act(function () { show('search', false); loadGenres(); })],
      ['', wait(2500)],
      ['', act(function () {
        var tiles = document.querySelectorAll('#genre-grid .genre');
        var r = tiles[0] && tiles[0].getBoundingClientRect();
        out.push('genres ' + tiles.length + ' tiles, first ' + (r ? Math.round(r.left) + ',' + Math.round(r.top) + ' ' + Math.round(r.width) + 'x' + Math.round(r.height) + ' ' + tiles[0].style.backgroundColor : 'none'));
        if (tiles[0]) focus(tiles[0], true);
      })],
      ['genre-nav', presses(['right', 'right', 'right', 'down', 'down', 'left', 'left', 'down', 'up', 'up', 'up'], 280)],
      ['genre-open', function (done) {
        var el = document.activeElement;
        if (el && el.__item && el.__item.kind === 'genre') openGenre(el.__item);
        setTimeout(done, 2500);
      }],
      ['', act(function () {
        var el = document.activeElement;
        out.push('genre-page "' + $('g-title').textContent + '" ' + document.querySelectorAll('#g-sections .section:not(.skeleton)').length + ' rows, focus ' + (el && el.__item ? el.__item.name : el ? el.className : 'none') + ', tab ' + $('tabs').getAttribute('data-at'));
        if (view === 'genre') back();
        out.push('back-to ' + view + ' focus ' + (document.activeElement && document.activeElement.__item ? document.activeElement.__item.name : 'none'));
        show('home', false);
        focus($('hero-play'), true);
      })],
      // the light coming back to what plays settles first (it waits AMBIENT_REST, then fades .8 s)
      ['', wait(1800)]
    ];
    if (playing()) {
      steps.push(['player-open', function (done) { openPlayer($('hero-art')); setTimeout(done, 1400); }]);
      steps.push(['player-idle', function (done) {
        var note = document.querySelector('#p-lines .ly-credit');
        out.push('credit "' + (note ? note.textContent : 'none') + '" last ' + !!(note && !note.nextSibling));
        setTimeout(done, 6000);
      }]);
      steps.push(['player-active', function (done) { wake(); presses(['left', 'left', 'right', 'up', 'down'], 400)(done); }]);
      steps.push(['player-night', function (done) {
        var was = player.night;
        setNight(true, false);
        setTimeout(function () { wake(); }, 2000);
        setTimeout(function () { out.push('night-layout art ' + box('p-art') + ' title ' + box('p-ntitle') + ' controls ' + box('p-controls') + ' toggle ' + box('p-toggle')); }, 3200);
        setTimeout(function () { setNight(was, false); done(); }, 6000);
      }]);
      steps.push(['jam', function (done) {
        var real = status.jam;
        renderJam([{ name: 'Test Listener', image: null, host: true, you: true }, { name: 'Ana Pop', image: status.track.cover, host: false, you: false },
          { name: 'Mihai', image: null, host: false, you: false }, { name: 'Ioana', image: null, host: false, you: false }]);
        setTimeout(function () { out.push('jam-layout ' + box('p-jam') + ' "' + $('p-jam-sub').textContent + '" faces ' + $('p-jam-faces').children.length); }, 900);
        setTimeout(function () { renderJam(real); done(); }, 2500);
      }]);
      steps.push(['jam-note', function (done) {
        var seen = jamSeen;
        jamSeen = { me: { id: 'me', name: 'Test', you: true } };
        jamNotes([{ id: 'me', name: 'Test', you: true }, { id: 'ana', name: 'Ana Pop', image: status.track.cover }]);
        jamSeen = seen;   // the note is queued; the next status compares against the real list again
        setTimeout(function () { out.push('jamnote-layout ' + box('jamnote') + ' "' + $('jn-name').textContent + ' ' + $('jn-what').textContent + '"'); }, 1200);
        setTimeout(done, 5500);
      }]);
      if (status.next) {
        steps.push(['upnext', function (done) {
          showUpNext(status.next, 2500);
          setTimeout(function () { out.push('upnext-layout ' + box('upnext') + ' "' + $('un-title').textContent + '"'); }, 1200);
          setTimeout(done, 3000);
        }]);
      }
      steps.push(['player-close', function (done) { closePlayer(); setTimeout(done, 1200); }]);
    }
    var out = [];
    var i = 0;
    (function next() {
      if (i >= steps.length) {
        if (typeof opts.tv === 'boolean') setTv(keepTv);
        benching = false;
        lastInput = Date.now();   // a bench counts as activity: the idle player waits another minute
        var g = document.createElement('canvas').getContext('2d');
        var heap = window.performance && performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) + ' of ' + Math.round(performance.memory.totalJSHeapSize / 1048576) + ' MB' : 'unknown';
        report('bench ' + label + ' (canvas filter ' + (typeof g.filter === 'string') + ') ' + out.join(' | ') + ' | tint ' + tintShown + ' dock ' + $('dock').style.backgroundColor + ' | JS heap ' + heap);
        return;
      }
      var step = steps[i++];
      if (!step[0]) { step[1](next); return; }
      keys = { n: 0, total: 0, worst: 0, frame: 0, frameWorst: 0 };
      var m = meter();
      step[1](function () {
        var r = m.stop();
        if (keys.n) {
          r.key = +(keys.total / keys.n).toFixed(1); r.keyWorst = Math.round(keys.worst);
          r.keyToFrame = Math.round(keys.frame / keys.n); r.keyToFrameWorst = Math.round(keys.frameWorst);
        }
        out.push(step[0] + ' ' + JSON.stringify(r));
        next();
      });
    })();
  }

  // A sheet on the right opened over whatever is on screen, the focus going up and down it, on its glass and
  // on a plain ground in turn (POST /api/perf/run?sheets=true). Logs "bench sheets".
  function sheetsBench() {
    var turns = ['glass', 'plain', 'glass', 'plain'], out = [];
    (function next() {
      var turn = turns.shift();
      if (!turn) {
        document.body.classList.remove('plain-sheets');
        benching = false;
        lastInput = Date.now();
        report('bench sheets (' + (player.open ? 'player' : view) + ', ' + (TV ? 'tv' : 'full') + '): ' + out.join(' | '));
        return;
      }
      document.body.classList.toggle('plain-sheets', turn === 'plain');
      var opening = meter();
      openSleep(document.activeElement);
      setTimeout(function () {
        var o = opening.stop(), m = meter(), n = 0;
        var press = setInterval(function () { menuKey({ preventDefault: function () {} }, n++ % 8 < 4 ? KEY.DOWN : KEY.UP); }, 280);
        setTimeout(function () {
          clearInterval(press);
          out.push(turn + ' open ' + JSON.stringify(o) + ' moving ' + JSON.stringify(m.stop()));
          closeMenu();
          setTimeout(next, 700);
        }, 3000);
      }, 600);
    })();
  }

  // Page switches with each suspect cost turned off in turn, three opens each, the list already
  // in the UI's cache so only drawing counts (POST /api/perf/run?pages=true). Logs "bench pages".
  function pagesBench() {
    var item = featured && featured.item.kind === 'playlist' ? featured.item : { kind: 'liked', id: '', name: 'Liked Songs', subtitle: 'Playlist', cover: null };
    var rows = FIRST_ROWS;
    // 2026-11-26 on the TV, before covers went in a frame later and 10 rows first: base ~170 ms,
    // no-view-anim and no-ambient no better, no-thumbs ~120, 8 rows ~145, all four off ~80
    var variants = [
      ['base', {}], ['no-thumbs', { noThumbs: true }], ['rows-24', { rows: 24 }],
      ['no-view-anim', { noViewAnim: true }], ['all-off', { noViewAnim: true, noAmbient: true, noThumbs: true, rows: 6 }]
    ];
    var out = [], v = 0, rep = 0, times = [];
    if (player.open) closePlayer();
    show('home', false);
    getList(listPath(item), Infinity).then(next, next);
    function next() {
      if (rep === 3) { out.push(variants[v][0] + ' ' + times.join('/')); times = []; rep = 0; v++; }
      if (v === variants.length) {
        tune = {}; FIRST_ROWS = rows; document.body.classList.remove('no-view-anim');
        benching = false;
        lastInput = Date.now();
        show('home', false); focus($('hero-play'), true); ambientFocus();
        report('bench pages (' + item.name + ', ' + (TV ? 'tv' : 'full') + '): ' + out.join(' | '));
        return;
      }
      var t = variants[v][1];
      tune = t; FIRST_ROWS = t.rows || rows; document.body.classList.toggle('no-view-anim', !!t.noViewAnim);
      show('home', false);
      setTimeout(function () {
        lastOpen = null;
        getList(listPath(item), Infinity);   // keep it cached past the minute
        openItem(item);
        setTimeout(function () { times.push(lastOpen ? lastOpen.total : -1); rep++; next(); }, 1600);
      }, 1000);
    }
  }

  // the top bar darkens what scrolls under it (on the TV instead of a mask on the page)
  var scrolled = false;
  $('main').addEventListener('scroll', function () {
    var on = this.scrollTop > 8;
    if (on !== scrolled) { scrolled = on; document.body.classList.toggle('scrolled', on); }
  }, { passive: true });

  // ---------- the TV app's comings and goings: once it leaves the screen, sonorad stops the ----------
  // music, closes the app and ends; the screen saver over it is no leave.
  function tellShown() {
    var seen = endpoint('ui?shown=' + !document.hidden);
    if (navigator.sendBeacon && document.hidden) navigator.sendBeacon(seen);
    else fetch(seen, { method: 'POST' }).catch(function () { online(false); });
  }
  if (IN_APP) {
    document.addEventListener('visibilitychange', tellShown);
    document.addEventListener('webOSRelaunch', tellShown);
  }

  // ---------- the wizard: the first start's sign-in, and setting up or removing lossless ----------
  // One page at a time over everything else, drawn from what sonorad says every second. While nobody
  // is signed in sonorad only answers the sign-in (setup.rs); lossless is its add-on (lossless.rs),
  // offered once after the first sign-in and from then on in Settings. Its API key is typed on a phone
  // (key.html, from the QR code), as nobody types one with a remote.
  var WIZARD_ASK = 1000;
  // goal: what it is open for ('sign-in', 'lossless' or 'remove'); first: offered by itself
  var wizard = { open: false, goal: '', first: false, drawn: '', back: null, timer: null, from: null };

  // Like api(), but an answer that does not come raises no offline screen: sonorad starting over is
  // part of this.
  function ask(path, body) {
    var how = body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
    return fetch(endpoint(path), how).then(function (r) {
      return r.text().then(function (t) {
        if (!r.ok) { var e = new Error(t || ('HTTP ' + r.status)); e.status = r.status; throw e; }
        return t ? JSON.parse(t) : null;
      });
    });
  }

  function openWizard(goal, first) {
    if (!wizard.open) wizard.from = document.activeElement;
    wizard.open = true;
    wizard.goal = goal;
    wizard.first = !!first;
    if (document.activeElement) document.activeElement.blur();
    $('wizard').classList.remove('hidden');
  }

  function closeWizard() {
    if (!wizard.open) return;
    clearTimeout(wizard.timer);
    wizard.open = false;
    wizard.goal = '';
    wizard.drawn = '';
    $('wizard').classList.add('hidden');
    focus(usable(wizard.from) && wizard.from !== document.body ? wizard.from : view === 'home' ? $('hero-play') : activeTab());
    wizard.from = null;
  }

  // Draws a page: {title, text, steps, busy, trouble, qr, buttons: [{label, run}], back}. Drawn again
  // only when it changed, so the focus stays; `back` is what the Back key does.
  function wizardPage(page) {
    wizard.back = page.back || null;
    $('wz-doing').textContent = page.busy || '';
    $('wz-busy').classList.toggle('hidden', !page.busy);
    var drawn = JSON.stringify([page.title, page.text, page.steps, page.trouble, page.qr, (page.buttons || []).map(function (b) { return b.label; })]);
    if (drawn === wizard.drawn) return;
    var turned = wizard.drawn === '' || JSON.parse(wizard.drawn)[0] !== page.title;
    wizard.drawn = drawn;
    $('wz-title').textContent = page.title;
    $('wz-text').textContent = page.text || '';
    $('wz-steps').innerHTML = '';
    (page.steps || []).forEach(function (step, i) {
      $('wz-steps').appendChild(h('li', null, [h('i', { text: String(i + 1) }), h('span', { text: step })]));
    });
    $('wz-trouble').textContent = page.trouble || '';
    $('wz-qr').classList.toggle('hidden', !page.qr);
    if (page.qr) $('wz-qr').style.backgroundImage = cssUrl(page.qr);
    var box = $('wz-buttons');
    box.innerHTML = '';
    (page.buttons || []).forEach(function (b, i) {
      var el = h('button', { class: 'pill' + (i ? ' ghost' : ''), text: b.label });
      el.addEventListener('click', b.run);
      el.addEventListener('mouseenter', function () { el.focus({ preventScroll: true }); });
      box.appendChild(el);
    });
    if (box.firstChild) box.firstChild.focus({ preventScroll: true });
    if (turned) replay(document.querySelector('.wz-page'), 'turn');
  }

  function wizardKey(e, k) {
    e.preventDefault();
    var buttons = Array.prototype.slice.call($('wz-buttons').children);
    var at = buttons.indexOf(document.activeElement);
    if (k === KEY.BACK || k === KEY.ESC) { if (!e.repeat && wizard.back) wizard.back(); return; }
    if (k === KEY.ENTER) { if (!e.repeat && buttons[at]) buttons[at].click(); return; }
    var step = k === KEY.RIGHT || k === KEY.DOWN ? 1 : k === KEY.LEFT || k === KEY.UP ? -1 : 0;
    var next = buttons[at < 0 ? 0 : at + step];
    if (step && next) next.focus({ preventScroll: true });
  }

  // Nobody is signed in: shown until one of Spotify's apps picks the TV.
  function signIn() {
    openWizard('sign-in');
    setTimeout(function () { splashOut('nobody is signed in'); }, splashLeft());
    if (IN_APP) tellShown();
    watchSignIn();
  }
  function watchSignIn() {
    ask('setup').then(function (s) {
      var done = s.stage === 'done';
      wizardPage({
        title: 'Welcome to Mareea', text: 'Sign in with your phone. You need Spotify Premium.',
        steps: ['Connect your phone to the same Wi-Fi as this TV', 'Open Spotify and play any song', 'Tap the devices icon and pick “' + s.device + '”'],
        busy: done ? 'Signed in. Loading your music…' : s.stage === 'signing-in' ? 'Signing in…' : 'Waiting for your phone…',
        trouble: s.trouble, back: exitApp
      });
      // the sign-in's answers go on for a moment after it, before Home's take over
      wizard.timer = setTimeout(done ? function () { untilAnswering(begin, false); } : watchSignIn, WIZARD_ASK);
    }).catch(function () {
      // signed in between two looks, or sonorad starts again: either way it says which at /api/state
      untilAnswering(begin, false);
    });
  }

  // After Home is asked for: the first time, lossless is offered over it.
  function greet() {
    ask('settings').then(function (s) {
      if (s.welcomed) closeWizard(); else openLossless(true);
    }).catch(closeWizard);
  }

  function openLossless(first) { openWizard('lossless', first); watchLossless(); }
  function removeLossless() {
    openWizard('remove');
    wizardPage({
      title: 'Remove lossless?', text: 'Soloist, its sign-in and the songs it keeps leave the TV. Music stops for a moment, and then plays at 320 kbps.',
      buttons: [{ label: 'Remove', run: function () { losslessDo('remove'); } }, { label: 'Keep it', run: closeWizard }], back: closeWizard
    });
  }

  function losslessDo(what) {
    clearTimeout(wizard.timer);
    ask('lossless/' + what, {}).then(losslessPage).catch(function (e) { toast(e.message, 6000); watchLossless(); });
  }
  function watchLossless() {
    clearTimeout(wizard.timer);
    ask('lossless').then(losslessPage).catch(function () {
      // starting over, to play through it or to remove it
      if (wizard.open) wizardPage({ title: wizard.goal === 'remove' ? 'Removing lossless' : 'Almost there', busy: 'Starting again…' });
      wizard.timer = setTimeout(watchLossless, WIZARD_ASK);
    });
  }
  function leaveLossless() {
    clearTimeout(wizard.timer);
    if (wizard.first) ask('settings', { welcomed: true }).catch(function () { /* offered again next time */ });
    closeWizard();
    if (view === 'settings' && category && category.about) loadAbout();
  }

  // The page for where lossless stands, `l` being sonorad's answer.
  function losslessPage(l) {
    if (!wizard.open) return;
    var cancel = { label: 'Cancel', run: function () { losslessDo('cancel'); } };
    var later = { label: wizard.first ? 'Not now' : 'Close', run: leaveLossless };
    var page;
    if (l.stage === 'removing') page = { title: 'Removing lossless', busy: 'Starting again…' };
    else if (l.stage === 'ready') page = { title: 'Almost there', busy: 'Starting again…' };
    else if (l.stage === 'runtime') page = { title: 'Getting lossless ready', busy: 'Downloading, ' + l.percent + '%', buttons: [cancel], back: cancel.run };
    else if (l.stage === 'program') page = { title: 'Getting lossless ready', busy: 'Downloading Soloist from Spotify…', buttons: [cancel], back: cancel.run };
    else if (l.stage === 'pairing') page = {
      title: 'One last pick', text: 'Soloist signs in by itself, so the TV has to be picked once more.',
      steps: ['Open Spotify on your phone', 'Tap the devices icon and pick this TV'],
      busy: 'Waiting for your phone…', buttons: [cancel], back: cancel.run
    };
    else if (wizard.goal === 'remove') { closeWizard(); toast('Lossless is removed'); if (category && category.about) loadAbout(); return; }
    else if (l.on) page = {
      title: 'Lossless is on', text: 'Songs play in lossless wherever Spotify has them. You can remove it in Settings, under Spotify.',
      buttons: [{ label: 'Start listening', run: leaveLossless }], back: leaveLossless
    };
    else if (!l.installed) page = {
      title: 'Hear it in lossless', trouble: l.trouble,
      text: 'Lossless is an add-on: Soloist, Spotify’s own player. It takes about 40 MB, and usually up to 512 MB for the songs it keeps. You need an API key from Spotify, which your phone helps you get. Without it, songs play at 320 kbps. By setting it up you accept Spotify’s terms of use.',
      buttons: [{ label: 'Set it up', run: function () { losslessDo('install'); } }, later], back: leaveLossless
    };
    else if (!l.key) page = {
      title: 'Your API key', trouble: l.trouble, qr: endpoint('lossless/qr'),
      steps: ['Scan the code with your phone, on this TV\u2019s Wi-Fi', 'Get an API key from Spotify, with the link there', 'Paste it on that page'],
      busy: 'Waiting for your key…', buttons: [later], back: leaveLossless
    };
    else page = {
      title: 'One last pick', trouble: l.trouble, text: 'Your API key is here. The TV still has to be picked in the Spotify app.',
      buttons: [{ label: 'Try again', run: function () { losslessDo('pair'); } }, later], back: leaveLossless
    };
    wizardPage(page);
    clearTimeout(wizard.timer);
    wizard.timer = setTimeout(watchLossless, WIZARD_ASK);
  }

  // ---------- updates ----------
  // sonorad looks whether there is a newer Mareea (update.rs); Homebrew Channel, which the app needs
  // anyway, installs it. webOS ends the app while it is replaced, and it is opened again by hand.
  var UPDATE_AFTER = 20000;         // once the start's own reading is over
  var TOLD_KEY = 'mareea.update';   // the version told of last, so each is told of once
  var newer;                        // undefined until looked up, null when this is the newest
  function lookForUpdate() {
    if (!set.updates) return;
    ask('update').then(function (u) {
      newer = u.newer;
      if (view === 'settings' && category && category.about) drawCategory();
      if (!newer || localStorage.getItem(TOLD_KEY) === newer.version) return;
      localStorage.setItem(TOLD_KEY, newer.version);
      toast('Mareea ' + newer.version + ' is out. Update it in Settings, under About', 8000);
    }).catch(function (e) { report('ui: cannot look for an update: ' + e.message); });
  }

  function offerUpdate(trouble) {
    openWizard('update');
    wizardPage({
      title: 'Update to ' + newer.version + '?', trouble: typeof trouble === 'string' ? trouble : '',
      text: 'Homebrew Channel downloads and installs it. The music stops and Mareea closes. Open it again once the TV says it is installed. Your sign-in, lossless and settings stay.',
      buttons: [{ label: 'Update', run: installUpdate }, { label: 'Not now', run: closeWizard }], back: closeWizard
    });
  }
  var installing = null;   // Homebrew Channel's answers come for as long as this is kept
  function installUpdate() {
    function busy(text) { wizardPage({ title: 'Updating to ' + newer.version, busy: text }); }
    installing = luna('luna://org.webosbrew.hbchannel.service/install',
      { ipkUrl: newer.url, ipkHash: newer.sha256, id: APP_ID, subscribe: true }, function (reply, raw) {
        if (reply.returnValue === false) { installing = null; offerUpdate('It could not be installed: ' + (reply.errorText || raw)); }
        else if (reply.finished) wizardPage({   // seen only if webOS left this page running
          title: 'Mareea ' + newer.version + ' is installed', text: 'Close Mareea and open it again.',
          buttons: [{ label: 'Close', run: exitApp }], back: exitApp
        });
        else busy((reply.statusText || 'Working\u2026') + (reply.progress ? ' ' + Math.round(reply.progress) + '%' : ''));
      });
    if (installing) busy('Asking Homebrew Channel\u2026');
    else offerUpdate('Only the app on the TV can do this');
  }

  // ---------- the splash (splash.css), from the launch until Home is drawn under it ----------
  // index.html draws it first thing and splash.js runs its way in. It goes once Home, the fonts, the
  // hero's picture, the first covers and the light are there (each waited for a little at most), never
  // before the logo and its name are in (SPLASH_MIN from the start of the way in), or after SPLASH_MAX
  // whatever came, and the app comes in under it (body.entering in app.css).
  // Only in the TV app: a page opened on a laptop or by a test starts without it.
  var SPLASH_MIN = 2000, SPLASH_MAX = 15000, ART_WAIT = 2500, COVERS_WAIT = 1500, FIRST_COVERS = 7, AMBIENT_WAIT = 1500;
  var splashOn = false, homeDrawnAt = 0;
  function splashSay(text) {
    var el = $('splash-text');
    if (splashOn && el && el.textContent !== text) el.textContent = text;
  }
  function splashBegin() {
    var el = $('splash');
    if (!el) return;
    if (!IN_APP) { el.parentNode.removeChild(el); return; }
    splashOn = true;
    document.body.classList.add('splashing');
    document.body.classList.add('rows-wait');
    setTimeout(function () { splashOut('Home took too long'); }, SPLASH_MAX);
  }
  // resolves once `url` is loaded, or could not be, or after `most` ms
  function loaded(url, most) {
    return new Promise(function (done) {
      if (!url) { done(); return; }
      var img = new Image();
      img.onload = img.onerror = function () { done(); };
      img.src = url;
      setTimeout(done, most);
    });
  }
  // the first cards' covers, whether drawn as <img> or as a background
  function firstCovers() {
    var arts = Array.prototype.slice.call($('sections').querySelectorAll('.card img, .card .art'), 0, FIRST_COVERS);
    return Promise.all(arts.map(function (el) {
      if (el.tagName === 'IMG') {
        return el.complete ? null : new Promise(function (done) {
          el.addEventListener('load', done);
          el.addEventListener('error', done);
          setTimeout(done, COVERS_WAIT);
        });
      }
      var m = /url\(["']?([^"')]+)/.exec(el.style.backgroundImage || '');
      return loaded(m && m[1], COVERS_WAIT);
    }));
  }
  // how long the splash has to stay yet for its logo and name to have come in
  function splashLeft() {
    var intro = window.splashIntro;
    return Math.max(0, SPLASH_MIN - (Date.now() - launchedAt - (intro ? intro.go : 0)));
  }
  function splashReady() {
    if (!splashOn) return;
    var art = $('hero').__art;
    var fonts = document.fonts && document.fonts.ready ? document.fonts.ready : null;
    Promise.all([fonts, loaded(art ? sized(art, 'large') : null, ART_WAIT), firstCovers(), ambientShown(AMBIENT_WAIT)]).then(function () {
      setTimeout(function () { afterFrame(function () { splashOut('Home ready'); }); }, splashLeft());
    });
  }
  function splashOut(why) {
    if (!splashOn) return;
    splashOn = false;
    var el = $('splash'), body = document.body;
    body.classList.remove('splashing');
    body.classList.add('entering');
    el.classList.add('out');
    setTimeout(function () { body.classList.remove('rows-wait'); }, 380);
    setTimeout(function () {
      body.classList.remove('entering');
      if (el.parentNode) el.parentNode.removeChild(el);
    }, 1400);
    startupReport(why);
  }
  // One line per launch in /tmp/mareea.log: when app.js came (splash.js loads it once the glow
  // breathes), Homebrew Channel answered, sonorad answered, Home was drawn and the splash went, and
  // how smooth the way in was (splash.js counts its frames).
  var launchedAt = (window.performance && performance.timing && performance.timing.navigationStart) || Date.now();
  var scriptAt = Date.now(), execAt = 0, upAt = 0, ranAlready = false;
  function startupReport(why) {
    function at(t) { return t ? ((t - launchedAt) / 1000).toFixed(2) + ' s' : '-'; }
    var intro = window.splashIntro;
    report('startup: ' + (ranAlready ? 'sonorad ran already, ' : '') + 'app.js ' + at(scriptAt) + ', Homebrew Channel answered ' + at(execAt) +
      ', sonorad answered ' + at(upAt) + ', home drawn ' + at(homeDrawnAt) + ', splash gone ' + at(Date.now()) + ' after the launch (' + why + ')' +
      (intro && intro.frames ? '; way in from ' + intro.go + ' ms: ' + intro.frames + ' frames, longest ' + intro.longest + ' ms, gaps ' +
        (intro.gaps.join(' ') || 'none') + ' (ms after the launch: length), ' + intro.marks.join(', ') : ''));
  }

  // ---------- sonorad, started by the app ----------
  // bin/start.sh runs as root through Homebrew Channel and does nothing while sonorad runs, so it is
  // asked at once and the page looks every POLL ms until sonorad answers, then starts (begin).
  var POLL = 150, START_AGAIN = 30000, SLOW = 40000;
  var startedAt = 0;
  function startSonorad() {
    startedAt = Date.now();
    var bridge = luna('luna://org.webosbrew.hbchannel.service/exec', { command: START }, function (reply, raw) {
      if (reply.returnValue === false) {
        splashSay('Homebrew Channel could not start sonorad: ' + (reply.errorText || raw) + '. Is the TV still rooted?');
        return;
      }
      secretFrom(reply);
      if (!execAt) execAt = Date.now();
    });
    if (!bridge && FROM_APP) splashSay('This TV gives the app no Luna bridge, so it cannot start sonorad.');
  }
  function untilAnswering(then, first) {
    var x = new XMLHttpRequest();
    // sonorad answers nobody without the secret, which comes with Homebrew Channel's reply
    if (FROM_APP && !execAt) { again(); return; }
    x.open('GET', endpoint('state'));
    x.timeout = 1500;
    x.onload = function () {
      if (x.status === 409) { upAt = Date.now(); signIn(); return; }
      if (x.status !== 200) { again(); return; }
      upAt = Date.now();
      ranAlready = !!first;
      then();
    };
    x.onerror = x.ontimeout = again;
    x.send();
    function again() {
      var now = Date.now();
      if (now - startedAt > START_AGAIN) startSonorad();
      if (now - launchedAt > SLOW) splashSay('sonorad has not answered for ' + Math.round((now - launchedAt) / 1000) + ' seconds. See /tmp/mareea.log on the TV.');
      setTimeout(function () { untilAnswering(then, false); }, POLL);
    }
  }
  // the icons index.html names, from sonorad instead of the app's folder (see ICONS)
  function iconsFromSonorad() {
    if (!FROM_APP) return;
    each(document.querySelectorAll('[style*="url(hi/"]'), function (el) {
      el.setAttribute('style', el.getAttribute('style').replace(/url\(hi\//g, 'url(' + ICONS));
    });
  }
  function begin() {
    iconsFromSonorad();
    api('state').then(render).catch(function () { /* the socket brings it */ });
    if (IN_APP) tellShown();
    connect();
    loadHome();
    if (IN_APP) greet();
    setTimeout(lookForUpdate, UPDATE_AFTER);
  }

  // ---------- start ----------
  // the page under the splash is laid out only now (body.booting in app.css): nothing of it was drawn
  // while the way in ran
  document.body.classList.remove('booting');
  splashBegin();
  if (/[?&]open=player\b/.test(params) || launchedForPlayer()) wantPlayer = Date.now();
  if (IN_APP) guardScreenSaver();
  setTv(/[?&]tv\b/.test(params) || (!/[?&]notv\b/.test(params) && (IN_APP || /Web0S|webOS/i.test(navigator.userAgent))));
  if (IN_APP) {
    startSonorad();
    untilAnswering(begin, true);
  } else {
    begin();
  }
})();
