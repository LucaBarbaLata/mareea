  // ---------- names too long for their place: they slide by while their card or row has the focus ----------
  // The focus rests on it for a moment first, so walking along a row moves nothing. A name goes to its
  // end and back SLIDES times and then stands again with its dots: a TV left alone has nothing moving.
  // Only a transform on the words themselves, which the TV moves without painting.
  var SLIDE_REST = 900, SLIDE_HOLD = 1400, SLIDE_SPEED = 75, SLIDES = 3;   // ms, ms at each end, px a second
  var slide = { timer: null, moved: [] };
  var stillPlease = window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)').matches;

  document.addEventListener('focusin', function (e) {
    slideStop();
    var el = e.target;
    if (stillPlease || !el.animate || !el.classList || !(el.classList.contains('card') || el.classList.contains('trk'))) return;
    slide.timer = setTimeout(function () {
      // the row may have been drawn anew meanwhile
      if (document.activeElement === el) each(el.querySelectorAll('.title, .sub, .tt b, .tt i, .al'), slideBy);
    }, SLIDE_REST);
  });
  document.addEventListener('focusout', slideStop);

  function slideBy(place) {
    var over = place.scrollWidth - place.clientWidth;
    if (over < 2) return;
    var words = h('span', { class: 'slide' });
    while (place.firstChild) words.appendChild(place.firstChild);
    place.appendChild(words);
    place.classList.add('sliding');
    over = Math.ceil(words.getBoundingClientRect().width / (place.getBoundingClientRect().width / place.clientWidth) - place.clientWidth);
    var go = over / SLIDE_SPEED * 1000, all = 2 * (go + SLIDE_HOLD), end = 'translateX(' + -over + 'px)';
    var moving = words.animate([
      { transform: 'none', offset: 0 },
      { transform: 'none', offset: SLIDE_HOLD / 2 / all },
      { transform: end, offset: (SLIDE_HOLD / 2 + go) / all },
      { transform: end, offset: (SLIDE_HOLD * 1.5 + go) / all },
      { transform: 'none', offset: (SLIDE_HOLD * 1.5 + 2 * go) / all },
      { transform: 'none', offset: 1 }
    ], { duration: all, iterations: SLIDES });
    var moved = { place: place, words: words, moving: moving };
    slide.moved.push(moved);
    moving.onfinish = function () { slideBack(moved); };
  }

  function slideBack(moved) {
    var i = slide.moved.indexOf(moved);
    if (i < 0) return;
    slide.moved.splice(i, 1);
    moved.moving.onfinish = null;
    moved.moving.cancel();
    while (moved.words.firstChild) moved.place.insertBefore(moved.words.firstChild, moved.words);
    if (moved.words.parentNode) moved.words.parentNode.removeChild(moved.words);
    moved.place.classList.remove('sliding');
  }

  function slideStop() {
    clearTimeout(slide.timer);
    slide.moved.slice().forEach(slideBack);
  }

