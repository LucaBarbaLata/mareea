  // ---------- ambient light ----------
  // Desktop: the cover in a layer with a 90 px CSS blur. TV: the same picture, blurred once in a
  // small canvas and stretched over the screen, so the GPU never runs a full-screen blur.
  var amb = { url: null, front: 'a', timer: null };
  // What the ambient shows outside the player: the focused card's or song's cover, else the open
  // page's, else what plays, else the featured item. Every change of focus or track asks this,
  // so a status update never takes the light away from what has the focus. `moved`: the focus just
  // moved, so on the TV the light waits for it to rest (AMBIENT_REST).
  function ambientFocus(moved) {
    var el = document.activeElement;
    var cover = null;
    if (el && el.classList && el.classList.contains('card') && el.__item && el.__item.cover) cover = el.__item.cover;
    else if (el && el.classList && el.classList.contains('trk') && el.__track) cover = el.__track.cover;
    else if (view === 'detail' && detail.item && detail.item.cover) cover = detail.item.cover;
    else if (view === 'genre' && genre.item && genre.item.cover) cover = genre.item.cover;
    else if (playing()) cover = status.track.cover;
    else if (offered()) cover = offered().item.cover || (featured && featured.item.cover);
    if (cover) ambient(cover, moved);
  }

  // On the TV a light that follows the focus waits for it to rest this long: each change rasters a
  // full-screen layer and crossfades two, and following every press of a walk down Home held the D-pad
  // at ~24 fps and 60 ms a press; waiting for the rest gave 31-35 fps and ~45 ms, and a song list
  // 57 fps instead of 39 (bench home-nav / list-nav, 2026-11-27). Anything else (a page opens, the
  // track changes) still lights up at once.
  var AMBIENT_REST = 600;
  function ambient(url, moved) {
    if (tune.noAmbient || !set.ambient) return;
    url = sized(url, 'small');
    if (!url || url === amb.url) return;
    clearTimeout(amb.timer);
    amb.timer = setTimeout(function () {
      amb.url = url;
      if (TV) {
        preblur(url, function (image) { if (amb.url === url) swapAmbient(image); });
        return;
      }
      var img = new Image();
      img.onload = function () { if (amb.url === url) swapAmbient(cssUrl(url)); };
      img.src = url;
    }, TV ? (moved ? AMBIENT_REST : 220) : 160);
  }

  function swapAmbient(image) {
    ambientIn = true;
    if (ambientDone) { var done = ambientDone; ambientDone = null; done(); }
    var back = amb.front === 'a' ? 'b' : 'a';
    $('amb-' + back).style.backgroundImage = image;
    $('amb-' + back).classList.add('on');
    $('amb-' + amb.front).classList.remove('on');
    amb.front = back;
  }

  // The splash waits for the first light (a little at most): blurring a cover reads the canvas back
  // from the GPU, which during the way out waited ~250 ms for it and stalled the page (trace on the
  // TV, 2026-12-16); under the splash it costs nothing anyone sees, and the light is there as the
  // black lifts.
  var ambientIn = false, ambientDone = null;
  function ambientShown(most) {
    return new Promise(function (done) {
      if (ambientIn || tune.noAmbient || !set.ambient) { done(); return; }
      ambientDone = done;
      setTimeout(done, most);
    });
  }

  // The desktop layer is 124% of the screen with the cover fitted over it; here it is 160x90 px,
  // so blur(90px) becomes blur(6px), and the screen is the 128x72 in its middle.
  var blurred = {};
  var blurredCount = 0;
  var LAYER_W = 160, LAYER_H = 90, OUT_W = 128, OUT_H = 72, SIGMA = 6;
  function preblur(url, done) {
    if (blurred[url]) { done(blurred[url]); return; }
    var img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = function () {
      var image = 'none';
      try { image = cssUrl(blurCover(img)); } catch (e) { /* a tainted canvas: no ambient */ }
      if (blurredCount++ > 80) { blurred = {}; blurredCount = 0; }
      blurred[url] = image;
      done(image);
    };
    img.onerror = function () { done('none'); };
    img.src = url;
  }

  function blurCover(img) {
    var layer = document.createElement('canvas');
    layer.width = LAYER_W; layer.height = LAYER_H;
    var g = layer.getContext('2d');
    var side = Math.max(LAYER_W, LAYER_H);
    var native = typeof g.filter === 'string';
    if (native) g.filter = 'blur(' + SIGMA + 'px) saturate(1.6) brightness(.62)';
    g.drawImage(img, (LAYER_W - side) / 2, (LAYER_H - side) / 2, side, side);
    if (!native) boxBlur(g);
    var out = document.createElement('canvas');
    out.width = OUT_W; out.height = OUT_H;
    out.getContext('2d').drawImage(layer, (LAYER_W - OUT_W) / 2, (LAYER_H - OUT_H) / 2, OUT_W, OUT_H, 0, 0, OUT_W, OUT_H);
    return out.toDataURL('image/png');
  }

  // Without canvas filters: three box passes each way approximate the gaussian, then the colour grade.
  function boxBlur(g) {
    var data = g.getImageData(0, 0, LAYER_W, LAYER_H);
    var px = data.data, w = LAYER_W, hgt = LAYER_H, r = 5, tmp = new Float32Array(px.length);
    for (var pass = 0; pass < 3; pass++) {
      run(px, tmp, w, hgt, 4, w * 4, r);
      run(tmp, px, hgt, w, w * 4, 4, r);
    }
    for (var i = 0; i < px.length; i += 4) {
      var c = grade(px[i], px[i + 1], px[i + 2]).split(',');
      px[i] = +c[0]; px[i + 1] = +c[1]; px[i + 2] = +c[2]; px[i + 3] = 255;
    }
    g.putImageData(data, 0, 0);
  }

  // One running-sum box blur along `len` pixels, `lines` times, clamped at the ends.
  function run(src, dst, len, lines, step, stride, r) {
    for (var l = 0; l < lines; l++) {
      var base = l * stride;
      for (var ch = 0; ch < 4; ch++) {
        var sum = 0;
        for (var k = -r; k <= r; k++) sum += src[base + Math.min(len - 1, Math.max(0, k)) * step + ch];
        for (var x = 0; x < len; x++) {
          dst[base + x * step + ch] = sum / (2 * r + 1);
          sum += src[base + Math.min(len - 1, x + r + 1) * step + ch] - src[base + Math.max(0, x - r) * step + ch];
        }
      }
    }
  }

  // What CSS saturate(1.6) brightness(.62) does to one colour.
  function grade(r, g, b) {
    var s = 1.6, k = 0.62;
    var R = (0.213 + 0.787 * s) * r + (0.715 - 0.715 * s) * g + (0.072 - 0.072 * s) * b;
    var G = (0.213 - 0.213 * s) * r + (0.715 + 0.285 * s) * g + (0.072 - 0.072 * s) * b;
    var B = (0.213 - 0.213 * s) * r + (0.715 - 0.715 * s) * g + (0.072 + 0.928 * s) * b;
    function c(v) { return Math.max(0, Math.min(255, Math.round(v * k))); }
    return c(R) + ',' + c(G) + ',' + c(B);
  }
