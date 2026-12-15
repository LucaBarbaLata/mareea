// Runs the splash (splash.css) from the app's launch: the icon pops in alone in the middle, at
// OPEN_AT the name comes out of it to the right (`.open`), at GLOW_AT the glow starts breathing
// (`.glow`). The loader and sonorad's page both run it, timed from the launch (the loader's own
// start, or `boot=` in the page's address), so the page goes on where the loader was: a stage
// already past is put in place at once. The way in counts its frames into window.splashIntro.
// Runs right after the splash's markup, before the first paint. Chromium 79.
// Next (Luca, 2026-12-15): one page from the IPK, and app.js loaded only once the glow breathes.
(function () {
  var OPEN_AT = 700, GLOW_AT = 1650, BREATH = 2400;
  var splash = document.getElementById('splash');
  if (!splash) return;
  var m = /[?&]boot=(\d+)/.exec(location.search);
  var t = window.performance && performance.timing;
  var launched = m ? +m[1] : (t && t.navigationStart) || Date.now();

  var gone = Math.max(0, Date.now() - launched);
  var word = splash.querySelector('.splash-word');
  // the icon alone sits in the middle: half the name's width to the right of its place. Measured
  // again once Inter is in, as the TV's fallback font is wider or narrower, and moved there at once.
  function centre() {
    if (!splash.classList.contains('open')) splash.style.setProperty('--shift', Math.round(word.offsetWidth / 2) + 'px');
  }
  function instantly(change) {
    splash.classList.add('instant');
    change();
    requestAnimationFrame(function () { requestAnimationFrame(function () { splash.classList.remove('instant'); }); });
  }
  centre();
  if (document.fonts && document.fonts.load) {
    Promise.all([document.fonts.load('700 104px Inter'), document.fonts.load('500 104px Inter')])
      .then(function () { instantly(centre); }, function () {});
  }

  // how smooth the way in was: frames drawn and the longest gap between two
  var intro = window.splashIntro = { frames: 0, longest: 0 };
  var last = 0;
  function count(now) {
    if (last) intro.longest = Math.max(intro.longest, Math.round(now - last));
    last = now;
    intro.frames++;
    if (Date.now() - launched < GLOW_AT) requestAnimationFrame(count);
  }
  if (gone < GLOW_AT) requestAnimationFrame(count);

  function breathe() {
    var phase = -((Date.now() - launched - GLOW_AT) % BREATH);
    var glows = splash.querySelectorAll('.splash-shine, .splash-halo');
    for (var j = 0; j < glows.length; j++) glows[j].style.animationDelay = Math.min(0, phase) + 'ms';
  }
  // a stage still to come at its time; one already past (the page after the loader) in place at once
  function at(when, fn) {
    if (gone >= when) instantly(fn);
    else setTimeout(fn, when - gone);
  }
  at(OPEN_AT, function () { splash.classList.add('open'); });
  at(GLOW_AT, function () { breathe(); splash.classList.add('glow'); });
})();
