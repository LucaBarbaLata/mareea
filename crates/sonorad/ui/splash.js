// Runs the splash (splash.css) from the app's launch, and only then the app: the icon pops in alone
// in the middle, at OPEN_AT the name comes out of it to the right (`.open`), at GLOW_AT the glow
// starts breathing (`.glow`), and at LOAD_AT app.js is loaded, which starts sonorad and draws Home
// under the splash (Luca, 2026-12-15: "start loading once the opening animation is over and the
// loading glow comes"), so nothing competes with the way in on the TV. The page is the app's own
// (file://), so there is no hand-over to another page either. Outside the TV app (a laptop, a test)
// there is no splash and app.js comes at once. The way in counts its frames into
// window.splashIntro, which app.js logs. Runs right after the splash's markup, before the first
// paint. Chromium 79.
(function () {
  var OPEN_AT = 700, GLOW_AT = 1650, LOAD_AT = GLOW_AT, BREATH = 2400;
  var splash = document.getElementById('splash');
  var inApp = location.protocol === 'file:' || /[?&]app\b/.test(location.search);
  var t = window.performance && performance.timing;
  var launched = (t && t.navigationStart) || Date.now();

  // app.js once the page is parsed (a script added from here would otherwise run before it is)
  function load() {
    function add() {
      var script = document.createElement('script');
      script.src = 'app.js';
      document.body.appendChild(script);
    }
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', add);
    else add();
  }
  if (!splash || !inApp) { load(); return; }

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
  // a stage still to come at its time; one already past (a page opened late) in place at once
  function at(when, fn) {
    if (gone >= when) instantly(fn);
    else setTimeout(fn, when - gone);
  }
  at(OPEN_AT, function () { splash.classList.add('open'); });
  at(GLOW_AT, function () { breathe(); splash.classList.add('glow'); });
  setTimeout(load, Math.max(0, LOAD_AT - gone));
})();
