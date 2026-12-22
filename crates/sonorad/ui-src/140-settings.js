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
      { key: 'night', label: 'Open in night mode', note: 'The dark player: a small cover, the title and no lyrics', options: [['last', 'As I left it'], ['hours', 'Between set hours'], ['always', 'Always'], ['never', 'Never']] },
      set.night === 'hours' ? { key: 'night_from', label: 'Night begins', note: 'The player goes into night mode then, or opens in it', step: 30, min: 0, max: 1410, round: true, text: timeOf } : null,
      set.night === 'hours' ? { key: 'night_until', label: 'Night ends', note: 'The player leaves night mode then', step: 30, min: 0, max: 1410, round: true, text: timeOf } : null,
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
      a.address ? { label: 'Mareea on your phone', qr: 'about/qr', note: 'Scan the code with a phone on the same Wi-Fi as the TV' } : null,
      { label: 'Build', fact: a.commit ? a.commit + ', ' + a.date : 'Unknown' },
      { label: 'Built on', fact: 'Sonora ' + a.sonora },
      a.soloist ? { label: 'Spotify Soloist', fact: a.soloist } : null,
      a.loader ? { label: 'TV app', fact: a.loader } : null,
      a.tv ? { label: 'TV', fact: a.tv.model + ', webOS ' + a.tv.webos + ', firmware ' + a.tv.firmware } : null,
      { label: 'Running for', fact: span(a.uptime_s) },
      { label: 'Memory', fact: a.memory_mb + ' MB' + (a.soloist ? ' and Soloist ' + a.soloist_mb + ' MB' : '') + (a.memory_free_mb ? ', ' + gigabytes(a.memory_free_mb) + ' free on the TV' : '') },
      a.disk_free_mb ? { label: 'Storage', fact: gigabytes(a.disk_free_mb) + ' free' } : null,
      a.address ? { label: 'On a laptop', fact: a.address.replace('http://', '') } : null,
      a.address && a.token ? { label: 'The first time there, add', fact: '/?token=' + a.token } : null,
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
    }).catch(function (e) { toast('This did not load. ' + said(e)); });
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
    if (row.qr) {
      return h('button', { class: 'set-row fact code focusable' }, [
        h('span', { class: 'set-text' }, [h('b', { text: row.label }), h('i', { text: row.note })]),
        h('span', { class: 'set-qr', style: 'background-image:' + cssUrl(endpoint(row.qr)) })]);
    }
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
    if (row.round) return true;
    if (row.step) return dir < 0 ? set[row.key] > row.min : set[row.key] < row.max;
    return !!row.options[place(row) + dir];
  }

  // Left and Right move a choice or a step and stop at its ends; OK (`around`) goes round a choice.
  function nudgeSetting(row, dir, around) {
    if (row.round) { var all = row.max + row.step; change(row.key, (set[row.key] + dir * row.step + all) % all); return; }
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
        toast('That was not saved. ' + said(e));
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
    drawSort();
    if (set.night !== was.night || set.night_from !== was.night_from || set.night_until !== was.night_until) { nightChoice = null; nightWas = null; minuteOfNight(); }
    // the hours have rows of their own only while they count
    if (view === 'settings' && category && category.name === 'Display' && (set.night === 'hours') !== (was.night === 'hours')) drawCategory();
    each($('set-rows').children, function (el) { if (el.__row && el.__row.key) drawValue(el); });
  }

  function clearCache() {
    toast('Clearing\u2026');
    fetch(endpoint('cache/clear'), { method: 'POST' }).then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); }).then(function (c) {
      toast(c.freed_mb ? 'Cleared ' + gigabytes(c.freed_mb) : 'Nothing to clear');
      loadAbout();
    }).catch(function (e) { toast('They were not cleared. ' + said(e)); });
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
