  // ---------- detail pages ----------
  var detail = { item: null, tracks: [], count: 0, find: null };
  var KIND = { playlist: 'Playlist', album: 'Album', artist: 'Artist', liked: 'Playlist', radio: 'Song radio', user: 'Profile', recent: 'History' };

  // `opts.back` is the Back stack entry a page is drawn again for: its scroll and focus come back.
  function openItem(item, opts) {
    opts = opts || {};
    if (item.kind === 'track') { playItem(item); return; }
    if (item.kind === 'genre') { openGenre(item); return; }
    carryStop();
    // from one page to another (an artist's album): Back draws the first one again
    if (view === 'detail' && detail.item && !opts.back) {
      stack.push({ view: 'detail', item: detail.item, find: detail.find, scroll: $('main').scrollTop, focusKey: focusKey(document.activeElement) });
    }
    detail = { item: item, tracks: [], count: 0, find: opts.back && opts.back.find !== undefined ? opts.back.find : null };
    var art = $('d-art');
    art.className = 'd-art' + (item.kind === 'artist' || item.kind === 'user' ? ' round-art' : '') + drawnArt(item);
    art.innerHTML = '';
    if (DRAWN[item.kind]) { art.style.backgroundImage = ''; art.appendChild(icon(DRAWN[item.kind].icon)); }
    else if (item.kind === 'user' && !item.cover) { art.style.backgroundImage = ''; art.appendChild(icon('user')); }
    else art.style.backgroundImage = cssUrl(sized(item.cover, 'large'));
    $('d-kind').textContent = item.kind === 'radio' && item.id.indexOf(':') > 0 ? 'Radio' : KIND[item.kind] || '';
    $('d-title').textContent = item.name;
    $('d-sub').textContent = item.kind === 'artist' || item.kind === 'user' ? '' : item.by !== undefined ? item.by : item.subtitle || '';
    var box = $('d-list');
    forgetCards(box);
    box.innerHTML = '';
    box.__list = null;
    forgetCards($('d-below'));
    $('d-below').innerHTML = '';
    if (item.kind === 'user') {
      box.className = 'artist-page';
      box.appendChild(ghostCards(6));
    } else if (item.kind === 'artist') {
      box.className = 'artist-page';
      box.appendChild(h('div', { class: 'ghosts' }, [ghostTitle(), ghostRows(ARTIST_TOP, { cls: 'tracklist' })]));
      box.appendChild(ghostCards(6));
    } else {
      box.className = 'tracklist';
      box.appendChild(ghostRows(8, { thumbs: item.kind !== 'album', album: item.kind !== 'album' }));
    }
    var t0 = Date.now(), ghosts = 0;
    drawSave();
    drawFind();
    if (opts.back) $('main').scrollTop = 0; else show('detail', true);
    focus($('d-play'), !!opts.back);
    ambient(item.cover);
    afterFrame(function () { ghosts = Date.now() - t0; });
    getList(listPath(item), opts.back ? Infinity : 0).then(function (data) {
      if (detail.item !== item) return;
      var t1 = Date.now();
      var n = item.kind === 'artist' ? renderArtist(item, data) : item.kind === 'user' ? renderUser(item, data) : renderTracks(item, data);
      var below = item.kind === 'album' ? moreBy(item, opts.back ? Infinity : 0) : null;
      if (item.kind === 'user') focus($('d-list').querySelector('.card') || activeTab(), true);
      if (opts.back) {
        // under an album the others come right after its songs, when they are kept
        if (below && (opts.back.focusKey || '').indexOf('card:') === 0) below.then(function () {
          var card = detail.item === item && !menu.open && byKey(opts.back.focusKey);
          if (card) { $('main').scrollTop = opts.back.scroll; focus(card, true); }
        });
        $('main').scrollTop = opts.back.scroll;
        drawPlace(placeIn(opts.back.focusKey));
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
      box.className = 'tracklist';
      var what = item.kind === 'radio' ? 'This radio' : DRAWN[item.kind] ? item.name : 'This ' + KIND[item.kind].toLowerCase();
      var button = failed(box, what, e, function () { openItem(item, { back: { scroll: 0 } }); });
      if (focusLost() || document.activeElement === $('d-play')) focus(button);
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
    drawFind();
    // `by` (who made a library playlist) stands in for a subtitle that counts songs already
    var by = item.kind === 'liked' ? '' : item.by !== undefined ? item.by : item.subtitle;
    $('d-sub').textContent = (by ? by + ', ' : '') + songs(tracks.length);
    if (!tracks.length) { noSongs(box, item.kind === 'recent' ? 'Nothing yet. A song is here once you have listened to half a minute of it.' : 'Nothing playable here.'); return 0; }
    var at = detail.find ? placesOf(tracks, detail.find) : null;
    if (at) {
      $('d-sub').textContent = at.length + ' of ' + songs(tracks.length);
      if (!at.length) { noSongs(box, 'No song here matches \u201c' + detail.find + '\u201d.'); return tracks.length; }
    }
    // picking a song plays it and opens the full-screen player, the cover flying from its row
    trackList(box, at ? at.map(function (i) { return tracks[i]; }) : tracks, function (i, t, el) {
      playFrom(item, i, false, el.querySelector('.thumb') || $('d-art'), t);
    }, { thumbs: item.kind !== 'album' && !tune.noThumbs, album: item.kind !== 'album', first: first, at: at });
    return tracks.length;
  }

  var RELEASE = { album: 'Album', ep: 'EP', single: 'Single' };
  function releaseItem(a, by) {
    return { kind: 'album', id: a.id, name: a.name, by: by, subtitle: (a.year ? a.year + ' \u00b7 ' : '') + RELEASE[a.kind], cover: a.cover };
  }

  // An artist: the most played songs, then their own albums, the most popular first, and the singles.
  // The songs are the first of what Play queues, so a row plays the artist from that song.
  function renderArtist(item, page) {
    var box = $('d-list');
    forgetCards(box);
    box.innerHTML = '';
    box.className = 'artist-page';
    detail.tracks = page.top;
    detail.count = page.count;
    $('d-sub').textContent = songs(page.count) + (page.listeners ? ', ' + people(page.listeners) + ' monthly listeners' : '');
    var singles = page.singles || [];
    if (!page.top.length && !page.albums.length && !singles.length) { box.appendChild(h('div', { class: 'empty', text: 'Nothing playable here.' })); return 0; }
    if (page.top.length) {
      box.appendChild(h('div', { class: 'results-title', text: 'Popular' }));
      var list = h('div');
      box.appendChild(list);
      trackList(list, page.top, function (i, t, el) {
        playFrom(item, i, false, el.querySelector('.thumb') || $('d-art'), t);
      }, { album: true, plays: true });
    }
    if (page.albums.length) {
      box.appendChild(h('div', { class: 'results-title', text: 'Albums' }));
      var grid = h('div', { class: 'grid' });
      page.albums.forEach(function (a) { grid.appendChild(card(releaseItem(a, item.name), true)); });
      box.appendChild(grid);
    }
    if (singles.length) box.appendChild(row('Singles', singles.map(function (a) { return releaseItem(a, item.name); })));
    if (page.appears_on.length) box.appendChild(row('Appears on', page.appears_on.map(function (a) { return { kind: 'album', id: a.id, name: a.name, by: a.artists, subtitle: a.artists, cover: a.cover }; })));
    if (page.similar.length) box.appendChild(row('Similar artists', page.similar.map(artistItem)));
    if (page.bio) {
      box.appendChild(h('div', { class: 'results-title', text: 'About' }));
      var bio = h('button', { class: 'bio focusable' }, [h('span', { text: page.bio })]);
      bio.addEventListener('click', function () { bio.classList.toggle('open'); focus(bio); });
      box.appendChild(bio);
    }
    return page.count;
  }

  // Under an album's songs: what else its artist made. Without it the page just ends there.
  function moreBy(item, maxAge) {
    return getList(listPath(item) + '/more', maxAge).then(function (more) {
      if (detail.item !== item || !more.albums.length) return;
      $('d-below').appendChild(row('More by ' + more.artist, more.albums.map(function (a) { return releaseItem(a, more.artist); })));
    }).catch(function (e) { report('ui: nothing more by the artist of ' + item.id + ': ' + e.message); });
  }

  // Whoever made a playlist: their public playlists.
  function makerOf(item) {
    return { kind: 'user', id: item.owner_id || 'playlist:' + item.id, name: (item.by !== undefined ? item.by : item.subtitle) || '' };
  }

  function renderUser(item, page) {
    var box = $('d-list');
    forgetCards(box);
    box.innerHTML = '';
    detail.count = page.playlists.length;
    $('d-title').textContent = item.name = page.name;
    if (page.cover) { item.cover = page.cover; $('d-art').innerHTML = ''; $('d-art').style.backgroundImage = cssUrl(sized(page.cover, 'large')); ambient(page.cover); }
    $('d-sub').textContent = [page.followers ? people(page.followers) + ' followers' : '', detail.count ? detail.count + (detail.count === 1 ? ' public playlist' : ' public playlists') : ''].filter(Boolean).join(', ');
    if (!detail.count) { box.appendChild(h('div', { class: 'empty', text: 'No public playlists.' })); return 0; }
    var grid = h('div', { class: 'grid' });
    page.playlists.forEach(function (p) { grid.appendChild(card(playlistItem(p), true)); });
    box.appendChild(grid);
    return detail.count;
  }

  function playlistItem(p) {
    return { kind: 'playlist', id: p.id, name: p.name, by: p.owner, owner_id: p.owner_id, subtitle: p.owner + (p.track_count ? ', ' + p.track_count + ' songs' : ''), cover: p.cover, covers: p.covers };
  }

  // 1234567 as "1.2 million", 45678 as "45,678".
  function people(n) {
    if (n >= 1e6) return (n / 1e6).toFixed(n < 1e7 ? 1 : 0).replace('.0', '') + ' million';
    return thousands(n);
  }

  function thousands(n) { return String(n).replace(/\B(?=(\d{3})+$)/g, ','); }

  // What names a focused element across a redraw of its page, for the Back stack.
  function focusKey(el) {
    if (!el) return null;
    if (el.__item) return 'card:' + el.__item.kind + ':' + el.__item.id;
    if (el.__track) return 'trk:' + el.__index;
    return el.id ? '#' + el.id : null;
  }

  // The place in the list such a key of a song's row says; -1 for anything else.
  function placeIn(key) { return key && key.indexOf('trk:') === 0 ? +key.slice(4) : -1; }

  // Has a long list draw the rows around the song at `place`, wherever a search in the list has put it.
  function drawPlace(place) {
    var box = $('d-list');
    if (box.__ensure && place >= 0) box.__ensure(box.__at ? box.__at.indexOf(place) : place);
  }

  function byKey(key) {
    if (!key) return null;
    if (key.charAt(0) === '#') return $(key.slice(1));
    var found = null;
    each(document.querySelectorAll('#d-list .focusable, #d-below .focusable'), function (el) { if (!found && focusKey(el) === key) found = el; });
    return found;
  }

  // `from`, when given, is where the cover flies from into the full-screen player once it plays.
  // `track` is the song shown at `index`: sonorad's list may have changed since this page was drawn.
  // Shuffle goes with the play; asked for on its own it went to the phone while that played.
  function playFrom(item, index, shuffle, from, track) {
    post('play?kind=' + encodeURIComponent(item.kind) + '&id=' + encodeURIComponent(item.id || '') + '&index=' + index +
      (track ? '&track=' + encodeURIComponent(track.id) : '') + '&shuffle=' + !!shuffle)
      .then(function (s) { if (s) playedLast(item); if (from && s) openPlayer(from); });
  }

  $('d-play').addEventListener('click', function () { if (detail.item) playFrom(detail.item, 0, false); });
  $('d-shuffle').addEventListener('click', function () { if (detail.item) shuffleItem(detail.item, detail.count || detail.tracks.length); });
  $('d-more').addEventListener('click', function () { if (detail.item) openItemMenu(detail.item, $('d-more'), true); });

  // Shuffled from a song of its own picking: `count` of them, asked for when it is not known.
  function shuffleItem(item, count) {
    var from = function (n) { playFrom(item, n ? Math.floor(Math.random() * n) : 0, true); };
    if (count) { from(count); return; }
    getList(listPath(item)).then(function (data) { from(item.kind === 'artist' ? data.count : data.length); }, function () { from(0); });
  }

  // ---------- cards ----------
  // `lazy`: the cover loads when the card nears the screen (a grid of a hundred cards); 'row': its
  // row paints it (see `row`). A playlist without a picture shows `item.covers` as a 2x2 mosaic.
  function card(item, lazy) {
    var mosaic = !item.cover && item.covers && item.covers.length >= MOSAIC;
    var cover = sized(item.cover || (item.covers && item.covers[0]), 'medium');
    var art = h('div', { class: 'art' + drawnArt(item) + (mosaic ? ' mosaic' : '') });
    if (DRAWN[item.kind]) art.appendChild(icon(DRAWN[item.kind].icon));
    if (mosaic) item.covers.slice(0, MOSAIC).forEach(function () { art.appendChild(h('i')); });
    var glow = DRAWN[item.kind] ? null : h('div', { class: 'glow' });
    var el = h('button', { class: 'card focusable' + (item.kind === 'artist' ? ' round-art' : '') }, [
      glow,
      art,
      h('div', { class: 'title', text: item.name }),
      h('div', { class: 'sub' }, [item.pinned && icon('pin'), document.createTextNode(item.subtitle || '')])
    ]);
    el.__item = item;
    el.__paint = function () {
      if (DRAWN[item.kind]) return;
      if (mosaic) each(art.children, function (tile, i) { tile.style.backgroundImage = cssUrl(sized(item.covers[i], 'medium')); });
      else art.style.backgroundImage = cssUrl(cover);
      glow.style.backgroundImage = cssUrl(cover);
    };
    // a 'row' card is painted by its row
    if (lazy !== 'row') { if (lazy && lazyCovers) lazyCovers.observe(el); else el.__paint(); }
    el.addEventListener('click', function () {
      replay(el, 'pressed');
      setTimeout(function () { el.classList.remove('pressed'); }, 160);
      if (item.pick) item.pick(el); else openItem(item);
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
    post('play?kind=' + encodeURIComponent(item.kind) + '&id=' + encodeURIComponent(item.id || '')).then(function (s) { if (s) playedLast(item); });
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
