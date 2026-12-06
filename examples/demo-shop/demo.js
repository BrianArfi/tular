/* Demo shop glue (MIT). Reads the public key from ?key=, ?promo=, ?token= or localStorage, then loads the Tular widget. */
(function () {
  "use strict";
  var q = new URLSearchParams(location.search);
  var saved = {};
  try { saved = JSON.parse(localStorage.getItem("tular_demo") || "{}"); } catch (e) { saved = {}; }

  var key = q.get("key") || saved.key || "";
  var promo = q.get("promo") || saved.promo || "";
  var token = q.get("token") || saved.token || "";
  // Same origin when served by Tular at /demo, hosted Tular otherwise.
  var api = q.get("api") || (location.protocol.indexOf("http") === 0 && location.pathname.indexOf("/demo") === 0 ? "" : "https://tular.brianarfi.com");

  function persist() {
    try { localStorage.setItem("tular_demo", JSON.stringify({ key: key, promo: promo, token: token })); } catch (e) { /* ignore */ }
  }
  function byId(id) { return document.getElementById(id); }

  function loadWidget() {
    if (!key) return;
    var s = document.createElement("script");
    s.src = api + "/w.js";
    s.setAttribute("data-key", key);
    document.head.appendChild(s);
  }

  var slots = byId("slots");
  if (slots) {
    if (promo) slots.setAttribute("data-tular-slots", promo);
    else slots.parentNode.hidden = true;
  }

  var setup = byId("setup");
  if (setup) {
    byId("key").value = key;
    byId("promo").value = promo;
    byId("save").addEventListener("click", function () {
      key = byId("key").value.trim();
      promo = byId("promo").value.trim();
      persist();
      location.href = location.pathname;
    });
    if (key) setup.hidden = true;
  }

  var buy = byId("buy");
  if (buy) {
    document.addEventListener("tular:quote", function (e) {
      var total = e.detail && e.detail.formatted_total;
      var note = byId("price-note");
      if (note && total) note.textContent = "Total kamu: " + total;
    });
  }

  var share = byId("share");
  if (share) {
    var noToken = byId("no-token");
    if (token) { share.setAttribute("data-token", token); share.setAttribute("data-tular-share", ""); }
    else { share.hidden = true; noToken.hidden = false; }
    var loadBtn = byId("load-token");
    if (loadBtn) {
      loadBtn.addEventListener("click", function () {
        token = byId("token").value.trim();
        if (!token) return;
        persist();
        location.reload();
      });
    }
    if (!key) {
      noToken.hidden = false;
      noToken.insertAdjacentHTML("afterbegin", '<p class="note">Isi public key dulu di halaman produk.</p>');
    }
  }

  var cb = byId("codebox");
  if (cb && !key) cb.textContent = "Isi public key di bawah buat mengaktifkan kotak kode.";
  loadWidget();
})();
