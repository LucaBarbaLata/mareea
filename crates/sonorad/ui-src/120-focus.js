  // ---------- spatial navigation (D-pad) + Magic Remote pointer ----------
  function usable(el, outsidePlayer) {
    if (!el || !el.isConnected || el.offsetParent === null || el.closest('.off') || el.closest('.hidden')) return false;
    if (wizard.open) return false;
    if (el.closest('#menu')) return menu.open;
    if (menu.open) return false;
    if (el === undo.button) return undo.on;
    var inPlayer = !!el.closest('#player');
    if (outsidePlayer) return !inPlayer;
    if (el.id === 'p-lyrics' && !canAim()) return false;
    if (inPlayer && !player.queueOn && el.closest('#p-queue')) return false;
    return player.open ? inPlayer : !inPlayer;
  }
  function focusedCard() { var a = document.activeElement; return a && a.classList.contains('card') ? a : null; }

  function focus(el, instant) {
    if (!el) return;
    el.focus({ preventScroll: true });
    var behavior = instant ? 'auto' : 'smooth';
    if (el.classList.contains('card') || el.classList.contains('trk') || el.classList.contains('set-row') || el.classList.contains('bio')) {
      el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: behavior });
      if (el.__more) el.__more();
    } else if (el.closest('#hero') || el.closest('.d-head') || el.closest('.search-box') || el.closest('.chips') || el.closest('.set-cats') || el.closest('#top')) {
      $('main').scrollTo({ top: 0, behavior: behavior });
    }
  }

  // the row the focus is in lights its heading
  var litSection = null;
  function lightSection(el) {
    var section = el && el.closest ? el.closest('.section') : null;
    if (section === litSection) return;
    if (litSection) litSection.classList.remove('lit');
    if (section) section.classList.add('lit');
    litSection = section;
  }

  document.addEventListener('focusin', function (e) {
    if (player.open) return;
    var el = e.target;
    lightSection(el);
    prefetch(el.classList && el.classList.contains('card') ? el.__item : null);
    ambientFocus(true);
  });

  function move(dir) {
    var cur = document.activeElement;
    var inPlace = cur && cur.classList && cur.classList.contains('focusable') && usable(cur);
    // the lyrics are as tall as the screen, so nothing lies below them for the geometry to find
    if (inPlace && dir === 'up' && canAim() && ((cur.id === 'p-seek' && !remote()) || cur.closest('.p-tools'))) { focus($('p-lyrics')); return; }
    // nothing is beside the button over the queue: the geometry finds the tools at the bottom of the screen
    if (inPlace && cur.id === 'q-save' && (dir === 'left' || dir === 'right')) return;
    // sideways a card or a chip leads to the others of its row, and past the last one nowhere: not up to
    // the gear, nor down to a card
    var kind = inPlace && (cur.classList.contains('card') && !cur.classList.contains('best') ? 'card' : cur.classList.contains('chip') && 'chip');
    if (kind && (dir === 'left' || dir === 'right')) {
      var row = Array.prototype.filter.call(cur.parentNode.children, function (el) { return el.classList.contains(kind) && el.offsetTop === cur.offsetTop && usable(el); });
      var beside = nearest(cur, dir, row);
      if (beside) focus(beside);
      return;
    }
    // the few places a press can reach first; every focusable element only when they hold nothing
    var near = inPlace ? nearby(cur, dir) : null;
    var best = near && near.length ? nearest(cur, dir, near) : null;
    if (!best) {
      var items = focusables(document);
      if (!inPlace || items.indexOf(cur) < 0) { focus(items[0]); return; }
      best = nearest(cur, dir, items);
    }
    // the filters of a search are entered at the one that is on
    if (best && best.closest('#search-kinds') && !cur.closest('#search-kinds')) best = $('search-kinds').querySelector('.on') || best;
    if (best) focus(best);
  }

  function focusables(root) {
    return Array.prototype.filter.call(root.querySelectorAll('.focusable'), function (el) { return usable(el); });
  }

  // Where a press from `cur` can land, so the geometry measures a handful of elements instead of
  // every card on the page (~19 ms a press on the TV's home): the next or previous song of a
  // list, the cards of the same row, the cards of the row above or below. Null: look everywhere.
  function nearby(cur, dir) {
    var vertical = dir === 'up' || dir === 'down';
    // the Library's shelves lie further left than its tab, and come before the cards under it
    if (cur.classList.contains('tab') && dir === 'down' && view === 'library') return [document.querySelector('.chip.on')];
    // what was searched for before lies further left than the middle of the box
    if (cur.id === 'search-input' && dir === 'down') return focusables($('search-kinds')).slice(0, 1).concat(focusables($('search-recent')).slice(0, 1));
    // and back up: the text in the box starts right of the first of them
    if (dir === 'up' && view === 'search' && cur.classList.contains('chip') && cur.offsetTop === cur.parentNode.firstElementChild.offsetTop) return [$('search-input')];
    // the gear is across the screen from the tabs, with whole rows nearer
    if (cur.classList.contains('tab') && dir === 'right' && !cur.nextElementSibling) return [$('gear')];
    if (cur.id === 'gear') return dir === 'left' ? [document.querySelector('.tab:last-child')] : null;
    if (cur.classList.contains('tab')) return null;
    if (cur.classList.contains('trk')) {
      if (!vertical) return null;
      var sib = dir === 'down' ? cur.nextElementSibling : cur.previousElementSibling;
      // over the queue's first song is the button that saves the queue
      if (!sib && dir === 'up' && cur.parentNode.id === 'q-list') return [$('q-save')];
      return sib && sib.classList.contains('trk') && sib.classList.contains('focusable') && usable(sib) ? [sib] : null;
    }
    if (!cur.classList.contains('card') || cur.classList.contains('best') || !vertical) return null;
    var section = cur.closest('.section');
    if (!section || cur.parentNode.classList.contains('grid')) return null;
    var next = dir === 'down' ? section.nextElementSibling : section.previousElementSibling;
    return next ? focusables(next) : null;
  }

  // The element of `items` a press towards `dir` lands on: the nearest that way, straight ahead first.
  function nearest(cur, dir, items) {
    var a = cur.getBoundingClientRect();
    // a song row is as wide as the page: leaving it downwards aims at its start, so the D-pad
    // lands on the first card under a list (an artist's most popular album)
    var ax = cur.classList.contains('trk') && dir === 'down' ? a.left + ROW_ANCHOR : a.left + a.width / 2, ay = a.top + a.height / 2;
    var best = null, bestScore = Infinity;
    items.forEach(function (el) {
      if (el === cur) return;
      var b = el.getBoundingClientRect();
      var bx = b.left + b.width / 2, by = b.top + b.height / 2;
      var primary, secondary;
      if (dir === 'right') { if (b.left < a.right - 12) return; primary = b.left - a.right; secondary = Math.abs(by - ay); }
      else if (dir === 'left') { if (b.right > a.left + 12) return; primary = a.left - b.right; secondary = Math.abs(by - ay); }
      else if (dir === 'down') { if (b.top < a.bottom - 12) return; primary = b.top - a.bottom; secondary = across(b, ax, bx); }
      else { if (b.bottom > a.top + 12) return; primary = a.top - b.bottom; secondary = across(b, ax, bx); }
      var score = Math.max(0, primary) + secondary * 2;
      if (score < bestScore) { bestScore = score; best = el; }
    });
    return best;
  }

  // Up and down: a box straight under the focus (a song row the width of the page) counts as
  // no step sideways, so it wins over a card off to the side that is a little nearer.
  function across(b, ax, bx) { return ax >= b.left && ax <= b.right ? 0 : Math.abs(bx - ax); }

  function exitApp() {
    if (window.PalmSystem && typeof window.PalmSystem.platformBack === 'function') window.PalmSystem.platformBack();
    else window.close();
  }

  document.addEventListener('keydown', function (e) {
    var k = e.keyCode;
    if (undo.on && !menu.open && !wizard.open && document.activeElement === undo.button) {
      if (k === KEY.ENTER || k === KEY.BACK || k === KEY.ESC) {
        e.preventDefault();
        if (k !== KEY.ENTER) endUndo(); else if (!e.repeat) undo.button.click();
        return;
      }
      endUndo();
    }
    var dirs = {}; dirs[KEY.LEFT] = 'left'; dirs[KEY.RIGHT] = 'right'; dirs[KEY.UP] = 'up'; dirs[KEY.DOWN] = 'down';
    var media = k === KEY.PLAY || k === KEY.PAUSE || k === KEY.STOP || k === KEY.FF || k === KEY.RW;
    var active = document.activeElement;
    var typing = active && active.tagName === 'INPUT';

    if (wizard.open) { wizardKey(e, k); return; }
    if (menu.open) { menuKey(e, k); return; }
    if (carry.on && carryKey(e, k)) return;

    if (player.open && aim.on && aimKey(k, e.repeat)) { e.preventDefault(); wake(); return; }
    if (player.open) {
      if (k === KEY.BACK || k === KEY.ESC) {
        e.preventDefault();
        if (player.queueOn) { setQueue(false); focus($('p-queue-btn')); }
        else if (player.night) { setNight(false, true); focus($('p-toggle')); }
        else closePlayer();
        return;
      }
      var asleep = !player.el.classList.contains('active');
      wake();
      if (asleep && !media) {
        // the first press only brings the controls back
        e.preventDefault();
        if (!active || !active.closest('#player')) focus($('p-toggle'));
        return;
      }
      if ((k === KEY.LEFT || k === KEY.RIGHT) && active && active.classList.contains('slider')) {
        e.preventDefault(); nudge(active, k === KEY.RIGHT ? 1 : -1, e.repeat); return;
      }
    }

    if (typing && active.id === 'd-find-text' && k === KEY.ENTER) { e.preventDefault(); active.blur(); focus($('d-list').querySelector('.trk') || active); return; }
    if (view === 'detail' && !player.open && detail.find !== null && (k === KEY.BACK || k === KEY.ESC)) { e.preventDefault(); closeFind(); return; }
    if (typing) {
      if (k === KEY.LEFT || k === KEY.RIGHT) return;            // the caret moves
      if (k === KEY.ENTER) { e.preventDefault(); if (active.value.trim()) { active.blur(); searchNow(active.value.trim()); } return; }
      if (k === KEY.BACK || k === KEY.ESC) { e.preventDefault(); active.blur(); focus(activeTab()); return; }
    }

    if (view === 'settings' && !player.open && settingsKey(active, k)) { e.preventDefault(); return; }
    if (dirs[k]) { e.preventDefault(); move(dirs[k]); return; }
    if (k === KEY.ENTER) {
      // a held OK is one press: its repeats would press whatever has the focus by then
      if (e.repeat) { e.preventDefault(); return; }
      // on a song or a card OK acts when it is let go: held, it opens its menu instead
      if (active && (songOf(active) || itemOf(active))) { e.preventDefault(); if (hold.el !== active) holdStart(active, false); return; }
      if (active && active.classList.contains('focusable') && !active.classList.contains('slider')) { e.preventDefault(); active.click(); }
      return;
    }
    if (media) {
      e.preventDefault();
      if (e.repeat) return;
      var fc = focusedCard();
      if ((k === KEY.PLAY) && fc && fc.__item && !player.open) { playItem(fc.__item); return; }
      if (k === KEY.FF) post('next');
      else if (k === KEY.RW) post('prev');
      else if (k === KEY.STOP) { if (running()) post('pause'); }
      else post('toggle');
      return;
    }
    if (k === KEY.BACK || k === KEY.ESC) {
      e.preventDefault();
      if (back()) return;
      if (view !== 'home') { show('home', false); focus($('hero-play')); return; }
      if ($('main').scrollTop > 0) { focus($('hero-play')); return; }
      if (IN_APP) exitApp();
    }
  });

  document.addEventListener('keyup', function (e) {
    if (e.keyCode !== KEY.ENTER) return;
    menu.armed = true;
    if (!hold.el || hold.mouse) return;
    var el = hold.el, pending = !!hold.timer;
    holdCancel();
    if (pending) el.click();
  });

  // the pointer's button held on one opens its menu too; the click that ends that press is not a pick
  document.addEventListener('mousedown', function (e) {
    if (e.button !== 0 || menu.open || carry.on) return;
    var el = e.target.closest ? e.target.closest('.trk, .card') : null;
    if (el && (songOf(el) || itemOf(el))) holdStart(el, true);
  }, true);
  document.addEventListener('mouseup', function () {
    if (hold.mouse && hold.timer) holdCancel();
    // the click this press brings (if any) comes in this same task; nothing later is swallowed
    if (hold.swallow) setTimeout(function () { hold.swallow = false; }, 0);
  }, true);
  document.addEventListener('click', function (e) {
    if (!hold.swallow) return;
    hold.swallow = false;
    e.stopPropagation();
    e.preventDefault();
  }, true);

  document.addEventListener('mousemove', function () { if (player.open) wake(); });
  document.addEventListener('mouseover', function (e) {
    var el = e.target.closest ? e.target.closest('.focusable') : null;
    // not the lyrics: they would stop and turn to the line picked just as the pointer reaches for one
    if (el && !carry.on && el !== document.activeElement && usable(el) && el.tagName !== 'INPUT' && el.id !== 'p-lyrics') el.focus({ preventScroll: true });
  });
