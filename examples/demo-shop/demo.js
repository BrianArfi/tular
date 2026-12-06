/* Demo shop glue (MIT).
 *
 * Two modes:
 *  - live: the Tular server that serves /demo fills in the public key, the promo id and the
 *    checkout flag (data-demo-* on <body>), so everything works out of the box and the form
 *    posts to /demo/checkout.
 *  - static: placeholders stay as %%...%% (or empty). Then the key comes from ?key=, ?promo=,
 *    ?token= or localStorage, and the page shows a paste box. Fine for opening from a file.
 */
(function () {
  "use strict";
  var q = new URLSearchParams(location.search);
  var saved = {};
  try { saved = JSON.parse(localStorage.getItem("tular_demo") || "{}"); } catch (e) { saved = {}; }

  // A value the server did not substitute still looks like %%NAME%%: treat it as unset.
  function val(v) { return v && v.indexOf("%%") !== 0 ? v : ""; }
  function byId(id) { return document.getElementById(id); }
  var body = document.body;
  // The English pages (/en/demo) carry <html lang="en">; everything else is Indonesian.
  var EN = (document.documentElement.getAttribute("lang") || "id").toLowerCase().indexOf("en") === 0;
  var TXT = EN
    ? { total: "Your total: ", needKey: "Fill in the public key first on the product page.", noKey: "Enter a public key below to turn on the code box." }
    : { total: "Total kamu: ", needKey: "Isi public key dulu di halaman produk.", noKey: "Isi public key di bawah buat mengaktifkan kotak kode." };

  var liveKey = val(body.getAttribute("data-demo-key"));
  var livePromo = val(body.getAttribute("data-demo-promo"));
  var live = val(body.getAttribute("data-demo-checkout")) === "1";

  var key = liveKey || q.get("key") || saved.key || "";
  var promo = livePromo || q.get("promo") || saved.promo || "";
  var token = q.get("token") || q.get("t") || (live ? "" : saved.token) || "";
  // Same origin when served by Tular at /demo, hosted Tular otherwise.
  var api = q.get("api") || (location.protocol.indexOf("http") === 0 && /^\/(en\/)?demo(\/|$)/.test(location.pathname) ? "" : "https://tular.brianarfi.com");

  function persist() {
    try { localStorage.setItem("tular_demo", JSON.stringify({ key: key, promo: promo, token: token })); } catch (e) { /* ignore */ }
  }

  function loadWidget() {
    if (!key) return;
    var s = document.createElement("script");
    s.src = api + "/w.js";
    s.setAttribute("data-key", key);
    // The demo site is Indonesian; the English demo asks the widget for English texts.
    if (EN) s.setAttribute("data-lang", "en");
    document.head.appendChild(s);
  }

  var slots = byId("slots");
  if (slots) {
    if (promo) slots.setAttribute("data-tular-slots", promo);
    else slots.parentNode.hidden = true;
  }

  // Live mode swaps the simulated link for a real form; the paste box only shows without a key.
  var modes = document.querySelectorAll("[data-mode]");
  for (var i = 0; i < modes.length; i++) {
    var want = modes[i].getAttribute("data-mode");
    modes[i].hidden = (want === "live") !== live;
  }

  var setup = byId("setup");
  if (setup) {
    if (!live && !liveKey) {
      byId("key").value = key;
      byId("promo").value = promo;
      byId("save").addEventListener("click", function () {
        key = byId("key").value.trim();
        promo = byId("promo").value.trim();
        persist();
        location.href = location.pathname;
      });
      setup.hidden = !!key;
    } else {
      setup.hidden = true;
    }
  }

  document.addEventListener("tular:quote", function (e) {
    var total = e.detail && e.detail.formatted_total;
    var note = byId("price-note");
    if (note && total) note.textContent = TXT.total + total;
  });

  var form = byId("checkout");
  if (form && live) {
    form.addEventListener("submit", function () {
      var T = window.Tular;
      var ref = "";
      var code = "";
      try { ref = (T && T.getRef && T.getRef()) || ""; } catch (e) { ref = ""; }
      try { code = (T && T.getCode && T.getCode()) || ""; } catch (e) { code = ""; }
      byId("ref-field").value = ref;
      byId("code-field").value = code;
    });
  }

  var thanks = document.querySelector("[data-page='thanks']");
  if (thanks) {
    var served = val(thanks.getAttribute("data-token"));
    if (served) token = served;
    var portal = val(thanks.getAttribute("data-portal")) || q.get("p") || "";
    // Only our own portal path, never an arbitrary URL.
    if (/^\/a\/[A-Za-z0-9_-]+$/.test(portal)) {
      var link = byId("portal-link");
      link.setAttribute("href", portal);
      byId("portal-box").hidden = false;
    }
  }

  var share = byId("share");
  if (share) {
    var noToken = byId("no-token");
    // Server-filled pages already carry both attributes; this covers the static fallback.
    if (token) { share.setAttribute("data-token", token); share.setAttribute("data-tular-share", ""); }
    else { share.hidden = true; noToken.hidden = false; }
    // Live mode never asks for a pasted token: the card renders from ?t= alone.
    if (live) noToken.hidden = true;
    var loadBtn = byId("load-token");
    if (loadBtn) {
      loadBtn.addEventListener("click", function () {
        token = byId("token").value.trim();
        if (!token) return;
        persist();
        location.reload();
      });
    }
    if (!key && !live) {
      noToken.hidden = false;
      var hint = document.createElement("p");
      hint.className = "note";
      hint.textContent = TXT.needKey;
      noToken.insertBefore(hint, noToken.firstChild);
    }
  }

  var cb = byId("codebox");
  if (cb && !key) cb.textContent = TXT.noKey;
  loadWidget();
})();
