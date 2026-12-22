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
      if (found.playlists.length) { any = true; box.appendChild(row('Playlists', found.playlists.map(function (p) { return { kind: 'playlist', id: p.id, name: p.name, by: p.owner, owner_id: p.owner_id, subtitle: p.owner, cover: p.cover }; }))); }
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
