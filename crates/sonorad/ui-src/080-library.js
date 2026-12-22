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
    // the card that has the focus, or gets it back once the menu or the player over the page closes
    var held = [had, menu.open && menu.from, player.open && player.returnFocus].filter(function (el) { return el && grid.contains(el); })[0];
    var key = focusKey(held);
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
    if (held !== had) {
      found = found || grid.querySelector('.card');
      if (menu.open && menu.from === held) menu.from = found;
      if (player.open && player.returnFocus === held) player.returnFocus = found;
      return;
    }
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
    var kind = detail.item ? detail.item.kind : '';
    var saved = !!detail.item && isSaved(detail.item);
    $('d-save').classList.toggle('hidden', kind !== 'album' && kind !== 'artist');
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

  function isSaved(item) { return !!(item.kind === 'artist' ? followed : savedAlbums)[item.id]; }

  // An album into the Library or out of it, an artist followed or not.
  function saveItem(item, save) {
    var artist = item.kind === 'artist', kept;
    post((artist ? 'artist/follow' : 'album/save') + '?id=' + encodeURIComponent(item.id) + '&saved=' + save).then(function (s) {
      if (!s) return;
      kept = artist ? followed : savedAlbums;   // the shelf may have been read again meanwhile
      if (save) kept[item.id] = true; else delete kept[item.id];
      drawSave();
      if (artist) toast(save ? 'Following ' + item.name : 'No longer following ' + item.name);
      else toast(save ? 'Saved to your albums' : 'Removed from your albums');
    });
  }
