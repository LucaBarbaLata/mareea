// Runs the splash (splash.css), and only then the app: the icon pops in alone in the middle, at
// OPEN_AT the name comes out of it to the right (`.open`), at GLOW_AT the glow starts breathing
// (`.glow`), and at LOAD_AT app.js is loaded, which draws Home under the splash, so nothing of the page
// competes with the way in on the TV. sonorad is asked for right at the launch, as it takes about as
// long as the way in to start and sign in to Spotify (window.splashStart, which app.js takes over). The way in starts when the TV shows the app's
// window, not at the launch: WebAppMgr lays the page out hidden and shows it 0.3-0.5 s later, and its
// first frames after that come slowly, so until HOLD ms after it is shown the splash is its light alone
// (`.wait`), and the icon pops in where it can be seen whole. Outside the TV app (a laptop, a test) there is no splash and
// app.js comes at once. The way in counts its frames into window.splashIntro, which app.js logs.
// Runs right after the splash's markup, before the first paint. Chromium 79.
(function () {
  var OPEN_AT = 700, GLOW_AT = 1650, LOAD_AT = GLOW_AT;
  // after the window is shown; at the latest LATEST ms after the launch, should it never say so
  var HOLD = 150, LATEST = 1500;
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
  // bin/start.sh, run as root by Homebrew Channel; its answer (this run's secret) waits for app.js
  var start = window.splashStart = { command: 'sh /media/developer/apps/usr/palm/applications/com.lucariki.mareea/bin/start.sh', at: 0, answeredAt: 0, raw: '', then: null, bridge: null };
  function startService() {
    if (location.protocol !== 'file:' || typeof window.PalmServiceBridge !== 'function') return;
    start.at = Date.now();
    start.bridge = new window.PalmServiceBridge();
    start.bridge.onservicecallback = function (raw) {
      start.answeredAt = Date.now();
      start.raw = raw;
      if (start.then) start.then();
    };
    start.bridge.call('luna://org.webosbrew.hbchannel.service/exec', JSON.stringify({ command: start.command }));
  }
  if (!splash || !inApp) { load(); return; }
  startService();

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
      .then(function () { mark('fonts'); instantly(centre); }, function () {});
  }

  // how smooth the way in was: when it began (ms after the launch), the frames drawn until the glow,
  // the longest gap between two, where the gaps over GAP ms fell (ms after the launch: length), and
  // when the page was shown, parsed, loaded and had its fonts
  var GAP = 40;
  var intro = window.splashIntro = { go: 0, frames: 0, longest: 0, gaps: [], marks: [] };
  function mark(what) { intro.marks.push(what + ' ' + (Date.now() - launched)); }
  function count(until) {
    var last = 0;
    requestAnimationFrame(function frame(now) {
      if (last) {
        var gap = Math.round(now - last);
        intro.longest = Math.max(intro.longest, gap);
        if (gap > GAP) intro.gaps.push((Date.now() - launched) + ':' + gap);
      }
      last = now;
      intro.frames++;
      if (Date.now() < until) requestAnimationFrame(frame);
    });
  }
  if (document.hidden) mark('hidden');
  document.addEventListener('visibilitychange', function () { mark(document.visibilityState); });
  document.addEventListener('DOMContentLoaded', function () { mark('dom'); });
  window.addEventListener('load', function () { mark('load'); });

  var begun = false;
  function begin() {
    if (begun) return;
    begun = true;
    intro.go = Date.now() - launched;
    splash.classList.remove('wait');
    count(Date.now() + GLOW_AT);
    setTimeout(function () { mark('open'); splash.classList.add('open'); }, OPEN_AT);
    setTimeout(function () { mark('glow'); splash.classList.add('glow'); }, GLOW_AT);
    setTimeout(load, LOAD_AT);
  }
  if (document.hidden) {
    document.addEventListener('visibilitychange', function shown() {
      if (document.hidden) return;
      document.removeEventListener('visibilitychange', shown);
      setTimeout(begin, HOLD);
    });
    setTimeout(begin, Math.max(0, LATEST - (Date.now() - launched)));
  } else {
    setTimeout(begin, HOLD);
  }
})();
