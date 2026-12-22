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
    if (player.queueOn) drawLeft();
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

  // `.moving` while the player opens or closes: its frosted pills are plain meanwhile (app.css).
  var MOVING = 1300;
  function moving() {
    player.el.classList.add('moving');
    clearTimeout(player.movingTimer);
    player.movingTimer = setTimeout(function () { player.el.classList.remove('moving'); }, MOVING);
  }

  function openPlayer(fromEl) {
    if (!playing() || player.open) return;
    carryStop();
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
    moving();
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
    setText($('q-name'), r ? 'Up next on ' + r.device : 'Up next');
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
    moving();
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
    likeSong(id, add);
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
  // Whether it is between the hours night mode is set for, which may go over midnight.
  function nightHours() {
    var d = new Date(), now = d.getHours() * 60 + d.getMinutes(), from = set.night_from, until = set.night_until;
    return from <= until ? now >= from && now < until : now >= from || now < until;
  }
  // with set hours, what was chosen by hand stands until they begin or end
  var nightChoice = null, nightWas = null;   // { hours: whether it was between them, on }
  function storedNight() {
    if (set.night === 'hours') return nightChoice && nightChoice.hours === nightHours() ? nightChoice.on : nightHours();
    if (set.night !== 'last') return set.night === 'always';
    try { return localStorage.getItem(NIGHT_KEY) === '1'; } catch (e) { return false; }
  }

  // `remember` keeps the choice for the next time the player opens.
  function setNight(on, remember) {
    player.night = !!on;
    if (remember) nightChoice = { hours: nightHours(), on: player.night };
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

  // The player goes into night mode and out of it when the set hours begin and end.
  function minuteOfNight() {
    if (set.night !== 'hours') { nightWas = null; return; }
    var now = nightHours();
    if (nightWas !== null && now !== nightWas && player.open && now !== player.night) setNight(now, false);
    nightWas = now;
  }
  setInterval(minuteOfNight, 10000);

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
  // Over the queue: how long all of it still plays. Nothing when it goes round, or is not known.
  var queueCount = 0;     // how many songs it lists, with the one that plays
  var queueLeft = null;   // { id: the song that played, ms: from its start to the queue's end }
  function drawLeft() {
    var known = queueLeft && queueLeft.id === currentId() && !(status.repeat && status.repeat !== 'off');
    var min = known ? Math.round((queueLeft.ms - position()) / 60000) : 0;
    setText($('q-left'), min < 1 ? '' : min < 60 ? min + ' min left' : Math.floor(min / 60) + ' h ' + (min % 60 ? min % 60 + ' min ' : '') + 'left');
  }
  setInterval(function () { if (player.open && player.queueOn) drawLeft(); }, 10000);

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
      queueLeft = q.left_ms ? { id: id, ms: q.left_ms } : null;
      queueCount = q.total - q.offset;
      drawLeft();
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
  var SEEK_SETTLE = 450;
  // a held key moves further the longer it is held: [from this repeat on, by this much]
  var SEEK_STEPS = [[26, 60000], [14, 30000], [6, 15000], [0, 5000]];
  // but in a song of a few minutes never by more than this part of it, or its end comes at once
  var SEEK_PART = 1 / 12;
  function seekStep(held) {
    var by = SEEK_STEPS.filter(function (s) { return held >= s[0]; })[0][1];
    return Math.min(by, Math.max(SEEK_STEPS[2][1], status.duration_ms * SEEK_PART));
  }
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
      seekDrag.target = Math.max(0, Math.min(status.duration_ms - 1000, base + dir * seekStep(seekDrag.held)));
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
