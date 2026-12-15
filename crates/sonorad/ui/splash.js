// Runs the splash (splash.css) from the app's launch: the icon pops in alone in the middle, at
// OPEN_AT the name comes out of it to the right (`.open`), at GLOW_AT the glow starts breathing
// (`.glow`). The loader and sonorad's page both run it, timed from the launch (the loader's own
// start, or `boot=` in the page's address), so the page goes on where the loader was: a stage
// already past is put in place at once, and the breathing is at the same point of its loop.
// Runs right after the splash's markup, before the first paint. Chromium 79.
(function () {
  var splash = document.getElementById('splash');
  if (!splash) return;
  var OPEN_AT = 700, GLOW_AT = 1650, BREATH = 2400, MOVES = 1000;
  var m = /[?&]boot=(\d+)/.exec(location.search);
  var t = window.performance && performance.timing;
  var launched = m ? +m[1] : (t && t.navigationStart) || Date.now();
  var gone = Math.max(0, Date.now() - launched);
  var word = splash.querySelector('.splash-word');

  // the icon alone sits in the middle: half the name's width to the right of its place
  function centre() {
    if (!splash.classList.contains('open')) splash.style.setProperty('--shift', Math.round(word.offsetWidth / 2) + 'px');
  }
  centre();
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(centre);

  // the ways in, resumed where the loader left them
  var resumed = splash.querySelectorAll('.splash-logo, .splash-glow');
  for (var i = 0; i < resumed.length; i++) resumed[i].style.animationDelay = -gone + 'ms';

  function breathe() {
    var phase = -((Date.now() - launched - GLOW_AT) % BREATH);
    var glows = splash.querySelectorAll('.splash-shine, .splash-halo');
    for (var j = 0; j < glows.length; j++) glows[j].style.animationDelay = Math.min(0, phase) + 'ms';
  }
  function stage(cls, at, before) {
    if (gone < at) {
      setTimeout(function () { if (before) before(); splash.classList.add(cls); }, at - gone);
      return;
    }
    // past it already: in place at once when its motion is over, else from where it is
    if (before) before();
    if (gone >= at + MOVES) {
      splash.classList.add('instant');
      requestAnimationFrame(function () { requestAnimationFrame(function () { splash.classList.remove('instant'); }); });
    }
    splash.classList.add(cls);
  }
  stage('open', OPEN_AT);
  stage('glow', GLOW_AT, breathe);
})();
