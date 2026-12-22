  // ---------- home ----------
  var homeLoaded = false, homeShownOnce = false, homeDrawn = '';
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

  function windowedRow(section) {
    var el = h('div', { class: 'section windowed' }, [h('h2', { text: section.title }), h('div', { class: 'row' })]);
    el.__items = section.items;
    return el;
  }
  function drawRows(box, sections) {
    sections.forEach(function (section, i) {
      var el = windowedRow(section);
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

  // Home is drawn from what sonorad kept of the last run, and read again meanwhile. What changed comes
  // in here once nobody has pressed anything for HOME_REST, or at once where nobody sees it: under the
  // splash, or with another page or the player on screen.
  var HOME_REST = 1200;
  var homeNews = null, homeNewsTimer = null, homeNewsEarly = false;
  function homeChanged() {
    if (!homeLoaded) { homeNewsEarly = true; return; }   // loadHome looks again once it has drawn
    api('home').then(function (sections) {
      homeNews = sections;
      renewWhenResting();
    }).catch(function () { /* the rows on screen stay */ });
  }
  function renewWhenResting() {
    clearTimeout(homeNewsTimer);
    if (!homeNews) return;
    var seen = view === 'home' && !player.open && !splashOn && !document.hidden;
    var rest = seen ? HOME_REST - (Date.now() - lastInput) : 0;
    if (seen && menu.open) rest = Math.max(rest, HOME_REST);
    if (rest > 0) { homeNewsTimer = setTimeout(renewWhenResting, rest); return; }
    var sections = homeNews;
    homeNews = null;
    if (JSON.stringify(sections) === homeDrawn) return;
    homeDrawn = JSON.stringify(sections);
    renewRows($('sections'), sections);
  }

  // Puts `sections` in place of the rows drawn. A row that is the same stays, one that changed gets its
  // new cards, and the row in use (it has the focus, or gets it back once what is over Home closes) is
  // left alone and stays where it is on the screen, so nothing moves away from under the listener.
  function renewRows(box, sections) {
    var rows = Array.prototype.slice.call(box.querySelectorAll('.section.windowed'));
    var used = [document.activeElement, menu.open && menu.from, player.open && player.returnFocus]
      .concat(stack.map(function (s) { return s.focus; }))
      .filter(function (el) { return el && box.contains(el); })
      .map(function (el) { return el.closest('.section'); });
    var anchor = view === 'home' && used[0] || null, top = anchor ? anchor.offsetTop : 0;
    var changed = 0;
    var next = sections.map(function (section) {
      var row = rows.filter(function (row) { return row.querySelector('h2').textContent === section.title; })[0];
      if (!row) { changed++; return windowedRow(section); }
      rows.splice(rows.indexOf(row), 1);
      if (used.indexOf(row) < 0 && JSON.stringify(row.__items) !== JSON.stringify(section.items)) {
        changed++;
        renewRow(row, section.items);
      }
      return row;
    });
    rows.forEach(function (row) {
      // one in use that is no longer on Home stays until the next start
      if (used.indexOf(row) >= 0) { next.splice(Math.min(Array.prototype.indexOf.call(box.children, row), next.length), 0, row); return; }
      changed++;
      if (rowWindow) rowWindow.unobserve(row);
      box.removeChild(row);
    });
    if (!splashOn) box.classList.remove('reveal');   // rows that come now are simply there
    // the others are put around the row in use: moved itself, it would lose the focus
    var from = anchor ? next.indexOf(anchor) : -1, beside = anchor;
    next.slice(0, Math.max(from, 0)).reverse().forEach(function (row) {
      if (row.nextSibling !== beside) box.insertBefore(row, beside);
      beside = row;
    });
    beside = anchor;
    next.slice(from + 1).forEach(function (row) {
      var place = beside ? beside.nextSibling : box.firstChild;
      if (place !== row) box.insertBefore(row, place);
      beside = row;
    });
    next.forEach(function (row, i) {
      if (i < HOME_FIRST || !rowWindow) buildRow(row);
      if (rowWindow) rowWindow.observe(row);
    });
    if (anchor && anchor.offsetTop !== top) $('main').scrollTop += anchor.offsetTop - top;
    report('ui: home changed since the last run, ' + changed + ' of ' + next.length + ' rows drawn again');
  }
  // the cards that stay are kept, with their covers
  function renewRow(section, items) {
    section.__items = items;
    if (!section.__built) return;
    var r = section.querySelector('.row'), old = {};
    each(r.children, function (el) { old[JSON.stringify(el.__item)] = el; });
    var cards = items.map(function (item) {
      var key = JSON.stringify(item), el = old[key];
      delete old[key];
      if (!el) { el = card(item, 'row'); el.__paint(); }
      return el;
    });
    r.innerHTML = '';
    cards.forEach(function (el) { r.appendChild(el); });
  }

  // Rows about to be dropped stop being watched, like cards (the observers would keep them alive).
  function forgetRows(box) {
    each(box.querySelectorAll('.section'), function (section) {
      if (lazyRows) lazyRows.unobserve(section);
      if (rowWindow) rowWindow.unobserve(section);
    });
    forgetCards(box);
  }

  // Does `what` after `ms`, or once the keys rest for a moment, so it does not hold up a walk over Home:
  // at the latest REST_LATEST after that.
  var REST = 700, REST_LATEST = 8000;
  function whenResting(what, ms) {
    var from = Date.now() + ms;
    setTimeout(function look() {
      var busy = REST - (Date.now() - lastInput);
      if (busy > 0 && Date.now() - from < REST_LATEST) { setTimeout(look, busy); return; }
      what();
    }, ms);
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
      homeDrawn = JSON.stringify(sections);
      if (homeNewsEarly) { homeNewsEarly = false; homeChanged(); }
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
      // the library and the genres are drawn while Home is looked at, so their tabs open at once
      whenResting(loadLibrary, 3000);
      whenResting(loadGenres, 4500);
      if (!document.activeElement || document.activeElement === document.body) focus($('hero-play'));
    }).catch(function (e) {
      // with sonorad away, its coming back asks (online())
      if (!reachable) { $('sections').innerHTML = ''; return; }
      var button = failed($('sections'), 'Home', e, loadHome);
      if (focusLost()) focus(button);
      homeTimer = setTimeout(function () { if (!homeLoaded) loadHome(); }, HOME_AGAIN[Math.min(homeTries++, HOME_AGAIN.length - 1)]);
    });
  }
