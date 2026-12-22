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
  // What the words in the box find: the best match and the first few of every kind, or, with a chip
  // picked, one kind, which goes on as the listener nears its end.
  var searchTimer = null;
  var lastQuery = '';
  var SEARCH_FIRST = 4;     // the songs beside the best match
  var SEARCH_PAGES = 10;    // how far one kind goes on
  var KINDS = { all: 'All', tracks: 'Songs', artists: 'Artists', albums: 'Albums', playlists: 'Playlists' };
  var found = null;         // { q, tracks, artists, albums, playlists, page: by kind, done: by kind }
  var foundKind = 'all';
  var foundFocus = false;   // the first result gets the focus when it is there: the words are complete
  $('search-input').addEventListener('input', function () {
    clearTimeout(searchTimer);
    foundFocus = false;
    var q = this.value.trim();
    searchTimer = setTimeout(function () { runSearch(q); }, 450);
  });

  function runSearch(q) {
    if (q === lastQuery) return;
    lastQuery = q;
    found = null;
    var box = clearFound();
    $('search-genres').classList.toggle('hidden', !!q);
    drawRecent();
    drawKinds();
    if (!q) { foundKind = 'all'; loadGenres(); return; }
    box.appendChild(h('div', { class: 'ghosts' }, [ghostTitle(), ghostRows(6, { cls: 'tracklist' })]));
    box.appendChild(ghostCards(6, true));
    box.appendChild(ghostCards(6));
    api('search?q=' + encodeURIComponent(q)).then(function (all) {
      if (q !== lastQuery) return;
      found = all;
      found.q = q;
      found.page = {};
      found.done = {};
      drawFound();
      if (foundFocus) focusFound();
    }).catch(function (e) {
      if (q !== lastQuery) return;
      lastQuery = null;   // the same words can be asked again
      box.innerHTML = '';
      box.appendChild(h('div', { class: 'empty', text: 'Search failed: ' + e.message }));
      var again = h('button', { class: 'pill ghost focusable', text: 'Try again' });
      again.addEventListener('click', function () { runSearch(q); focus($('search-input')); });
      box.appendChild(again);
      if (foundFocus) focusFound();
    });
  }

  // The words are complete: to the first result, at once or when it is there.
  function searchNow(q) {
    clearTimeout(searchTimer);
    foundFocus = true;
    if (found && found.q === q) focusFound(); else runSearch(q);
  }

  function clearFound() {
    var box = $('search-results');
    forgetRows(box);
    forgetCards(box);
    box.innerHTML = '';
    return box;
  }

  function focusFound() {
    foundFocus = false;
    var first = $('search-results').querySelector('.focusable');
    focus(first || activeTab());
  }

  var AS_ITEM = {
    tracks: function (t) { return { kind: 'track', id: t.id, name: t.name, subtitle: t.artists, cover: t.cover }; },
    artists: artistItem,
    albums: function (a) { return { kind: 'album', id: a.id, name: a.name, subtitle: a.artists, cover: a.cover }; },
    playlists: playlistItem
  };

  // The kind picked, or all of them when these words find none of it.
  function kindShown() { return found && foundKind !== 'all' && !found[foundKind].length ? 'all' : foundKind; }

  function drawKinds() {
    var box = $('search-kinds'), kinds = Object.keys(KINDS).filter(function (kind) { return kind === 'all' || (found && found[kind].length); });
    var had = box.contains(document.activeElement);
    box.classList.toggle('hidden', kinds.length < 3);
    box.innerHTML = '';
    kinds.forEach(function (kind) {
      var chip = h('button', { class: 'chip focusable' + (kind === kindShown() ? ' on' : ''), text: KINDS[kind] });
      chip.addEventListener('click', function () { pickKind(kind); });
      box.appendChild(chip);
    });
    if (had) focus(box.querySelector('.on'));
  }

  function pickKind(kind) {
    foundKind = kind;
    drawFound();
  }

  function drawFound() {
    var box = clearFound(), kind = kindShown();
    drawKinds();
    if (kind !== 'all') { drawKindFound(box, kind); return; }
    var best = bestOf(found);
    if (!best) { box.appendChild(h('div', { class: 'empty', text: 'Nothing found for \u201c' + found.q + '\u201d.' })); return; }
    var top = h('div', { class: 'best-row' }, [h('div', { class: 'best-side' }, [h('div', { class: 'results-title', text: 'Best match' }), bestCard(best)])]);
    if (found.tracks.length) {
      var list = h('div'), songs = h('div', { class: 'best-songs' }, [h('div', { class: 'results-title', text: 'Songs' }), list]);
      trackList(list, found.tracks.slice(0, SEARCH_FIRST), pickFound, { album: false });
      top.appendChild(songs);
      if (found.tracks.length > SEARCH_FIRST) {
        var more = h('button', { class: 'pill ghost show-more focusable', text: 'Show more' });
        more.addEventListener('click', function () {
          pickKind('tracks');
          focus($('search-results').querySelectorAll('.trk')[SEARCH_FIRST]);
        });
        songs.appendChild(more);
      }
    }
    box.appendChild(top);
    ['artists', 'albums', 'playlists'].forEach(function (kind) {
      if (found[kind].length) box.appendChild(row(KINDS[kind], found[kind].map(AS_ITEM[kind])));
    });
  }

  // A song of the search plays on into the songs after it.
  function pickFound(i, t, el) {
    post('play?kind=search&q=' + encodeURIComponent(found.q) + '&index=' + i + '&track=' + encodeURIComponent(t.id))
      .then(function (s) { if (s) openPlayer(el.querySelector('.thumb') || el.querySelector('.art')); });
  }

  // What the words mean most likely: something called just that, Spotify's first of a kind before the
  // rest; else the first artist whose name begins so, or the first song that has every word.
  function bestOf(found) {
    var q = plain(found.q), words = q.split(/\s+/);
    var called = function (x) { return plain(x.name) === q; };
    var has = function (t) { var all = plain(t.name + ' ' + t.artists); return words.every(function (w) { return all.indexOf(w) >= 0; }); };
    var first = function (kind, fits, from) {
      var some = found[kind].slice(0, from).filter(fits)[0];
      return some && { kind: kind, it: some, i: found[kind].indexOf(some) };
    };
    var any = function () { return true; };
    return first('artists', called, 1) || first('tracks', called, 5) || first('albums', called, 5) || first('playlists', called, 3) ||
      first('artists', function (a) { return plain(a.name).indexOf(q) === 0; }, 1) || first('tracks', has, 10) ||
      first('tracks', any) || first('artists', any) || first('albums', any) || first('playlists', any);
  }

  function bestCard(best) {
    var item = AS_ITEM[best.kind](best.it), kind = { tracks: 'Song', artists: 'Artist', albums: 'Album', playlists: 'Playlist' }[best.kind];
    if (best.kind === 'tracks') item.pick = function (el) { pickFound(best.i, best.it, el); };
    var el = card(item);
    el.classList.add('best');
    var by = best.kind === 'artists' ? '' : item.by !== undefined ? item.by : item.subtitle;
    el.querySelector('.sub').textContent = kind + (by ? ' \u00b7 ' + by : '');
    return el;
  }

  // All of one kind. The line under it, once it comes near the screen, has the next page read.
  function drawKindFound(box, kind) {
    var list = h('div', { class: 'grid' }), add;
    if (kind === 'tracks') {
      trackList(list, found.tracks, pickFound, { album: true });
      add = function () { list.__grew(); };
    } else {
      add = function (some) { some.forEach(function (x) { list.appendChild(card(AS_ITEM[kind](x), true)); }); };
      add(found[kind]);
    }
    var end = h('div', { class: 'list-more' });
    box.appendChild(list);
    box.appendChild(end);
    if (!('IntersectionObserver' in window)) return;
    var of = found, asking = false;
    var watch = new IntersectionObserver(function (seen) {
      if (!end.isConnected) { watch.disconnect(); return; }
      if (!seen[seen.length - 1].isIntersecting || asking) return;
      if (of.done[kind]) { watch.disconnect(); return; }
      asking = true;
      moreFound(of, kind).then(function (fresh) {
        asking = false;
        if (!end.isConnected) return;
        add(fresh);
        // looked at anew: it can still be near the screen
        watch.unobserve(end);
        watch.observe(end);
      }, function (e) { end.textContent = 'No more for now: ' + e.message; });
    }, { root: $('main'), rootMargin: '900px 0px' });
    watch.observe(end);
  }

  // The next page of `kind` into `of`; answers what it added. A page with nothing new is the last.
  function moreFound(of, kind) {
    var page = (of.page[kind] || 0) + 1;
    return api('search?q=' + encodeURIComponent(of.q) + '&kind=' + kind + '&page=' + page).then(function (more) {
      var have = {};
      of[kind].forEach(function (x) { have[x.id] = true; });
      var fresh = more[kind].filter(function (x) { var is = !have[x.id]; have[x.id] = true; return is; });
      Array.prototype.push.apply(of[kind], fresh);
      of.page[kind] = page;
      of.done[kind] = !fresh.length || page >= SEARCH_PAGES;
      return fresh;
    });
  }

  // ---------- the searches that led somewhere, offered again while the box is empty ----------
  var RECENT_KEPT = 8;
  var recent = (function () { try { return JSON.parse(localStorage.getItem('mareea.searches') || '[]') || []; } catch (e) { return []; } })();

  function keepRecent(list) {
    recent = list;
    try { localStorage.setItem('mareea.searches', JSON.stringify(list)); } catch (e) { /* not kept */ }
  }

  $('search-results').addEventListener('click', function (e) {
    if (!found || !e.target.closest('.card, .trk')) return;
    var q = found.q;
    keepRecent([q].concat(recent.filter(function (r) { return plain(r) !== plain(q); })).slice(0, RECENT_KEPT));
  }, true);

  function drawRecent() {
    var box = $('search-recent');
    box.classList.toggle('hidden', !!lastQuery || !recent.length);
    var chips = box.querySelector('.chips');
    chips.innerHTML = '';
    recent.forEach(function (q) {
      var chip = h('button', { class: 'chip focusable', text: q });
      chip.addEventListener('click', function () {
        $('search-input').value = q;
        searchNow(q);
      });
      chips.appendChild(chip);
    });
    var clear = h('button', { class: 'chip clear focusable', text: 'Clear' });
    clear.addEventListener('click', function () {
      keepRecent([]);
      drawRecent();
      focus($('genre-grid').querySelector('.card') || activeTab());
    });
    chips.appendChild(clear);
  }
