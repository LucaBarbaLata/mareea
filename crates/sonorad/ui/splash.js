// Puts the splash's bars and logo (splash.css) at the point of their loop the wall clock says, so
// they go on without a jump when the loader hands over to sonorad's page, which draws the same
// splash. Runs right after the splash's markup, before the first paint. Chromium 79.
(function () {
  var now = Date.now();
  function phase(el, period, offset) { el.style.animationDelay = -((now + offset) % period) + 'ms'; }
  var bars = document.querySelectorAll('.splash-eq i');
  for (var i = 0; i < bars.length; i++) phase(bars[i], 1100, i * 260);
  var logo = document.querySelector('.splash-logo');
  if (logo) phase(logo, 2400, 0);
})();
