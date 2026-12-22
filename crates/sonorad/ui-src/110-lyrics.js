  // ---------- lyrics ----------
  var lyricsCache = {};
  var lyr = { id: null, lines: [], els: [], cur: -2, mid: -2, aimed: false, synced: false };

  // A sheet is kept only once every source had its say: with one that did not answer, or sonorad not
  // answering, the song is asked about again while it plays, and the next time it comes up.
  var LYRICS_AGAIN = [10000, 30000];
  var lyricsTimer = null;
  function loadLyrics(id, tries) {
    clearTimeout(lyricsTimer);
    if (lyricsCache[id]) { if (currentId() === id) renderLyrics(lyricsCache[id]); return; }
    function none(sheet) {
      if (currentId() !== id) return;
      renderLyrics(sheet);
      var wait = LYRICS_AGAIN[tries || 0];
      if (wait) lyricsTimer = setTimeout(function () { if (currentId() === id) loadLyrics(id, (tries || 0) + 1); }, wait);
    }
    api('lyrics?id=' + encodeURIComponent(id)).then(function (sheet) {
      if (sheet.again) { none(sheet); return; }
      lyricsCache[id] = sheet;
      if (currentId() === id) renderLyrics(sheet);
    }, function () { none({ id: id, synced: false, lines: [], plain: null }); });
  }

  // Lines as they are drawn: instrumental breaks of 6 s or more become a row of dots.
  function arrange(sheet) {
    var out = [];
    var prevEnd = 0;
    sheet.lines.forEach(function (l, i) {
      if (!l.t || !l.t.trim()) { out.push({ gap: true, s: l.s, e: sheet.lines[i + 1] ? sheet.lines[i + 1].s : l.s + 8000 }); prevEnd = l.s; return; }
      if (l.s - prevEnd >= 6000 && (i === 0 || sheet.lines[i - 1].e)) out.push({ gap: true, s: prevEnd, e: l.s });
      out.push(l);
      prevEnd = l.e || l.s;
    });
    return out;
  }

  // Fills `box` with the line's words and returns their spans, kept so the sync never queries.
  function words(box, l, into) {
    if (set.lyrics_words && l.w && l.w.length) {
      l.w.forEach(function (w) { var span = h('span', { class: 'w', text: w.t }); span.__w = w; span.__st = ''; box.appendChild(span); into.push(span); });
    } else {
      box.textContent = l.t;
    }
  }

  function renderLyrics(sheet) {
    var box = $('p-lines');
    box.innerHTML = '';
    box.className = 'lines';
    box.style.transform = '';
    lyr = { id: sheet.id, lines: [], els: [], cur: -2, mid: -2, aimed: false, synced: !!sheet.synced };
    stopAim();
    var has = (sheet.synced && sheet.lines.length) || !!sheet.plain;
    player.el.classList.toggle('no-lyrics', !has);
    applyLayout();
    $('p-lyrics').classList.toggle('can-aim', !!has && lyr.synced);
    if (!has) return;
    if (sheet.synced) {
      lyr.lines = arrange(sheet);
      lyr.lines.forEach(function (l) {
        var el = h('div', { class: 'ly' + (l.counter ? ' counter' : '') + (l.gap ? ' gap' : '') });
        if (l.gap) {
          el.appendChild(h('span', { class: 'dots' }, [h('i'), h('i'), h('i')]));
        } else {
          var main = h('div', { class: 'main' });
          el.__words = [];
          words(main, l, el.__words);
          el.appendChild(main);
          (l.bg || []).forEach(function (b) { var bg = h('div', { class: 'bgv' }); words(bg, b, el.__words); el.appendChild(bg); });
        }
        box.appendChild(el);
        lyr.els.push(el);
      });
    } else {
      box.classList.add('plain');
      sheet.plain.split('\n').forEach(function (text) { box.appendChild(h('div', { class: 'ly', text: text || ' ' })); });
    }
    box.appendChild(creditNote(sheet));
  }

  // Where the words came from, after the last verse (as in Sonora): the source, the writers when
  // named, and the service when its terms ask for it.
  function creditNote(sheet) {
    var lines = [];
    if (sheet.source) lines.push('Lyrics from ' + sheet.source);
    if (sheet.writers && sheet.writers.length) lines.push('Written by ' + sheet.writers.join(', '));
    if (sheet.credit) lines.push('Via ' + sheet.credit);
    return h('div', { class: 'ly-credit' }, lines.map(function (text) { return h('div', { text: text }); }));
  }

  function applyLayout() {
    var lone = (player.el.classList.contains('no-lyrics') || !player.lyricsOn) && !player.queueOn;
    player.el.classList.toggle('lone', lone);
  }

  function syncLyrics() {
    var box = $('p-lines');
    var plain = box.classList.contains('plain');
    if (!lyr.lines.length && !plain) return;
    // LAG is the TV's own way to its speakers; a song another device plays is heard there
    var pos = position() - (remote() ? 0 : LAG);
    if (plain) {
      var over = box.scrollHeight - 700;
      if (over > 0 && status.duration_ms) box.style.transform = 'translateY(' + (180 - over * Math.min(1, pos / status.duration_ms)) + 'px)';
      return;
    }
    var cur = -1;
    for (var i = 0; i < lyr.lines.length; i++) { if (lyr.lines[i].s <= pos) cur = i; else break; }
    var mid = aim.on ? aim.at : cur;   // the line in the middle of the screen
    if (cur !== lyr.cur || mid !== lyr.mid || aim.on !== lyr.aimed) {
      lyr.cur = cur;
      lyr.mid = mid;
      lyr.aimed = aim.on;
      lyr.els.forEach(function (el, j) {
        var d = j - cur;
        el.classList.toggle('aim', aim.on && j === mid);
        el.classList.toggle('cur', d === 0);
        el.classList.toggle('past', d < 0);
        el.classList.toggle('near', d > 0 && d <= 2);
        el.classList.toggle('far', d < -1 || d > 2);
        if (TV) { var o = aim.on ? (j === mid ? '1' : Math.abs(j - mid) <= 5 ? '.5' : '.1') : fade(d); if (el.__o !== o) { el.__o = o; el.style.opacity = o; } }
      });
      var anchor = mid < 0 ? lyr.els[0] : lyr.els[mid];
      if (anchor) box.style.transform = 'translateY(' + (440 - anchor.offsetTop) + 'px)';
    }
    var el = lyr.els[cur];
    if (!el || !el.__words) return;
    el.__words.forEach(function (span) {
      var w = span.__w;
      var st = pos >= w.e ? 'done' : pos <= w.s ? '' : 'run';
      if (st === 'run') {
        span.style.backgroundPosition = (100 - (pos - w.s) / Math.max(1, w.e - w.s) * 100).toFixed(1) + '% 0';
      } else if (st !== span.__st) {
        span.style.backgroundPosition = '';
      }
      if (st !== span.__st) { span.classList.toggle('done', st === 'done'); span.__st = st; }
    });
  }

  // ---------- the lyrics as a way through the song ----------
  // Focused, the lines stop following the song: Up and Down pick one and OK plays from it, after which
  // they follow again. The pointer clicks the line itself, its wheel picks like Up and Down.
  var aim = { on: false, at: 0 };
  var AIM_LEAD = 80;        // the song goes to this long before the line is sung, not to lose its first sound
  var AIM_IDLE = 9000;      // reading takes longer than finding a button (IDLE_AFTER)
  function canAim() {
    return player.open && lyr.synced && lyr.lines.length > 0 && !!(status && status.duration_ms) &&
      player.lyricsOn && !player.queueOn && !player.night && !player.el.classList.contains('no-lyrics');
  }

  // The sung line next to `i` towards `dir`, or `i` when there is none.
  function sungLine(i, dir) {
    for (var k = i + dir; k >= 0 && k < lyr.lines.length; k += dir) if (!lyr.lines[k].gap) return k;
    return i;
  }

  function startAim() {
    if (aim.on || !canAim()) return;
    var at = Math.max(0, lyr.cur);
    if (lyr.lines[at].gap) at = sungLine(at, 1) !== at ? sungLine(at, 1) : sungLine(at, -1);
    aim.on = true;
    aim.at = at;
    $('p-lyrics').classList.add('aiming');
  }

  function stopAim() {
    if (!aim.on) return;
    aim.on = false;
    $('p-lyrics').classList.remove('aiming');
    if (document.activeElement === $('p-lyrics')) focus($('p-toggle'), true);
  }

  function jumpTo(i) {
    if (!lyr.lines[i] || lyr.lines[i].gap) return;
    stopAim();
    seekTo(lyr.lines[i].s - AIM_LEAD);
  }

  $('p-lyrics').addEventListener('focus', startAim);
  $('p-lyrics').addEventListener('blur', stopAim);
  $('p-lyrics').addEventListener('click', function (e) {
    var line = e.target.closest ? e.target.closest('.ly') : null;
    if (line && canAim()) jumpTo(lyr.els.indexOf(line));
  });
  $('p-lyrics').addEventListener('wheel', function (e) {
    if (!canAim() || !e.deltaY) return;
    wake();
    if (!aim.on) focus($('p-lyrics'), true);
    aim.at = sungLine(aim.at, e.deltaY > 0 ? 1 : -1);
  }, { passive: true });

  // Says whether the key was one for the line picked.
  function aimKey(k, held) {
    if (k === KEY.UP || k === KEY.DOWN) aim.at = sungLine(aim.at, k === KEY.DOWN ? 1 : -1);
    else if (k === KEY.ENTER) { if (!held) jumpTo(aim.at); }
    else if (k === KEY.BACK || k === KEY.ESC || k === KEY.LEFT) stopAim();
    else return k === KEY.RIGHT;
    return true;
  }

  // On the TV the lines fade out towards the edges by opacity (a mask would cost a render pass).
  function fade(d) {
    if (d === 0) return '1';
    if (d < 0) return d === -1 ? '.3' : d === -2 ? '.22' : d === -3 ? '.12' : '.05';
    return d <= 2 ? '.46' : d <= 4 ? '.3' : d === 5 ? '.16' : '.07';
  }

  // Every frame on a desktop; about 20 times a second on the TV, where each step repaints a word.
  var lastSync = 0;
  function loop(t) {
    if (!player.open) return;
    if (status && !player.queueOn && !player.night && (!TV || !t || t - lastSync >= 48)) { lastSync = t || 0; syncLyrics(); }
    requestAnimationFrame(loop);
  }
