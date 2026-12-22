  // ---------- home ----------
  var homeLoaded = false, homeShownOnce = false;
  var HOME_FIRST = 3;   // rows whose cards are built at once; the others as they near the screen
  function skeleton(box) {
    forgetRows(box);
    box.innerHTML = '';
    for (var s = 0; s < 2; s++) box.appendChild(ghostCards(7));
  }

  // Home's and a genre page's rows, windowed like long song lists: every heading is there at once, but
  // only a row near the screen holds its cards (the first HOME_FIRST at once, the others when they come
  // within ROW_WINDOW of it); one further away is emptied to its fixed height and drops its layer, so
  // the TV keeps ~6 of Home's 16 rows of covers instead of all of them. A row keeps its sideways scroll.
  var ROW_WINDOW = '800px 0px';
  var rowWindow = 'IntersectionObserver' in window ? new IntersectionObserver(function (entries) {
    entries.forEach(function (e) {
      if (e.isIntersecting) buildRow(e.target);
      // a page that is hidden reports every row away: they stay, so Back finds the focused card again
      else if (e.boundingClientRect.height) dropRow(e.target);
    });
  }, { root: $('main'), rootMargin: ROW_WINDOW }) : null;

  function drawRows(box, sections) {
    sections.forEach(function (section, i) {
      var r = h('div', { class: 'row' });
      var el = h('div', { class: 'section windowed' }, [h('h2', { text: section.title }), r]);
      el.__items = section.items;
      box.appendChild(el);
      if (i < HOME_FIRST || !rowWindow) buildRow(el);
      if (rowWindow) rowWindow.observe(el);
    });
  }

  function buildRow(section) {
    if (section.__built) return;
    section.__built = true;
    var r = section.querySelector('.row');
    section.__items.forEach(function (item) {
      var c = card(item, 'row');
      r.appendChild(c);
      c.__paint();
    });
    r.classList.add('built');
    if (section.__left) r.scrollLeft = section.__left;
  }

  function dropRow(section) {
    if (!section.__built || section.contains(document.activeElement)) return;
    var r = section.querySelector('.row');
    section.__left = r.scrollLeft;
    section.__built = false;
    r.classList.remove('built');
    r.innerHTML = '';
  }

  // The card of a windowed page that `key` (focusKey) names, its row built first if it was emptied.
  function rowCard(box, key) {
    var found = null;
    if (!key) return null;
    each(box.querySelectorAll('.section.windowed'), function (section) {
      if (found || !section.__items) return;
      var has = section.__items.some(function (item) { return 'card:' + item.kind + ':' + item.id === key; });
      if (!has) return;
      buildRow(section);
      each(section.querySelectorAll('.card'), function (el) { if (!found && focusKey(el) === key) found = el; });
    });
    return found;
  }

  // Rows about to be dropped stop being watched, like cards (the observers would keep them alive).
  function forgetRows(box) {
    each(box.querySelectorAll('.section'), function (section) {
      if (lazyRows) lazyRows.unobserve(section);
      if (rowWindow) rowWindow.unobserve(section);
    });
    forgetCards(box);
  }

  var homeAskedAt = -1;
  // Home that did not load is asked for again by itself, less and less often.
  var HOME_AGAIN = [3000, 6000, 12000, 30000];
  var homeTries = 0, homeTimer = null;
  function loadHome() {
    clearTimeout(homeTimer);
    if (homeAskedAt < 0 && window.performance && performance.timing) homeAskedAt = Date.now() - performance.timing.navigationStart;
    skeleton($('sections'));
    var asked = Date.now();
    return api('home').then(function (sections) {
      var data = Date.now() - asked;
      homeLoaded = true;
      homeTries = 0;
      var box = $('sections');
      box.innerHTML = '';
      // new rows rise in by themselves under .reveal (replaying the class forced a layout)
      box.classList.add('reveal');
      sections.forEach(function (section) {
        if (!featured && section.items.length) featured = { item: section.items[0], section: section.title };
      });
      drawRows(box, sections);
      var built = Date.now() - asked - data;
      renderHero(!playing());
      if (!homeShownOnce) {
        homeShownOnce = true;
        homeDrawnAt = Date.now();
        splashReady();
        var pt = window.performance && performance.timing;
        var drawn = pt ? Date.now() - pt.navigationStart : -1;
        afterFrame(function () {
          if (!pt) return;
          var fonts = document.fonts && document.fonts.status;
          // where the home request's time went, and what else the page asked for before it
          var all = performance.getEntriesByType ? performance.getEntriesByType('resource') : [];
          var homeAsk = all.filter(function (e) { return /\/api\/home$/.test(e.name); })[0];
          var before = homeAsk ? all.filter(function (e) { return e.startTime <= homeAsk.startTime; }) : [];
          var net = homeAsk ? ' [home request: waited for a connection ' + Math.round(homeAsk.requestStart - homeAsk.startTime) + ', server ' + Math.round(homeAsk.responseStart - homeAsk.requestStart) +
            ', body ' + Math.round(homeAsk.responseEnd - homeAsk.responseStart) + ' ms, in at ' + Math.round(homeAsk.responseEnd) + ' ms, after ' + before.length + ' files]' : '';
          report('ui: started, home on screen ' + (Date.now() - pt.navigationStart) + ' ms after the page was asked for: html ' + (pt.responseEnd - pt.navigationStart) +
            ', dom ready ' + (pt.domContentLoadedEventEnd - pt.navigationStart) + ', home asked ' + homeAskedAt + ' (data ' + data + ', rows ' + built + '), home drawn ' + drawn + ' ms, fonts ' + fonts + net);
        });
      }
      // the library and the genres are read while Home is looked at, so their tabs open at once
      setTimeout(function () { loadLibrary(); }, 1500);
      setTimeout(function () { loadGenres(); }, 2500);
      if (!document.activeElement || document.activeElement === document.body) focus($('hero-play'));
    }).catch(function (e) {
      // with sonorad away, its coming back asks (online())
      if (!reachable) { $('sections').innerHTML = ''; return; }
      var button = failed($('sections'), 'Home', e, loadHome);
      if (focusLost()) focus(button);
      homeTimer = setTimeout(function () { if (!homeLoaded) loadHome(); }, HOME_AGAIN[Math.min(homeTries++, HOME_AGAIN.length - 1)]);
    });
  }
