// Theme button, copy buttons and docs search. Plain JavaScript, no build step.
(function () {
  var order = [null, "phosphor", "daylight", "contrast"];
  var names = { auto: "auto", phosphor: "Phosphor", daylight: "Daylight", contrast: "High contrast" };
  var btn = document.getElementById("theme");
  function label() {
    var t = document.documentElement.getAttribute("data-theme") || "auto";
    if (btn) btn.textContent = "Theme: " + names[t];
  }
  if (btn) {
    btn.addEventListener("click", function () {
      var cur = document.documentElement.getAttribute("data-theme");
      var next = order[(order.indexOf(cur) + 1) % order.length];
      if (next) document.documentElement.setAttribute("data-theme", next);
      else document.documentElement.removeAttribute("data-theme");
      try { if (next) localStorage.setItem("ob-theme", next); else localStorage.removeItem("ob-theme"); } catch (e) {}
      label();
    });
    label();
  }

  document.querySelectorAll("pre:not(.layout)").forEach(function (pre) {
    var b = document.createElement("button");
    b.type = "button"; b.className = "ctl copy"; b.textContent = "Copy";
    b.addEventListener("click", function () {
      var code = pre.querySelector("code");
      navigator.clipboard.writeText((code || pre).innerText).then(function () {
        b.textContent = "Copied"; setTimeout(function () { b.textContent = "Copy"; }, 1500);
      });
    });
    pre.appendChild(b);
  });

  var q = document.getElementById("q"), out = document.getElementById("results");
  if (q && out && window.elasticlunr && window.searchIndex) {
    var idx = elasticlunr.Index.load(window.searchIndex);
    q.addEventListener("input", function () {
      out.textContent = "";
      if (q.value.length < 2) return;
      idx.search(q.value, { expand: true }).slice(0, 8).forEach(function (r) {
        var li = document.createElement("li"), a = document.createElement("a");
        a.href = r.ref; a.textContent = r.doc.title || r.ref;
        li.appendChild(a); out.appendChild(li);
      });
    });
    document.addEventListener("keydown", function (e) {
      var tag = (e.target.tagName || "").toLowerCase();
      if (e.key === "/" && tag !== "input" && tag !== "textarea") { e.preventDefault(); q.focus(); }
      if (e.key === "Escape") { out.textContent = ""; q.blur(); }
    });
  }
})();
