  // ---------- the menus: hold OK (or the pointer's button) on a song or a card, or press "more" ----------
  // A song's:
  // Play next, add to queue, like, add to a playlist, the song's radio, its album and its artists. Asked
  // for the song's details (liked, artists with pictures) as the press starts, so they are in when it opens.
  var infos = {};   // song id -> promise of /api/track/{id}

  // The song an element stands for, when holding OK there opens its menu.
  function songOf(el) {
    if (!el || !el.classList) return null;
    if (el.classList.contains('trk') && el.__track) return el.__track;
    if (el.classList.contains('card') && el.__item && el.__item.kind === 'track') {
      var it = el.__item;
      return { id: it.id, name: it.name, artists: it.subtitle, cover: it.cover, album: '', album_id: null };
    }
    return null;
  }

  // The album, playlist or artist a card stands for, when holding OK there opens its menu.
  var HAS_MENU = { playlist: true, album: true, artist: true, liked: true, recent: true };
  function itemOf(el) {
    return el && el.classList && el.classList.contains('card') && el.__item && HAS_MENU[el.__item.kind] ? el.__item : null;
  }

  function trackInfo(id) {
    if (!infos[id]) infos[id] = api('track/' + encodeURIComponent(id)).catch(function (e) { delete infos[id]; throw e; });
    return infos[id];
  }

  // A like made here goes into what the menu was told of the song; one made in another app has the
  // songs asked about again (listChanged).
  function likedNow(id, saved) {
    if (infos[id]) infos[id].then(function (info) { info.liked = saved; }).catch(function () {});
  }

  function holdStart(el, mouse) {
    holdCancel();
    var t = songOf(el), item = itemOf(el);
    hold.el = el;
    hold.mouse = mouse;
    if (t) trackInfo(t.id).catch(function () {});
    hold.timer = setTimeout(function () {
      hold.timer = null;
      hold.el = null;
      hold.swallow = mouse;
      if (t) openMenu(t, el, mouse); else openItemMenu(item, el, mouse);
    }, HOLD);
  }

  function holdCancel() { clearTimeout(hold.timer); hold.timer = null; hold.el = null; }

  // `fromPointer`: opened with the pointer, so OK can pick at once; held OK must be let go first
  function openMenu(t, from, fromPointer) {
    if (!t || !t.id) return;
    menu.track = t;
    menu.item = null;
    menu.from = from;
    // a song of a playlist of the listener's, on its page, can leave it
    var page = detail.item;
    menu.list = $('d-list').contains(from) && page.kind === 'playlist' && ownLists[page.id] !== undefined ? page : null;
    menu.info = null;
    menu.armed = !!fromPointer;
    $('m-art').className = 'm-art';
    $('m-art').style.backgroundImage = cssUrl(sized(t.cover, 'medium'));
    $('m-title').textContent = t.name;
    $('m-sub').textContent = t.artists || '';
    showMenu();
    menuMain();
    trackInfo(t.id).then(function (info) {
      if (menu.track !== t) return;
      menu.info = info;
      if (menu.level === 'main') menuMain(true);
    }).catch(function () { /* the menu works without: no artist to go to, like as the player knows it */ });
  }

  // An album's, a playlist's or an artist's: play it, keep it, or go on from it.
  function openItemMenu(item, from, fromPointer) {
    menu.track = null;
    menu.item = item;
    menu.list = null;
    menu.info = null;
    menu.from = from;
    menu.armed = !!fromPointer;
    var art = $('m-art'), cover = item.cover || (item.covers && item.covers[0]);
    art.className = 'm-art' + (item.kind === 'artist' ? ' round-art' : '') + drawnArt(item);
    art.style.backgroundImage = DRAWN[item.kind] ? '' : cssUrl(sized(cover, 'medium'));
    if (DRAWN[item.kind]) setIcon($('m-icon'), DRAWN[item.kind].icon);
    $('m-title').textContent = item.name;
    $('m-sub').textContent = item.kind === 'artist' ? 'Artist' : item.subtitle || KIND[item.kind];
    showMenu();
    menuItem();
  }

  function menuItem(keepFocus) {
    var item = menu.item, open = detail.item && view === 'detail' && detail.item.kind === item.kind && detail.item.id === item.id;
    var rows = [
      { icon: 'play', label: 'Play', run: function () { closeMenu(); playItem(item); } },
      { icon: 'shuffle', label: 'Shuffle', run: function () { closeMenu(); shuffleItem(item); } }
    ];
    if (canSave(item)) {
      var saved = isSaved(item);
      rows.push(item.kind === 'artist'
        ? { key: 'save', icon: saved ? 'following' : 'follow', label: saved ? 'Unfollow' : 'Follow', run: function () { closeMenu(); saveItem(item, !saved); } }
        : { key: 'save', icon: saved ? 'heart-solid' : 'heart', label: (saved ? 'Remove from your ' : 'Save to your ') + item.kind + 's', run: function () { closeMenu(); saveItem(item, !saved); } });
    }
    if (isSaved(item)) {
      var pinned = isPinned(item);
      rows.push({ key: 'pin', icon: 'pin', label: pinned ? 'Unpin' : 'Pin to the top', run: function () { closeMenu(); pinItem(item, !pinned); } });
    }
    if (isOwn(item)) rows.push({ icon: 'pencil', label: 'Rename', more: true, run: function () { menuName(item.name, 'Rename', menuItem, function (name) { renameList(item, name); }); } });
    if (RADIO_OF[item.kind]) rows.push({ icon: 'radio', label: 'Go to ' + KIND[item.kind].toLowerCase() + ' radio', run: function () { goTo(radioOf(item)); } });
    if (item.kind === 'playlist' && !isOwn(item)) rows.push({ icon: 'user', label: 'Go to ' + (makerOf(item).name || 'who made it'), run: function () { goTo(makerOf(item)); } });
    if (!open) rows.push({ icon: item.kind === 'artist' ? 'artist' : item.kind === 'album' ? 'album' : 'queue', label: 'Open', run: function () { goTo(item); } });
    menuRows(rows, 'item', keepFocus);
  }

  function showMenu() {
    menu.open = true;
    $('menu').classList.add('open');
    if (player.open) { wake(); clearTimeout(player.idleTimer); }
  }

  // The sleep timer's sheet: after so many minutes the song that plays is the last one, and at its
  // end the music stops and the TV turns off, unless Settings say it is to stay on.
  var SLEEP_MINUTES = [15, 30, 45, 60, 90];
  function SLEEPS() { return set.sleep_off ? 'the TV turns off' : 'the music stops'; }
  function openSleep(from) {
    menu.track = null;
    menu.item = null;
    menu.list = null;
    menu.info = null;
    menu.from = from;
    menu.armed = true;
    $('m-art').className = 'm-art drawn-art';
    $('m-art').style.backgroundImage = '';
    setIcon($('m-icon'), 'timer');
    $('m-title').textContent = 'Sleep timer';
    $('m-sub').textContent = sleepAt ? (sleepAt > Date.now() ? 'In ' + sleepText() : sleepText()) : set.sleep_off ? 'The music stops and the TV turns off' : 'The music stops, the TV stays on';
    showMenu();
    var rows = SLEEP_MINUTES.map(function (min) {
      return { icon: 'timer', label: min + ' minutes', run: function () { setSleep('min=' + min, 'After ' + min + ' minutes, once the song ends, ' + SLEEPS()); } };
    });
    if (!remote() && running()) rows.push({ icon: 'music', label: 'End of this song', run: function () { setSleep('song=true', 'Once this song ends, ' + SLEEPS()); } });
    if (sleepAt) rows.unshift({ icon: 'check', label: 'Turn the timer off', run: function () { setSleep('min=0', 'Sleep timer off'); } });
    menuRows(rows, 'sleep');
  }
  function setSleep(query, text) {
    closeMenu();
    post('sleep?' + query).then(function (s) { if (s) toast(text); });
  }
  $('p-sleep').addEventListener('click', function () { openSleep($('p-sleep')); });

  // The Jam's sheet: starting one, the code that invites to it with who is in it, and ending it.
  var jamAsk = null;       // runs while a Jam asked for has not come
  function openJam(from) {
    menu.track = null;
    menu.item = null;
    menu.list = null;
    menu.info = null;
    menu.from = from;
    menu.armed = true;
    $('m-art').className = 'm-art drawn-art';
    $('m-art').style.backgroundImage = '';
    setIcon($('m-icon'), 'jam');
    $('m-title').textContent = 'Jam';
    showMenu();
    drawJam();
  }

  var jamDrawn = null;
  function jamState() {
    var s = status || {}, others = (s.jam || []).filter(function (m) { return !m.you; });
    return { link: s.jam_link || null, people: s.jam || [], others: others, inside: !!s.jam_link || others.length > 0 };
  }
  function drawJam(changed) {
    var jam = jamState(), rows = [], key = JSON.stringify([jam.link, jam.people, !!jamAsk]);
    if (changed && key === jamDrawn) return;
    jamDrawn = key;
    if (jam.link) { clearTimeout(jamAsk); jamAsk = null; }
    $('m-sub').textContent = !jam.inside ? 'Listen together' : !jam.others.length ? 'Nobody has joined yet' : jam.others.length === 1 ? 'You and ' + jam.others[0].name : 'You and ' + jam.others.length + ' others';
    if (jam.link) {
      rows.push({ qr: endpoint('jam/qr?of=' + encodeURIComponent(jam.link)) });
      rows.push({ note: 'Scan it with a phone to join', center: true });
    } else if (!jam.inside) {
      rows.push({ note: 'Friends scan a code with their phone, hear what plays here and add songs to it.' });
      rows.push(jamAsk ? { note: 'Starting\u2026' } : { key: 'start', icon: 'jam', label: 'Start a Jam', run: startJam });
    }
    if (jam.inside) {
      jam.others.slice(0, 4).forEach(function (m, i) { rows.push({ person: m, at: i + 1 }); });
      if (jam.others.length > 4) rows.push({ note: 'and ' + (jam.others.length - 4) + ' more' });
      // the focus waits here, not on what ends it for everyone
      rows.push({ key: 'done', icon: 'check', label: 'Done', run: function () { closeMenu(); } });
      rows.push({ key: 'end', icon: 'playlist-remove', label: jam.link ? 'End the Jam' : 'Leave the Jam', run: function () {
        closeMenu();
        post('jam/end').then(function (s) { if (s) toast(jam.link ? 'The Jam has ended' : 'You left the Jam'); });
      } });
    }
    menuRows(rows, 'jam', changed);
  }

  function startJam() {
    post('jam/start').then(function (s) {
      if (!s) return;
      clearTimeout(jamAsk);
      jamAsk = setTimeout(function () {
        jamAsk = null;
        if (menu.open && menu.level === 'jam') drawJam(true);
      }, 10000);
      if (menu.open && menu.level === 'jam') drawJam(true);
    });
  }
  $('p-jam-btn').addEventListener('click', function () { openJam($('p-jam-btn')); });

  function closeMenu(keepFocus) {
    if (!menu.open) return;
    menu.open = false;
    $('menu').classList.remove('open');
    if (player.open) wake();
    if (!keepFocus && menu.from && usable(menu.from)) focus(menu.from, true);
    else if (!keepFocus && player.open) focus($('p-toggle'));
  }

  // One row: { icon, label, run, more (a list follows), thumb, round, back }
  function menuRows(rows, level, keepFocus) {
    var box = $('m-list');
    var had = document.activeElement && box.contains(document.activeElement) ? document.activeElement.__key : null;
    menu.level = level;
    menu.up = null;
    menu.typed = null;
    box.innerHTML = '';
    rows.forEach(function (r) {
      if (r.note) { box.appendChild(h('div', { class: 'm-note' + (r.center ? ' center' : ''), text: r.note })); return; }
      if (r.qr) { box.appendChild(h('div', { class: 'm-qr', style: 'background-image:' + cssUrl(r.qr) })); return; }
      if (r.person) { box.appendChild(h('div', { class: 'm-person' }, [face(r.person, r.at), h('span', { text: r.person.name }), r.person.host ? h('i', { text: 'Host' }) : null])); return; }
      if (r.input !== undefined) {
        var field = h('input', { class: 'm-input focusable', type: 'text', autocomplete: 'off', spellcheck: 'false', 'aria-label': r.label });
        field.value = r.input;
        menu.typed = r.done;
        box.appendChild(field);
        return;
      }
      var lead = r.thumb !== undefined ? h('i', { class: 'm-thumb' + (r.round ? ' round-art' : '') }) : icon(r.icon);
      if (r.thumb) lead.style.backgroundImage = cssUrl(sized(r.thumb, 'small'));
      var el = h('button', { class: 'm-item focusable' + (r.back ? ' back' : '') }, [lead, h('span', { text: r.label }), r.more ? h('i', { class: 'icon chev', style: '--i:url(' + ICONS + 'chevron-right.svg)' }) : null]);
      el.__key = r.key || r.label;
      el.__more = !!r.more;
      el.addEventListener('click', function () { r.run(); });
      if (r.back) menu.up = r.run;
      box.appendChild(el);
    });
    $('menu').classList.toggle('typing', !!menu.typed);
    var again = null;
    if (keepFocus && had) each(box.children, function (el) { if (!again && el.__key === had) again = el; });
    var first = again || box.querySelector('.m-input') || box.querySelector('.m-item:not(.back)') || box.querySelector('.m-item');
    if (first) { first.focus({ preventScroll: true }); first.scrollIntoView({ block: 'nearest' }); }
    if (first && first.tagName === 'INPUT') first.select();   // typing replaces the name offered
    box.scrollTop = again ? box.scrollTop : 0;
  }

  function menuMain(keepFocus) {
    var t = menu.track, info = menu.info;
    // what plays has its heart in the status, whoever set it
    var liked = status && status.track && status.track.id === t.id ? !!status.liked : !!(info && info.liked);
    var artists = info ? info.artists : [];
    var albumId = (info && info.album_id) || t.album_id;
    var rows = [
      { key: 'next', icon: 'next', label: 'Play next', run: function () { queueSong(t, true); } },
      { key: 'queue', icon: 'queue-add', label: 'Add to queue', run: function () { queueSong(t, false); } },
      { key: 'like', icon: liked ? 'heart-solid' : 'heart', label: liked ? 'Remove from Liked Songs' : 'Add to Liked Songs', run: function () { closeMenu(); likeSong(t.id, !liked); } },
      { key: 'playlist', icon: 'playlist-add', label: 'Add to playlist', more: true, run: menuPlaylists },
      menu.list && detail.find === null && detail.tracks.length > 1 ? { key: 'move', icon: 'move', label: 'Move in this playlist', run: function () { carrySong(menu.from); } } : null,
      menu.list ? { key: 'remove', icon: 'playlist-remove', label: 'Remove from this playlist', run: function () { removeFromPlaylist(t, menu.list); } } : null,
      { key: 'radio', icon: 'radio', label: 'Go to song radio', run: function () { songRadio(t); } }
    ].filter(Boolean);
    if (albumId) rows.push({ key: 'album', icon: 'album', label: 'Go to album', run: function () { goTo({ kind: 'album', id: albumId, name: (info && info.album) || t.album, subtitle: t.artists, cover: (info && info.cover) || t.cover }); } });
    if (artists.length === 1) rows.push({ key: 'artist', icon: 'artist', label: 'Go to artist', run: function () { goTo(artistItem(artists[0])); } });
    if (artists.length > 1) rows.push({ key: 'artist', icon: 'artist', label: 'Go to artists', more: true, run: menuArtists });
    menuRows(rows, 'main', keepFocus);
  }

  function artistItem(a) { return { kind: 'artist', id: a.id, name: a.name, subtitle: 'Artist', cover: a.cover }; }

  function menuArtists() {
    var rows = [{ icon: 'chevron-right', label: 'Back', back: true, run: function () { menuMain(); } }];
    menu.info.artists.forEach(function (a) { rows.push({ thumb: a.cover || null, round: true, label: a.name, key: a.id, run: function () { goTo(artistItem(a)); } }); });
    menuRows(rows, 'artists');
  }

  function menuPlaylists() {
    var t = menu.track;
    menuRows([{ icon: 'chevron-right', label: 'Back', back: true, run: function () { menuMain(); } }, { note: 'Loading your playlists\u2026' }], 'playlists');
    api('playlists').then(function (lists) {
      if (!menu.open || menu.track !== t || menu.level !== 'playlists') return;
      var mine = lists.filter(function (p) { return p.editable; });
      var rows = [{ icon: 'chevron-right', label: 'Back', back: true, run: function () { menuMain(); } },
        { icon: 'add', label: 'New playlist', more: true, run: menuNewPlaylist }];
      mine.forEach(function (p) {
        rows.push({ thumb: p.cover || (p.covers && p.covers[0]) || null, label: p.name, key: p.id, run: function () { addToPlaylist(t, p); } });
      });
      menuRows(rows, 'playlists');
    }).catch(function (e) { toast('Your playlists did not load. ' + said(e)); menuMain(); });
  }

  // A new playlist with the song in it, named after it unless another name is typed.
  function menuNewPlaylist() {
    var t = menu.track;
    menuName(t.name, 'Create', menuPlaylists, function (name) { createPlaylist(t, name); });
  }

  // A name for a playlist to type, `offered` to begin with; `done` gets it once there is one.
  function menuName(offered, label, back, done) {
    var take = function (name) {
      name = name.trim();
      if (name) done(name); else toast('The playlist needs a name');
    };
    menuRows([{ icon: 'chevron-right', label: 'Back', back: true, run: back },
      { input: offered, label: 'Name of the playlist', done: take },
      { icon: 'check', label: label, run: function () { take($('m-list').querySelector('.m-input').value); } }], 'name');
  }

  // The queue as a playlist: the song that plays and what comes after it, under a name to type.
  function openQueueSave(from) {
    menu.track = null;
    menu.item = null;
    menu.list = null;
    menu.info = null;
    menu.from = from;
    menu.armed = true;
    $('m-art').className = 'm-art drawn-art';
    $('m-art').style.backgroundImage = '';
    setIcon($('m-icon'), 'playlist-add');
    $('m-title').textContent = 'Save the queue';
    $('m-sub').textContent = 'As a playlist, ' + (queueCount === 1 ? 'the song that plays' : 'from the song that plays on');
    showMenu();
    menuName('Queue of ' + new Date().toLocaleDateString('en-GB', { day: 'numeric', month: 'long' }), 'Save', closeMenu, function (name) {
      closeMenu();
      post('queue/save?name=' + encodeURIComponent(name)).then(function (s) { if (s) toast('Saved the queue as ' + name); });
    });
  }
  $('q-save').addEventListener('click', function () { openQueueSave($('q-save')); });

  function renameList(item, name) {
    closeMenu();
    post('playlist/rename?id=' + encodeURIComponent(item.id) + '&name=' + encodeURIComponent(name)).then(function (s) {
      if (!s) return;
      item.name = name;
      if (detail.item && detail.item.kind === 'playlist' && detail.item.id === item.id) { detail.item.name = name; setText($('d-title'), name); }
      toast('Renamed to ' + name);
    });
  }

  function createPlaylist(t, name) {
    closeMenu();
    post('playlist/new?name=' + encodeURIComponent(name) + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (s) toast('Made ' + name + ' with ' + t.name);
    });
  }

  function removeFromPlaylist(t, p) {
    closeMenu();
    post('playlist/remove?playlist=' + encodeURIComponent(p.id) + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (s) toastUndo('Removed from ' + p.name, function () {
        post('playlist/add?playlist=' + encodeURIComponent(p.id) + '&id=' + encodeURIComponent(t.id) + '&undo=true').then(function (s) {
          if (s) toast('Back in ' + p.name);
        });
      });
    });
  }

  function queueSong(t, next) {
    closeMenu();
    post('queue/add?id=' + encodeURIComponent(t.id) + (next ? '&next=true' : '')).then(function (s) {
      if (s) toast(s.remote ? 'Added to the queue on ' + s.remote.device + ': ' + t.name
        : next ? 'Playing next: ' + t.name : 'Added to queue: ' + t.name);
      if (s && player.queueOn) loadQueue();
    });
  }

  // `back`: it was just taken out, and goes back to its place.
  function likeSong(id, saved, back) {
    delete lists.liked;
    post('like?saved=' + saved + '&id=' + encodeURIComponent(id) + (back ? '&undo=true' : '')).then(function (s) {
      if (!s) return;
      likedNow(id, saved);
      if (saved) toast(back ? 'Back in Liked Songs' : 'Added to Liked Songs');
      else toastUndo('Removed from Liked Songs', function () { likeSong(id, true, true); });
    });
  }

  function addToPlaylist(t, p) {
    closeMenu();
    post('playlist/add?playlist=' + encodeURIComponent(p.id) + '&id=' + encodeURIComponent(t.id)).then(function (s) {
      if (s) toast('Added to ' + p.name);
    });
  }

  // The song's radio opens as a list, like a playlist: Play (or a song in it) starts it.
  function songRadio(t) {
    goTo({ kind: 'radio', id: t.id, name: t.name + ' Radio', by: 'With ' + t.artists + ' and more', cover: t.cover });
  }

  // An album or an artist page, from wherever the menu was opened (the player closes first).
  function goTo(item) {
    var from = menu.from;
    closeMenu(true);
    if (player.open) closePlayer();
    else if (from && usable(from)) from.focus({ preventScroll: true });   // where Back comes back to
    openItem(item);
  }

  function menuKey(e, k) {
    var box = $('m-list');
    var typing = document.activeElement && document.activeElement.classList.contains('m-input');
    if (typing && [KEY.UP, KEY.DOWN, KEY.ENTER, KEY.BACK, KEY.ESC].indexOf(k) < 0) return;   // the name is typed
    e.preventDefault();
    var items = Array.prototype.slice.call(box.querySelectorAll('.m-item, .m-input'));
    var at = items.indexOf(document.activeElement);
    if (k === KEY.BACK || k === KEY.ESC || (k === KEY.LEFT && menu.up)) {
      if (menu.up) menu.up(); else closeMenu();
      return;
    }
    if (k === KEY.ENTER && typing) { if (!e.repeat) menu.typed(document.activeElement.value); return; }
    if (k === KEY.UP || k === KEY.DOWN) {
      var next = items[Math.max(0, Math.min(items.length - 1, (at < 0 ? 0 : at + (k === KEY.DOWN ? 1 : -1))))];
      if (next) { next.focus({ preventScroll: true }); next.scrollIntoView({ block: 'nearest' }); }
      return;
    }
    if (k === KEY.RIGHT && items[at] && items[at].__more) { items[at].click(); return; }
    // OK picks only once the press that opened the menu was let go
    if (k === KEY.ENTER && menu.armed && !e.repeat && items[at]) items[at].click();
  }

  $('p-more').addEventListener('click', function () { if (status && status.track) openMenu(status.track, $('p-more'), true); });
