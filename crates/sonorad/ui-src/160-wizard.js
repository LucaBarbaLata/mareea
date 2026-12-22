  // ---------- the TV app's comings and goings: once it leaves the screen, sonorad stops the ----------
  // music, closes the app and ends; the screen saver over it is no leave.
  function tellShown() {
    var seen = endpoint('ui?shown=' + !document.hidden);
    if (navigator.sendBeacon && document.hidden) navigator.sendBeacon(seen);
    else fetch(seen, { method: 'POST' }).catch(function () { online(false); });
  }
  if (IN_APP) {
    document.addEventListener('visibilitychange', tellShown);
    document.addEventListener('webOSRelaunch', tellShown);
  }

  // ---------- the wizard: the first start's sign-in, and setting up or removing lossless ----------
  // One page at a time over everything else, drawn from what sonorad says every second. While nobody
  // is signed in sonorad only answers the sign-in (setup.rs); lossless is its add-on (lossless.rs),
  // offered once after the first sign-in and from then on in Settings. Its API key is typed on a phone
  // (key.html, from the QR code), as nobody types one with a remote.
  var WIZARD_ASK = 1000;
  // goal: what it is open for ('sign-in', 'lossless' or 'remove'); first: offered by itself
  var wizard = { open: false, goal: '', first: false, drawn: '', back: null, timer: null, from: null };

  // Like api(), but an answer that does not come raises no offline screen: sonorad starting over is
  // part of this.
  function ask(path, body) {
    var how = body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
    return fetch(endpoint(path), how).then(function (r) {
      return r.text().then(function (t) {
        if (!r.ok) { var e = new Error(t || ('HTTP ' + r.status)); e.status = r.status; throw e; }
        return t ? JSON.parse(t) : null;
      });
    });
  }

  function openWizard(goal, first) {
    if (!wizard.open) wizard.from = document.activeElement;
    wizard.open = true;
    wizard.goal = goal;
    wizard.first = !!first;
    if (document.activeElement) document.activeElement.blur();
    $('wizard').classList.remove('hidden');
  }

  function closeWizard() {
    if (!wizard.open) return;
    clearTimeout(wizard.timer);
    wizard.open = false;
    wizard.goal = '';
    wizard.drawn = '';
    $('wizard').classList.add('hidden');
    focus(usable(wizard.from) && wizard.from !== document.body ? wizard.from : view === 'home' ? $('hero-play') : activeTab());
    wizard.from = null;
  }

  // Draws a page: {title, text, steps, busy, trouble, qr, buttons: [{label, run}], back}. Drawn again
  // only when it changed, so the focus stays; `back` is what the Back key does.
  function wizardPage(page) {
    wizard.back = page.back || null;
    $('wz-doing').textContent = page.busy || '';
    $('wz-busy').classList.toggle('hidden', !page.busy);
    var drawn = JSON.stringify([page.title, page.text, page.steps, page.trouble, page.qr, (page.buttons || []).map(function (b) { return b.label; })]);
    if (drawn === wizard.drawn) return;
    var turned = wizard.drawn === '' || JSON.parse(wizard.drawn)[0] !== page.title;
    wizard.drawn = drawn;
    $('wz-title').textContent = page.title;
    $('wz-text').textContent = page.text || '';
    $('wz-steps').innerHTML = '';
    (page.steps || []).forEach(function (step, i) {
      $('wz-steps').appendChild(h('li', null, [h('i', { text: String(i + 1) }), h('span', { text: step })]));
    });
    $('wz-trouble').textContent = page.trouble || '';
    $('wz-qr').classList.toggle('hidden', !page.qr);
    if (page.qr) $('wz-qr').style.backgroundImage = cssUrl(page.qr);
    var box = $('wz-buttons');
    box.innerHTML = '';
    (page.buttons || []).forEach(function (b, i) {
      var el = h('button', { class: 'pill' + (i ? ' ghost' : ''), text: b.label });
      el.addEventListener('click', b.run);
      el.addEventListener('mouseenter', function () { el.focus({ preventScroll: true }); });
      box.appendChild(el);
    });
    if (box.firstChild) box.firstChild.focus({ preventScroll: true });
    if (turned) replay(document.querySelector('.wz-page'), 'turn');
  }

  function wizardKey(e, k) {
    e.preventDefault();
    var buttons = Array.prototype.slice.call($('wz-buttons').children);
    var at = buttons.indexOf(document.activeElement);
    if (k === KEY.BACK || k === KEY.ESC) { if (!e.repeat && wizard.back) wizard.back(); return; }
    if (k === KEY.ENTER) { if (!e.repeat && buttons[at]) buttons[at].click(); return; }
    var step = k === KEY.RIGHT || k === KEY.DOWN ? 1 : k === KEY.LEFT || k === KEY.UP ? -1 : 0;
    var next = buttons[at < 0 ? 0 : at + step];
    if (step && next) next.focus({ preventScroll: true });
  }

  // Nobody is signed in: shown until one of Spotify's apps picks the TV.
  function signIn() {
    openWizard('sign-in');
    setTimeout(function () { splashOut('nobody is signed in'); }, splashLeft());
    if (IN_APP) tellShown();
    watchSignIn();
  }
  function watchSignIn() {
    ask('setup').then(function (s) {
      var done = s.stage === 'done';
      wizardPage({
        title: 'Welcome to Mareea', text: 'Sign in with your phone. You need Spotify Premium.',
        steps: ['Connect your phone to the same Wi-Fi as this TV', 'Open Spotify and play any song', 'Tap the devices icon and pick “' + s.device + '”'],
        busy: done ? 'Signed in. Loading your music…' : s.stage === 'signing-in' ? 'Signing in…' : 'Waiting for your phone…',
        trouble: s.trouble, back: exitApp
      });
      // the sign-in's answers go on for a moment after it, before Home's take over
      wizard.timer = setTimeout(done ? function () { untilAnswering(begin, false); } : watchSignIn, WIZARD_ASK);
    }).catch(function () {
      // signed in between two looks, or sonorad starts again: either way it says which at /api/state
      untilAnswering(begin, false);
    });
  }

  // After Home is asked for: the first time, lossless is offered over it.
  function greet() {
    ask('settings').then(function (s) {
      if (s.welcomed) closeWizard(); else openLossless(true);
    }).catch(closeWizard);
  }

  function openLossless(first) { openWizard('lossless', first); watchLossless(); }
  function removeLossless() {
    openWizard('remove');
    wizardPage({
      title: 'Remove lossless?', text: 'Soloist, its sign-in and the songs it keeps leave the TV. Music stops for a moment, and then plays at 320 kbps.',
      buttons: [{ label: 'Remove', run: function () { losslessDo('remove'); } }, { label: 'Keep it', run: closeWizard }], back: closeWizard
    });
  }

  function losslessDo(what) {
    clearTimeout(wizard.timer);
    ask('lossless/' + what, {}).then(losslessPage).catch(function (e) { toast(e.message, 6000); watchLossless(); });
  }
  function watchLossless() {
    clearTimeout(wizard.timer);
    ask('lossless').then(losslessPage).catch(function () {
      // starting over, to play through it or to remove it
      if (wizard.open) wizardPage({ title: wizard.goal === 'remove' ? 'Removing lossless' : 'Almost there', busy: 'Starting again…' });
      wizard.timer = setTimeout(watchLossless, WIZARD_ASK);
    });
  }
  function leaveLossless() {
    clearTimeout(wizard.timer);
    if (wizard.first) ask('settings', { welcomed: true }).catch(function () { /* offered again next time */ });
    closeWizard();
    if (view === 'settings' && category && category.about) loadAbout();
  }

  // The page for where lossless stands, `l` being sonorad's answer.
  function losslessPage(l) {
    if (!wizard.open) return;
    var cancel = { label: 'Cancel', run: function () { losslessDo('cancel'); } };
    var later = { label: wizard.first ? 'Not now' : 'Close', run: leaveLossless };
    var page;
    if (l.stage === 'removing') page = { title: 'Removing lossless', busy: 'Starting again…' };
    else if (l.stage === 'ready') page = { title: 'Almost there', busy: 'Starting again…' };
    else if (l.stage === 'runtime') page = { title: 'Getting lossless ready', busy: 'Downloading, ' + l.percent + '%', buttons: [cancel], back: cancel.run };
    else if (l.stage === 'program') page = { title: 'Getting lossless ready', busy: 'Downloading Soloist from Spotify…', buttons: [cancel], back: cancel.run };
    else if (l.stage === 'pairing') page = {
      title: 'One last pick', text: 'Soloist signs in by itself, so the TV has to be picked once more.',
      steps: ['Open Spotify on your phone', 'Tap the devices icon and pick this TV'],
      busy: 'Waiting for your phone…', buttons: [cancel], back: cancel.run
    };
    else if (wizard.goal === 'remove') { closeWizard(); toast('Lossless is removed'); if (category && category.about) loadAbout(); return; }
    else if (l.on) page = {
      title: 'Lossless is on', text: 'Songs play in lossless wherever Spotify has them. You can remove it in Settings, under Spotify.',
      buttons: [{ label: 'Start listening', run: leaveLossless }], back: leaveLossless
    };
    else if (!l.installed) page = {
      title: 'Hear it in lossless', trouble: l.trouble,
      text: 'Lossless is an add-on: Soloist, Spotify’s own player. It takes about 40 MB, and usually up to 512 MB for the songs it keeps. You need an API key from Spotify, which your phone helps you get. Without it, songs play at 320 kbps. By setting it up you accept Spotify’s terms of use.',
      buttons: [{ label: 'Set it up', run: function () { losslessDo('install'); } }, later], back: leaveLossless
    };
    else if (!l.key) page = {
      title: 'Your API key', trouble: l.trouble, qr: endpoint('lossless/qr'),
      steps: ['Scan the code with your phone, on this TV\u2019s Wi-Fi', 'Get an API key from Spotify, with the link there', 'Paste it on that page'],
      busy: 'Waiting for your key…', buttons: [later], back: leaveLossless
    };
    else page = {
      title: 'One last pick', trouble: l.trouble, text: 'Your API key is here. The TV still has to be picked in the Spotify app.',
      buttons: [{ label: 'Try again', run: function () { losslessDo('pair'); } }, later], back: leaveLossless
    };
    wizardPage(page);
    clearTimeout(wizard.timer);
    wizard.timer = setTimeout(watchLossless, WIZARD_ASK);
  }
