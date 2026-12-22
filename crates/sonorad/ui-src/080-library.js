  // ---------- library: playlists, saved albums and followed artists, a shelf each ----------
  // They are read once in the background after Home (so the tab opens at once) and again when sonorad
  // says they changed; ghosts stand in while the first read is out.
  var LIKED = { kind: 'liked', id: '', name: 'Liked Songs', subtitle: 'Playlist', cover: null };
  var RECENT = { kind: 'recent', id: '', name: 'Recently played', subtitle: 'In Mareea', cover: null };
  var ownLists = {};      // the playlists of the listener's that take songs, by id -> name
  // What the library holds, by id -> what else is known of it: whether it is pinned, and of a playlist
  // whether the listener made it.
  var savedLists = {};
  var savedAlbums = {};
  var followed = {};
  var shelves = {
    'library-grid': {
      path: 'playlists', name: 'Playlists', loaded: false, ask: null, lead: [LIKED, RECENT],
      items: function (lists) {
        ownLists = {};
        savedLists = {};
        return lists.map(function (p) {
          savedLists[p.id] = { own: p.own, pinned: p.pinned };
          if (p.editable) ownLists[p.id] = p.name;
          var item = playlistItem(p);
          item.pinned = p.pinned;
          item.recent = p.recent;
          return item;
        });
      }
    },
    'albums-grid': {
      path: 'albums', name: 'Albums', loaded: false, ask: null, lead: [], none: 'No saved albums yet. Open an album and press Save.',
      items: function (albums) {
        savedAlbums = {};
        return albums.map(function (a) {
          savedAlbums[a.id] = { pinned: a.pinned };
          return { kind: 'album', id: a.id, name: a.name, by: a.artists, subtitle: a.artists, cover: a.cover, pinned: a.pinned, recent: a.recent };
        });
      }
    },
    'artists-grid': {
      path: 'artists', name: 'Artists', loaded: false, ask: null, lead: [], none: 'You follow no artists yet. Open one and press Follow.',
      items: function (artists) {
        followed = {};
        return artists.map(function (a) {
          followed[a.id] = { pinned: a.pinned };
          return { kind: 'artist', id: a.id, name: a.name, subtitle: 'Artist', cover: a.cover, pinned: a.pinned, recent: a.recent };
        });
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
      shelf.list = shelf.items(list);
      drawShelf(grid, shelf);
      lastAmong(shelf.list);
      if (shelf.stale) { shelf.stale = false; loadShelf(id, true); }
      drawSave();
    }, function (e) {
      shelf.ask = null;
      if (shelf.loaded) return;   // what was read before still stands
      grid.innerHTML = '';
      shelf.lead.forEach(function (item) { grid.appendChild(card(item)); });
      var box = h('div', { class: 'failed' });
      var button = failed(box, shelf.name, e, function () { loadShelf(id); focus(document.querySelector('.chip.on')); });
      grid.appendChild(box);
      if (view === 'library' && shelfOn === id && focusLost()) focus(button);
    });
  }

  function loadLibrary() { Object.keys(shelves).forEach(function (id) { loadShelf(id); }); }

  var SORTS = { recent: 'Recent', name: 'A\u2013Z', creator: 'Creator' };
  var alphabet = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true });

  // An artist has no creator: by name then.
  function sortOn() { return set.library_sort === 'creator' && shelfOn === 'artists-grid' ? 'name' : set.library_sort; }

  // What is pinned stands first, in Spotify's order of the pins, and the rest in the order asked for.
  function inOrder(items) {
    var far = items.length + 1e6, order = {
      recent: function (x, y) { return (x.recent === undefined ? far : x.recent) - (y.recent === undefined ? far : y.recent); },
      name: function (x, y) { return alphabet.compare(x.name, y.name); },
      creator: function (x, y) { return alphabet.compare(x.by || '', y.by || '') || alphabet.compare(x.name, y.name); }
    };
    return items.map(function (item, i) { return { item: item, i: i }; }).sort(function (a, b) {
      var x = a.item, y = b.item;
      if (!x.pinned !== !y.pinned) return x.pinned ? -1 : 1;
      return order[x.pinned ? 'recent' : set.library_sort](x, y) || a.i - b.i;
    }).map(function (one) { return one.item; });
  }

  function drawSort() {
    setText($('lib-sort'), 'Sort: ' + SORTS[sortOn()]);
    Object.keys(shelves).forEach(function (id) { if (shelves[id].loaded) drawShelf($(id), shelves[id]); });
  }

  $('lib-sort').addEventListener('click', function () {
    var kinds = Object.keys(SORTS).filter(function (by) { return by !== 'creator' || shelfOn !== 'artists-grid'; });
    change('library_sort', kinds[(kinds.indexOf(sortOn()) + 1) % kinds.length]);
  });

  function drawShelf(grid, shelf) {
    var items = inOrder(shelf.list), drawn = JSON.stringify(items);
    if (shelf.drawn === drawn && !grid.querySelector('.skeleton')) return;
    shelf.drawn = drawn;
    var had = document.activeElement;
    // the card that has the focus, or gets it back once the menu or the player over the page closes
    var held = [had, menu.open && menu.from, undo.on && undo.from, player.open && player.returnFocus].filter(function (el) { return el && grid.contains(el); })[0];
    var key = focusKey(held), place = held ? [].indexOf.call(grid.children, held) : 0;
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
    if (!found && grid.querySelector('.card')) found = grid.children[Math.min(place, grid.children.length - 1)];   // it is gone: the one in its place
    if (held !== had) {
      if (menu.open && menu.from === held) menu.from = found;
      if (undo.on && undo.from === held) undo.from = found;
      if (player.open && player.returnFocus === held) player.returnFocus = found;
      return;
    }
    if (found || view === 'library') focus(found || document.querySelector('.chip.on'), true);
  }

  each(document.querySelectorAll('.chip[data-shelf]'), function (chip) {
    chip.addEventListener('click', function () {
      shelfOn = chip.getAttribute('data-shelf');
      each(document.querySelectorAll('.chip[data-shelf]'), function (c) { c.classList.toggle('on', c === chip); });
      Object.keys(shelves).forEach(function (id) { $(id).classList.toggle('hidden', id !== shelfOn); });
      loadShelf(shelfOn);
      drawSort();
    });
  });

  // An album's page: into the Library's albums or out of them. An artist's: followed or not. Both, and a
  // playlist's, have a radio.
  function drawSave() {
    var kind = detail.item ? detail.item.kind : '';
    var saved = !!detail.item && isSaved(detail.item);
    $('d-save').classList.toggle('hidden', !canSave(detail.item));
    setText($('d-save-label'), kind === 'artist' ? (saved ? 'Following' : 'Follow') : saved ? 'Saved' : 'Save');
    setIcon($('d-save-icon'), kind === 'artist' ? (saved ? 'following' : 'follow') : saved ? 'heart-solid' : 'heart');
    $('d-radio').classList.toggle('hidden', !RADIO_OF[kind]);
    $('d-more').classList.toggle('hidden', !HAS_MENU[kind]);
  }

  var RADIO_OF = { album: 'Songs like this album', playlist: 'Songs like this playlist', artist: 'With similar artists' };
  $('d-radio').addEventListener('click', function () { openItem(radioOf(detail.item)); });

  function radioOf(item) {
    return { kind: 'radio', id: item.kind + ':' + item.id, name: item.name + ' Radio', by: RADIO_OF[item.kind], cover: item.cover };
  }

  $('d-save').addEventListener('click', function () { saveItem(detail.item, !isSaved(detail.item)); });

  function keptOf(item) { return item.kind === 'artist' ? followed : item.kind === 'playlist' ? savedLists : savedAlbums; }
  function isSaved(item) { return !!keptOf(item)[item.id]; }
  function isPinned(item) { return isSaved(item) && !!keptOf(item)[item.id].pinned; }
  function isOwn(item) { return item.kind === 'playlist' && !!savedLists[item.id] && savedLists[item.id].own; }
  // The listener's own playlists are in the Library to stay; whose one is, only the Library knows.
  function canSave(item) {
    return !!item && (item.kind === 'album' || item.kind === 'artist' || (item.kind === 'playlist' && shelves['library-grid'].loaded && !isOwn(item)));
  }

  // To the top of the Library, or back among the others: sonorad has the shelf drawn again.
  function pinItem(item, pin) {
    post('pin?kind=' + item.kind + '&id=' + encodeURIComponent(item.id) + '&pinned=' + pin).then(function (s) {
      if (s) toast(pin ? 'Pinned to the top of your Library' : 'Unpinned');
    });
  }

  // An album or a playlist into the Library or out of it, an artist followed or not.
  function saveItem(item, save) {
    post((item.kind === 'artist' ? 'artist/follow' : item.kind + '/save') + '?id=' + encodeURIComponent(item.id) + '&saved=' + save).then(function (s) {
      if (!s) return;
      var kept = keptOf(item);   // the shelf may have been read again meanwhile
      if (save) kept[item.id] = kept[item.id] || {}; else delete kept[item.id];
      drawSave();
      if (save) toast(item.kind === 'artist' ? 'Following ' + item.name : 'Saved to your ' + item.kind + 's');
      else toastUndo(item.kind === 'artist' ? 'No longer following ' + item.name : 'Removed from your ' + item.kind + 's', function () { saveItem(item, true); });
    });
  }
