  // ---------- the splash (splash.css), from the launch until Home is drawn under it ----------
  // index.html draws it first thing and splash.js runs its way in. It goes once Home, the fonts, the
  // hero's picture, the first covers and the light are there (each waited for a little at most), never
  // before the logo and its name are in (SPLASH_MIN from the start of the way in), or after SPLASH_MAX
  // whatever came, and the app comes in under it (body.entering in app.css).
  // Only in the TV app: a page opened on a laptop or by a test starts without it.
  var SPLASH_MIN = 2000, SPLASH_MAX = 15000, ART_WAIT = 2500, COVERS_WAIT = 1500, FIRST_COVERS = 7, AMBIENT_WAIT = 1500;
  var splashOn = false, homeDrawnAt = 0;
  function splashSay(text) {
    var el = $('splash-text');
    if (splashOn && el && el.textContent !== text) el.textContent = text;
  }
  function splashBegin() {
    var el = $('splash');
    if (!el) return;
    if (!IN_APP) { el.parentNode.removeChild(el); return; }
    splashOn = true;
    document.body.classList.add('splashing');
    document.body.classList.add('rows-wait');
    setTimeout(function () { splashOut('Home took too long'); }, SPLASH_MAX);
  }
  // resolves once `url` is loaded, or could not be, or after `most` ms
  function loaded(url, most) {
    return new Promise(function (done) {
      if (!url) { done(); return; }
      var img = new Image();
      img.onload = img.onerror = function () { done(); };
      img.src = url;
      setTimeout(done, most);
    });
  }
  // The pictures the last Home began with, loaded while sonorad starts: Home is drawn from the same
  // copy, and then finds them there instead of having the splash wait for them.
  var PICTURES_KEY = 'mareea.pictures', picturesHeld = [];
  function loadLastPictures() {
    var urls = [];
    try { urls = JSON.parse(localStorage.getItem(PICTURES_KEY)) || []; } catch (e) { /* none */ }
    picturesHeld = urls.map(function (url) { var img = new Image(); img.src = url; return img; });
  }
  function keepPictures(art) {
    var urls = Array.prototype.slice.call($('sections').querySelectorAll('.card .art'), 0, FIRST_COVERS).map(function (el) {
      var m = /url\(["']?([^"')]+)/.exec(el.style.backgroundImage || '');
      return m && m[1];
    });
    urls = [art && sized(art, 'large')].concat(urls).filter(Boolean);
    try { localStorage.setItem(PICTURES_KEY, JSON.stringify(urls)); } catch (e) { /* not kept */ }
  }
  // the first cards' covers, whether drawn as <img> or as a background
  function firstCovers() {
    var arts = Array.prototype.slice.call($('sections').querySelectorAll('.card img, .card .art'), 0, FIRST_COVERS);
    return Promise.all(arts.map(function (el) {
      if (el.tagName === 'IMG') {
        return el.complete ? null : new Promise(function (done) {
          el.addEventListener('load', done);
          el.addEventListener('error', done);
          setTimeout(done, COVERS_WAIT);
        });
      }
      var m = /url\(["']?([^"')]+)/.exec(el.style.backgroundImage || '');
      return loaded(m && m[1], COVERS_WAIT);
    }));
  }
  // how long the splash has to stay yet for its logo and name to have come in
  function splashLeft() {
    var intro = window.splashIntro;
    return Math.max(0, SPLASH_MIN - (Date.now() - launchedAt - (intro ? intro.go : 0)));
  }
  function splashReady() {
    if (!splashOn) return;
    var art = $('hero').__art;
    var fonts = document.fonts && document.fonts.ready ? document.fonts.ready : null;
    keepPictures(art);
    Promise.all([fonts, loaded(art ? sized(art, 'large') : null, ART_WAIT), firstCovers(), ambientShown(AMBIENT_WAIT)]).then(function () {
      setTimeout(function () { afterFrame(function () { splashOut('Home ready'); }); }, splashLeft());
    });
  }
  function splashOut(why) {
    if (!splashOn) return;
    splashOn = false;
    picturesHeld = [];
    var el = $('splash'), body = document.body;
    body.classList.remove('splashing');
    body.classList.add('entering');
    el.classList.add('out');
    setTimeout(function () { body.classList.remove('rows-wait'); }, 380);
    setTimeout(function () {
      body.classList.remove('entering');
      if (el.parentNode) el.parentNode.removeChild(el);
    }, 1400);
    startupReport(why);
  }
  // One line per launch in /tmp/mareea.log: when app.js came (splash.js loads it once the glow
  // breathes), Homebrew Channel answered, sonorad answered, Home was drawn and the splash went, and
  // how smooth the way in was (splash.js counts its frames).
  var launchedAt = (window.performance && performance.timing && performance.timing.navigationStart) || Date.now();
  var scriptAt = Date.now(), execAt = 0, upAt = 0, ranAlready = false;
  function startupReport(why) {
    function at(t) { return t ? ((t - launchedAt) / 1000).toFixed(2) + ' s' : '-'; }
    var intro = window.splashIntro;
    report('startup: ' + (ranAlready ? 'sonorad ran already, ' : '') + 'app.js ' + at(scriptAt) + ', Homebrew Channel answered ' + at(execAt) +
      ', sonorad answered ' + at(upAt) + ', home drawn ' + at(homeDrawnAt) + ', splash gone ' + at(Date.now()) + ' after the launch (' + why + ')' +
      (intro && intro.frames ? '; way in from ' + intro.go + ' ms: ' + intro.frames + ' frames, longest ' + intro.longest + ' ms, gaps ' +
        (intro.gaps.join(' ') || 'none') + ' (ms after the launch: length), ' + intro.marks.join(', ') : ''));
  }

  // ---------- sonorad, started by the app ----------
  // bin/start.sh runs as root through Homebrew Channel and does nothing while sonorad runs, so splash.js
  // asks for it at the launch, and the page looks every POLL ms until sonorad answers, then starts (begin).
  var POLL = 150, START_AGAIN = 30000, SLOW = 40000;
  var startedAt = 0;
  function startSonorad() {
    var early = window.splashStart;
    startedAt = Date.now();
    // the first time it was asked already
    if (early && early.at && !early.taken) {
      early.taken = true;
      startedAt = early.at;
      early.then = function () {
        var reply = {};
        try { reply = JSON.parse(early.raw) || {}; } catch (e) { /* not JSON */ }
        started(reply, early.raw, early.answeredAt);
      };
      if (early.answeredAt) early.then();
      return;
    }
    var bridge = luna('luna://org.webosbrew.hbchannel.service/exec', { command: START }, function (reply, raw) { started(reply, raw, Date.now()); });
    if (!bridge && FROM_APP) splashSay('This TV does not let the app start its music service.');
  }
  function started(reply, raw, at) {
    if (reply.returnValue === false) {
      splashSay('Homebrew Channel could not start the music service: ' + (reply.errorText || raw) + '. Is the TV still rooted?');
      return;
    }
    secretFrom(reply);
    if (!execAt) execAt = at;
  }
  function untilAnswering(then, first) {
    var x = new XMLHttpRequest();
    // sonorad answers nobody without the secret, which comes with Homebrew Channel's reply
    if (FROM_APP && !execAt) { again(); return; }
    x.open('GET', endpoint('state'));
    x.timeout = 1500;
    x.onload = function () {
      if (x.status === 409) { upAt = Date.now(); signIn(); return; }
      if (x.status !== 200) { again(); return; }
      upAt = Date.now();
      ranAlready = !!first;
      then();
    };
    x.onerror = x.ontimeout = again;
    x.send();
    function again() {
      var now = Date.now();
      if (now - startedAt > START_AGAIN) startSonorad();
      if (now - launchedAt > SLOW) splashSay('The music service has not answered for ' + Math.round((now - launchedAt) / 1000) + ' seconds. If this goes on, restart the TV.');
      setTimeout(function () { untilAnswering(then, false); }, POLL);
    }
  }
  // the icons index.html names, from sonorad instead of the app's folder (see ICONS)
  function iconsFromSonorad() {
    if (!FROM_APP) return;
    each(document.querySelectorAll('[style*="url(hi/"]'), function (el) {
      el.setAttribute('style', el.getAttribute('style').replace(/url\(hi\//g, 'url(' + ICONS));
    });
  }
  function begin() {
    iconsFromSonorad();
    api('state').then(render).catch(function () { /* the socket brings it */ });
    if (IN_APP) tellShown();
    connect();
    loadHome();
    if (IN_APP) greet();
    setTimeout(lookForUpdate, UPDATE_AFTER);
  }

  // ---------- start ----------
  // the page under the splash is laid out only now (body.booting in app.css): nothing of it was drawn
  // while the way in ran
  document.body.classList.remove('booting');
  splashBegin();
  if (/[?&]open=player\b/.test(params) || launchedForPlayer()) wantPlayer = Date.now();
  if (IN_APP) guardScreenSaver();
  setTv(/[?&]tv\b/.test(params) || (!/[?&]notv\b/.test(params) && (IN_APP || /Web0S|webOS/i.test(navigator.userAgent))));
  if (IN_APP) {
    loadLastPictures();
    startSonorad();
    untilAnswering(begin, true);
  } else {
    begin();
  }
