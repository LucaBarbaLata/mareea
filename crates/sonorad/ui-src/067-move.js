  // ---------- moving a song to another place in a playlist of the listener's ----------
  // Picked up from its menu, up and down carry it, further the longer the key is held; OK drops it there
  // and Back puts it back. With the pointer, a click on a row drops it in that row's place. Until then
  // only transforms move, and nobody is told.
  var carry = { on: false, el: null, item: null, from: 0, to: 0, held: 0, scroll: 0 };
  var CARRY_STEPS = [[24, 10], [10, 3], [0, 1]];   // [from this repeat on, by this many places]
  var movesSent = Promise.resolve(), movesOut = 0;   // one after the other: each counts from the one before

  function carrySong(el) {
    closeMenu();
    if (!el || !el.isConnected || !el.__track) return;
    focus(el, true);
    var scale = parseFloat(getComputedStyle($('app')).getPropertyValue('--s')) || 1;
    var main = $('main').getBoundingClientRect(), row = el.getBoundingClientRect();
    carry = { on: true, el: el, item: detail.item, from: el.__index, to: el.__index, held: 0,
      // where the page would have to stand for the row to be in its middle, even past its ends
      scroll: $('main').scrollTop + (row.top + row.height / 2 - main.top - main.height / 2) / scale };
    el.classList.add('carried');
    $('d-list').classList.add('carrying');
    toast('Up and down move it, OK drops it, Back puts it back', 5000);
  }

  // The rows between its old place and the new one make room.
  function makeRoom() {
    each($('d-list').querySelectorAll('.trk'), function (row) {
      var i = row.__index, by = 0;
      if (row === carry.el) by = carry.to - carry.from;
      else if (i > carry.from && i <= carry.to) by = -1;
      else if (i < carry.from && i >= carry.to) by = 1;
      if ((row.__by || 0) === by) return;
      row.__by = by;
      row.style.transform = by ? 'translateY(' + by * ROW_STRIDE + 'px)' : '';
      setText(row.querySelector('.num'), i + by + 1);
    });
  }

  function carryTo(place, fast) {
    var box = $('d-list');
    carry.to = Math.max(0, Math.min(detail.tracks.length - 1, place));
    if (box.__ensure) box.__ensure(carry.to);
    else {
      var rows = box.querySelectorAll('.trk'), last = rows[rows.length - 1];
      if (last && carry.to >= last.__index - 12) last.__more();
    }
    makeRoom();
    $('main').scrollTo({ top: carry.scroll + (carry.to - carry.from) * ROW_STRIDE, behavior: fast ? 'auto' : 'smooth' });
  }

  // Lets go of it: the rows stand as they did.
  function carryStop() {
    if (!carry.on) return;
    carry.to = carry.from;
    makeRoom();
    carry.on = false;
    carry.el.classList.remove('carried');
    $('d-list').classList.remove('carrying');
  }

  function putBack() {
    var el = carry.el;
    carryStop();
    $('toast').classList.remove('show');
    drawPlace(el.__index);
    focus(el, true);
  }

  function dropSong() {
    var item = carry.item, from = carry.from, to = carry.to, id = carry.el.__track.id, path = listPath(item);
    if (to === from) { putBack(); return; }
    var songs = detail.tracks.slice();
    songs.splice(to, 0, songs.splice(from, 1)[0]);
    carryStop();
    var scroll = $('main').scrollTop, drawn = $('d-list').querySelectorAll('.trk').length;
    lists[path] = { at: Date.now(), p: Promise.resolve(songs), timing: {}, here: true };
    renderTracks(item, songs, Math.max(drawn, to + 1));
    $('main').scrollTop = scroll;
    drawPlace(to);
    focus(byKey('trk:' + to) || $('d-play'), true);
    toast('Moved to place ' + (to + 1));
    movesOut++;
    movesSent = movesSent.then(function () {
      return post('playlist/move?playlist=' + encodeURIComponent(item.id) + '&id=' + encodeURIComponent(id) + '&from=' + from + '&to=' + to);
    }).then(function (s) {
      // refused, which `post` said, or an older answer drew the page meanwhile: what there is now is asked for
      movesOut--;
      if (!s || (!movesOut && detail.item === item && idsOf(detail.tracks) !== idsOf(songs))) listChanged(path);
    });
  }
  function idsOf(tracks) { return tracks.map(function (t) { return t.id; }).join(' '); }

  // A key while a song is carried; false when it means what it always does.
  function carryKey(e, k) {
    if (k === KEY.UP || k === KEY.DOWN) {
      carry.held = e.repeat ? carry.held + 1 : 0;
      var by = CARRY_STEPS.filter(function (s) { return carry.held >= s[0]; })[0][1];
      carryTo(carry.to + (k === KEY.DOWN ? by : -by), e.repeat);
    } else if (k === KEY.ENTER) {
      if (!e.repeat) dropSong();
    } else if (k === KEY.BACK || k === KEY.ESC) putBack();
    else if (k !== KEY.LEFT && k !== KEY.RIGHT) return false;
    e.preventDefault();
    return true;
  }

  document.addEventListener('click', function (e) {
    if (!carry.on) return;
    e.preventDefault();
    e.stopPropagation();
    var row = e.target.closest ? e.target.closest('#d-list .trk') : null;
    if (!row) { putBack(); return; }
    if (row !== carry.el) carryTo(row.__index + (row.__by || 0), true);
    dropSong();
  }, true);
