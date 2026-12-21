// Applies the saved theme before first paint. Plain JavaScript, no build step.
(function () {
  var t = null;
  try { t = localStorage.getItem("ob-theme"); } catch (e) {}
  if (t) document.documentElement.setAttribute("data-theme", t);
  document.documentElement.className += " js";
})();
