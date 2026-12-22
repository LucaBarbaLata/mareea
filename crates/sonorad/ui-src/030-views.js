  // ---------- views and the Back stack ----------
  var view = 'home';
  function activeTab() { return document.querySelector('.tab.active'); }
  var stack = [];   // views to go back to: { view, scroll, focus }

  function show(name, push) {
    var from = view;
    carryStop();
    if (push && view !== name) stack.push({ view: view, scroll: $('main').scrollTop, focus: document.activeElement });
    if (!push) stack = [];
    view = name;
    // a view shown again starts its entrance animation by itself (display: none → shown restarts CSS
    // animations); replaying the class forced a layout of the page first, ~50 ms on the TV
    each(document.querySelectorAll('.view'), function (v) {
      v.classList.toggle('hidden', v.id !== 'view-' + name);
    });
    var tab = name === 'detail' || name === 'genre' ? rootOf() : name;
    var at = -1;
    each(document.querySelectorAll('.tab'), function (b, i) {
      var on = b.getAttribute('data-view') === tab;
      b.classList.toggle('active', on);
      if (on) at = i;
    });
    $('tabs').setAttribute('data-at', at);
    $('gear').classList.toggle('on', name === 'settings');
    $('main').scrollTop = 0;
    updateDock();
    if (name === 'library') loadLibrary();
    if (name === 'search') { loadGenres(); drawRecent(); }
    // coming back home, the rows rise in again: by themselves, as the view was display: none
  }

  function rootOf() {
    for (var i = stack.length - 1; i >= 0; i--) if (stack[i].view !== 'detail' && stack[i].view !== 'genre') return stack[i].view;
    return 'home';
  }

  function back() {
    var prev = stack.pop();
    if (!prev) return false;
    if (prev.view === 'detail' && prev.item && view === 'detail') { openItem(prev.item, { back: prev }); return true; }
    if (prev.view === 'genre' && prev.genre && view === 'genre') { openGenre(prev.genre, { back: prev }); return true; }
    var keep = stack;
    show(prev.view, false);
    stack = keep;
    $('main').scrollTop = prev.scroll;
    var el = refound(prev.focus);
    if (el && usable(el)) focus(el, true);
    else focusFirst();
    return true;
  }

  // `el`, or what stands for it now when its page was drawn again meanwhile (a list that changed).
  function refound(el) {
    if (!el || el.isConnected) return el;
    var key = focusKey(el), found = null;
    each($('view-' + view).querySelectorAll('.focusable'), function (x) { if (!found && focusKey(x) === key) found = x; });
    return found;
  }

  function focusFirst() {
    var first = {
      home: $('hero-play'),
      search: $('search-input'),
      library: document.querySelector('#' + shelfOn + ' .card') || document.querySelector('.chip.on'),
      detail: $('d-play'),
      genre: document.querySelector('#g-sections .card'),
      settings: document.querySelector('.set-cat.on')
    }[view];
    focus(first || activeTab());
  }

  each(document.querySelectorAll('.tab'), function (b) {
    b.addEventListener('click', function () {
      show(b.getAttribute('data-view'), false);
      if (b.getAttribute('data-view') === 'search') focus($('search-input'));
    });
  });
