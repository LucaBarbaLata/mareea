  // ---------- hero ----------
  // What was played last from here, a list and not a song: the top of Home offers it while nothing
  // plays, over the restarts too. Until there is one it is the first thing on Home (`featured`).
  var LAST_KEY = 'mareea.last';
  var lastPlayed = null;
  try { lastPlayed = JSON.parse(localStorage.getItem(LAST_KEY)); } catch (e) { /* none, or private mode */ }
  function playedLast(item) {
    if (!/^(playlist|album|artist|liked|radio)$/.test(item.kind)) return;
    lastPlayed = { kind: item.kind, id: item.id, name: item.name, subtitle: item.by !== undefined ? item.by : item.subtitle, cover: item.cover || (item.covers && item.covers[0]) || null };
    try { localStorage.setItem(LAST_KEY, JSON.stringify(lastPlayed)); } catch (e) { /* private mode */ }
  }
  // It may have a new name or cover since.
  function lastAmong(items) {
    if (!lastPlayed) return;
    items.forEach(function (item) { if (item.kind === lastPlayed.kind && item.id === lastPlayed.id) playedLast(item); });
    if (!playing()) renderHero();
  }
  function offered() { return lastPlayed ? { item: lastPlayed, section: 'Played last' } : featured; }
  function heroWords(item) {
    if (item.kind === 'playlist') return item.subtitle ? 'By ' + item.subtitle : '';
    return item.kind === 'album' || DRAWN[item.kind] ? '' : item.kind === 'artist' ? 'Artist' : item.subtitle || '';
  }

  function renderHero(changed) {
    var hero = $('hero');
    var art;
    var cls = 'hero', drawn = null;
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
    } else if (offered()) {
      var it = offered().item;
      cls += ' featured';
      setText($('hero-kicker'), offered().section);
      setText($('hero-title'), it.name);
      setText($('hero-artist'), it.kind === 'album' ? it.subtitle || '' : '');
      setText($('hero-album'), heroWords(it));
      setText($('hero-play-label'), 'Play');
      setIcon($('hero-play-icon'), 'play-solid');
      art = it.cover;
      drawn = DRAWN[it.kind] || null;
    } else {
      return;
    }
    hero.className = cls;
    if (changed) replay(hero, 'swap');
    if ($('hero-art').__drawn !== drawn) {
      $('hero-art').__drawn = drawn;
      $('hero-art').className = 'hero-art' + (drawn ? drawn.cls : '');
      $('hero-art').innerHTML = '';
      if (drawn) $('hero-art').appendChild(icon(drawn.icon));
    }
    if (hero.__art !== art) {
      hero.__art = art;
      $('hero-art').style.backgroundImage = art ? cssUrl(sized(art, 'large')) : '';   // a drawn one is in the styles
      $('hero-glow').style.backgroundImage = cssUrl(sized(art, 'medium'));
    }
    // the ambient follows the focus; here it only moves when what plays (or is featured) changed
    if (changed && !player.open) ambientFocus();
  }

  $('hero-play').addEventListener('click', function () {
    if (playing()) post('toggle');
    else if (offered()) playItem(offered().item);
  });
  $('hero-prev').addEventListener('click', function () { post('prev'); });
  $('hero-next').addEventListener('click', function () { post('next'); });
  $('hero-cover').addEventListener('click', function () {
    if (playing()) openPlayer($('hero-art'));
    else if (offered()) openItem(offered().item);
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
  function explicitMark() { return h('em', { class: 'explicit', text: 'E', 'aria-label': 'Explicit' }); }

  // Renders `tracks` into `box` a chunk at a time; reaching the end of a chunk draws the next.
  // The first FIRST_ROWS go in at once, the rest of the first chunk right after that frame.
  // `opts.at`: the places these songs have in the list they were found in.
  function trackList(box, tracks, onPick, opts) {
    opts = opts || {};
    box.innerHTML = '';
    // the queue's box keeps its own class: it scrolls in the player, the pages scroll as a whole
    box.className = box.id === 'q-list' ? 'q-list tracklist' : 'tracklist';
    box.style.height = '';
    box.__ensure = null;
    box.__at = opts.at || null;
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
      var place = opts.at ? opts.at[i] : i;
      var el = h('button', { class: 'trk focusable' }, [
        h('span', { class: 'n' }, [h('span', { class: 'num', text: String((opts.offset || 0) + place + 1) }), h('span', { class: 'eqs' }, [h('i'), h('i'), h('i')])]),
        thumb,
        h('span', { class: 'tt' }, [h('b', { text: t.name }), h('i', {}, [t.explicit && explicitMark(), document.createTextNode(t.artists)])]),
        opts.album === false ? null : h('span', { class: 'al', text: t.album }),
        opts.plays ? h('span', { class: 'pl', text: t.plays ? thousands(t.plays) : '' }) : null,
        h('span', { class: 'du', text: clock(t.duration_ms) })
      ]);
      el.__track = t;
      el.__thumb = thumb;
      el.__index = place;
      el.__more = function () { if (i >= drawn - 12 && drawn < tracks.length) more(); };
      el.addEventListener('click', function () { onPick(place, t, el); });
      if (playing() && t.id === currentId()) el.classList.add('now');
      return el;
    }
    // more songs were put after these in `tracks`
    box.__grew = function () { if (box.__list === token) more(); };
    if (tracks.length > WINDOW_MIN) { windowed(box, tracks, row, token); return; }
    more(Math.max(FIRST_ROWS, opts.first || 0));
    if (drawn < Math.min(tracks.length, CHUNK)) afterFrame(function () { if (box.__list === token) more(CHUNK); });
  }

  // A song list's box with only a line in it.
  function noSongs(box, text) {
    trackList(box, [], null);
    box.appendChild(h('div', { class: 'empty', text: text }));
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
      if (carry.on) makeRoom();   // rows drawn while a song is carried past them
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
    // unless the rows around a place further down were asked for by then
    afterFrame(function () { if (box.__list === token && to < WINDOW_AFTER) draw(0, Math.min(tracks.length, WINDOW_AFTER)); });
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
  function listPath(item) { return DRAWN[item.kind] ? item.kind : item.kind + '/' + encodeURIComponent(item.id); }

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
    if (path === 'home') { homeChanged(); return; }
    delete lists[path];
    if (path === 'liked') infos = {};
    if (view !== 'detail' || !detail.item || listPath(detail.item) !== path) return;
    var item = detail.item;
    getList(path).then(function (data) {
      if (detail.item !== item) return;
      carryStop();
      var box = $('d-list'), had = document.activeElement, scroll = $('main').scrollTop;
      // the row that has the focus, or gets it back once the menu or the player over the page closes
      var held = [had, menu.open && menu.from, undo.on && undo.from, player.open && player.returnFocus].filter(function (el) { return el && box.contains(el); })[0];
      var key = focusKey(held);
      if (held && held.__track && item.kind !== 'artist') {
        // its song may be further up or down now, and the scroll goes with it; gone, the next one has its place
        var at = placeOf(data, held.__index, held.__track.id);
        if (at < 0) at = Math.min(held.__index, data.length - 1);
        else if (!detail.find) scroll += (at - held.__index) * ROW_STRIDE;
        key = 'trk:' + at;
      }
      // as many rows as were drawn, at once, so the scroll and the focused row are there to go back to
      var drawn = box.querySelectorAll('.trk').length;
      if (item.kind === 'artist') renderArtist(item, data); else renderTracks(item, data, drawn);
      $('main').scrollTop = scroll;
      drawPlace(placeIn(key));
      var now = byKey(key) || $('d-play');
      if (menu.open && menu.from === held) menu.from = now;
      if (undo.on && undo.from === held) undo.from = now;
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
