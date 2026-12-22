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
