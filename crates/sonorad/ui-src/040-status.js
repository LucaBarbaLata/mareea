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
    // what sonorad said before the socket was open is not said again
    ws.onopen = function () { online(true); if (homeLoaded) homeChanged(); };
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
