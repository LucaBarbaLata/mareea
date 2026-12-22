  // ---------- typing to find a song in a long playlist or in Liked Songs ----------
  // The button in the page's head turns its row of buttons into a box to type in, and the list shows
  // only what matches; Back shows all of it again. `detail.find` is what was typed, null while closed.
  var FIND_FROM = 30;      // a list of this many songs has the button
  var FIND_AFTER = 120;    // the list follows this long after a letter
  var findTimer = null;

  // Without accents or capitals: "stefan" finds "\u0218tefan".
  function plain(text) { return String(text || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase(); }

  // The places in `tracks` of the songs with every word of `text` in their title, artists or album.
  function placesOf(tracks, text) {
    if (tracks.__plain === undefined) tracks.__plain = tracks.map(function (t) { return plain(t.name + ' ' + t.artists + ' ' + t.album); });
    var words = plain(text).split(/\s+/), at = [];
    tracks.__plain.forEach(function (has, i) { if (words.every(function (w) { return has.indexOf(w) >= 0; })) at.push(i); });
    return at;
  }

  // The button when the page's list is long enough, the box while it is open.
  function drawFind() {
    var open = detail.find !== null, kind = detail.item && detail.item.kind;
    $('d-find').classList.toggle('hidden', !(kind === 'playlist' || kind === 'liked') || detail.tracks.length < FIND_FROM);
    $('d-actions').classList.toggle('hidden', open || kind === 'user');
    $('d-find-box').classList.toggle('hidden', !open);
    if (open && document.activeElement !== $('d-find-text')) $('d-find-text').value = detail.find;
  }

  function openFind() {
    detail.find = '';
    drawFind();
    focus($('d-find-text'));
  }

  // All of the list again: from a song that was found, at that song.
  function closeFind() {
    var from = document.activeElement, place = from && from.__track && $('d-list').contains(from) ? from.__index : -1;
    clearTimeout(findTimer);
    detail.find = null;
    drawFind();
    renderTracks(detail.item, detail.tracks);
    drawPlace(place);
    focus(byKey('trk:' + place) || $('d-find'), true);
  }

  $('d-find').addEventListener('click', openFind);
  $('d-find-text').addEventListener('input', function () {
    clearTimeout(findTimer);
    findTimer = setTimeout(function () {
      if (detail.find === null) return;
      detail.find = $('d-find-text').value.trim();
      renderTracks(detail.item, detail.tracks);
    }, FIND_AFTER);
  });
