/*! Tular widget (MIT). https://github.com/BrianArfi/tular
 *  <script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
 *  Vanilla ES2020, no dependencies, Shadow DOM for its own UI. */
(function () {
  "use strict";
  if (window.Tular && window.Tular.ready) return;

  var script = document.currentScript || document.querySelector('script[data-key][src*="w.js"]');
  if (!script) return;
  var KEY = script.getAttribute("data-key") || "";
  var ORIGIN = new URL(script.src || location.href, location.href).origin;
  var REF_KEY = "tular_ref";
  var FORCED_LANG = (script.getAttribute("data-lang") || "").toLowerCase().slice(0, 2);

  /* Built-in texts. The language is the site language from /v1/config (id or en);
     data-lang on the script tag overrides it. */
  var STR = {
    id: {
      available: "Tersedia", soldOut: "Slot habis", slots: "Sisa {remaining} dari {total}",
      placeholder: "Punya kode promo?", codeLabel: "Kode promo", apply: "Pakai",
      needData: "Kotak kode butuh data-sku atau data-subtotal.", total: "Total",
      tooMany: "Kebanyakan coba. Tunggu sebentar ya.", quoteFail: "Gagal ngitung harga. Coba lagi.",
      badCode: "Kode gak bisa dipakai.",
      preparing: "Menyiapkan kartu ajak teman...", copy: "Salin", copied: "Tersalin",
      friend: "Teman kamu dapat diskon {v}.", commission: "Kamu dapat komisi {v} tiap ada yang beli.",
      shareFail: "Kartu ajak teman gak bisa dimuat.",
      reasons: {
        not_found: "Kode ini gak ketemu.",
        inactive: "Kode ini sudah gak aktif.",
        not_started: "Promo ini belum mulai.",
        expired: "Promo ini sudah berakhir.",
        slots_full: "Slot promo ini sudah habis.",
        min_subtotal: "Belanjaan belum cukup buat kode ini.",
        per_customer_limit: "Kode ini sudah pernah kamu pakai.",
        max_uses: "Kode ini sudah habis dipakai.",
        self_referral: "Kode sendiri gak bisa dipakai.",
        scope_mismatch: "Kode ini gak berlaku buat produk ini.",
        not_stackable: "Kode ini gak bisa digabung dengan diskon lain.",
        program_inactive: "Program ajak teman sedang berhenti.",
      },
    },
    en: {
      available: "Available", soldOut: "Sold out", slots: "{remaining} of {total} left",
      placeholder: "Have a promo code?", codeLabel: "Promo code", apply: "Apply",
      needData: "The code box needs data-sku or data-subtotal.", total: "Total",
      tooMany: "Too many tries. Please wait a moment.", quoteFail: "Could not work out the price. Please try again.",
      badCode: "This code cannot be used.",
      preparing: "Getting your share card ready...", copy: "Copy", copied: "Copied",
      friend: "Your friends get {v} off.", commission: "You earn {v} commission on every purchase.",
      shareFail: "The share card could not be loaded.",
      reasons: {
        not_found: "We could not find this code.",
        inactive: "This code is no longer active.",
        not_started: "This promo has not started yet.",
        expired: "This promo has ended.",
        slots_full: "This promo has no slots left.",
        min_subtotal: "Your order is too small for this code.",
        per_customer_limit: "You have already used this code.",
        max_uses: "This code has been used up.",
        self_referral: "You cannot use your own code.",
        scope_mismatch: "This code does not apply to this product.",
        not_stackable: "This code cannot be combined with another discount.",
        program_inactive: "The referral program is paused right now.",
      },
    },
  };
  function lang() {
    var l = FORCED_LANG || (config && config.locale) || "id";
    return STR[l] ? l : "id";
  }
  function T() { return STR[lang()]; }

  var handlers = {};
  var config = null;
  var appliedCode = "";
  var seen = new WeakSet();

  function emit(name, detail) {
    (handlers[name] || []).slice().forEach(function (fn) {
      try { fn(detail); } catch (e) { /* a listener must not break the widget */ }
    });
  }
  function on(name, fn) {
    (handlers[name] = handlers[name] || []).push(fn);
    return function () { handlers[name] = (handlers[name] || []).filter(function (f) { return f !== fn; }); };
  }

  function api(path, opts) {
    opts = opts || {};
    var headers = { Authorization: "Bearer " + KEY };
    if (opts.body) headers["Content-Type"] = "application/json";
    return fetch(ORIGIN + path, {
      method: opts.method || "GET",
      headers: headers,
      body: opts.body ? JSON.stringify(opts.body) : undefined,
      keepalive: !!opts.keepalive,
    }).then(function (res) {
      if (res.status === 204) return null;
      return res.json().catch(function () { return null; }).then(function (data) {
        if (!res.ok) {
          var err = new Error((data && data.error && data.error.message) || "HTTP " + res.status);
          err.status = res.status;
          err.code = data && data.error && data.error.code;
          throw err;
        }
        return data;
      });
    });
  }

  /* ---------- referral storage ---------- */
  function urlParams() { return new URLSearchParams(location.search); }
  function readStored() {
    var raw = null;
    try { raw = localStorage.getItem(REF_KEY); } catch (e) { /* storage blocked */ }
    if (raw) {
      try {
        var o = JSON.parse(raw);
        if (o && o.ref && (!o.exp || o.exp > Date.now())) return o.ref;
      } catch (e) { /* ignore */ }
    }
    var m = document.cookie.match(/(?:^|;\s*)tular_ref=([^;]+)/);
    return m ? decodeURIComponent(m[1]) : "";
  }
  function store(ref, days) {
    var exp = Date.now() + days * 86400000;
    try { localStorage.setItem(REF_KEY, JSON.stringify({ ref: ref, exp: exp })); } catch (e) { /* ignore */ }
    document.cookie = REF_KEY + "=" + encodeURIComponent(ref) + "; max-age=" + days * 86400 + "; path=/; SameSite=Lax" + (location.protocol === "https:" ? "; Secure" : "");
  }
  function getRef() {
    return readStored() || (urlParams().get("ref") || "").trim().toUpperCase();
  }

  function handleLanding() {
    var p = urlParams();
    var ref = (p.get("ref") || "").trim().toUpperCase().slice(0, 40);
    if (!ref) return;
    var days = Number((config && (config.cookie_days || (config.program && config.program.cookie_days))) || 30);
    var attribution = (config && (config.attribution || (config.program && config.program.attribution))) || "last_click";
    if (!(attribution === "first_click" && readStored())) store(ref, days);
    if (p.get("via") !== "t") {
      api("/v1/track/click", { method: "POST", body: { ref: ref, referer: document.referrer || undefined }, keepalive: true }).catch(function () {});
    }
  }

  /* ---------- helpers ---------- */
  function money(n, currency) {
    var v = Number(n) || 0;
    var loc = lang() === "en" ? "en-US" : "id-ID";
    if (!currency || currency === "IDR") return "Rp" + v.toLocaleString("id-ID");
    if (currency === "USD") return "$" + v.toLocaleString(loc);
    return currency + " " + v.toLocaleString(loc);
  }
  function safeUrl(u) {
    try { var x = new URL(u); return x.protocol === "https:" || x.protocol === "http:" ? x.href : ""; } catch (e) { return ""; }
  }
  function el(tag, cls, text) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  function unwrap(r) { return r && r.data && !Array.isArray(r.data) ? r.data : r; }

  var STYLE = [
    ":host{display:block;font-family:inherit;color:inherit;--a:var(--tular-accent,#15803d);--ah:var(--tular-accent-hover,#166534)}",
    "*{box-sizing:border-box}",
    ".box{border:1px solid #cbd5e1;border-radius:12px;padding:14px;background:#fff;color:#0f172a;font-size:15px;line-height:1.45}",
    ".row{display:flex;gap:8px}",
    "input{flex:1;min-width:0;font:inherit;font-size:16px;padding:10px 12px;border:1px solid #94a3b8;border-radius:10px;text-transform:uppercase;background:#fff;color:#0f172a}",
    "input:focus-visible,button:focus-visible,a:focus-visible{outline:3px solid #4ade80;outline-offset:2px}",
    "button,.btn{font:inherit;font-weight:700;font-size:14px;min-height:44px;padding:8px 16px;border:0;border-radius:10px;background:var(--a);color:#fff;cursor:pointer;text-decoration:none;display:inline-flex;align-items:center;justify-content:center;touch-action:manipulation;transition:transform 120ms cubic-bezier(.23,1,.32,1),background-color 120ms ease}",
    "button:active,.btn:active{transform:scale(.97)}",
    "button[disabled]{opacity:.6;cursor:default}",
    "@media (hover:hover) and (pointer:fine){button:hover,.btn:hover{background:var(--ah)}}",
    ".btn2{background:#f1f5f9;color:#0f172a}",
    "@media (hover:hover) and (pointer:fine){.btn2:hover{background:#e2e8f0}}",
    ".res{margin-top:12px;animation:in 180ms cubic-bezier(.23,1,.32,1)}",
    ".li{display:flex;justify-content:space-between;gap:10px;padding:3px 0}",
    ".ok{color:#15803d;font-weight:700}",
    ".tot{border-top:1px solid #e2e8f0;margin-top:6px;padding-top:8px;font-weight:800;font-size:17px}",
    ".err{margin-top:10px;color:#b91c1c;font-size:14px}",
    ".msg{white-space:pre-wrap;background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin:0 0 10px;font-size:14px;word-break:break-word}",
    ".acts{display:flex;flex-wrap:wrap;gap:8px}",
    ".meta{margin-top:8px;font-size:13px;color:#475569}",
    ".pw{display:block;margin-top:10px;font-size:12px;color:#64748b;text-decoration:none}",
    ".pw b{color:#0f172a}",
    "@keyframes in{from{opacity:0;transform:translateY(4px)}}",
    "@media (prefers-reduced-motion:reduce){.res{animation:none}button,.btn{transition:none}}",
  ].join("");

  function shell(host) {
    var root = host.shadowRoot || host.attachShadow({ mode: "open" });
    root.textContent = "";
    // A constructed stylesheet is not blocked by a strict style-src CSP (an inline <style>
    // is), so the widget stays styled on pages that forbid inline styles, including /demo.
    var sheet = null;
    try {
      if (root.adoptedStyleSheets !== undefined && typeof CSSStyleSheet === "function") {
        sheet = new CSSStyleSheet();
        sheet.replaceSync(STYLE);
        root.adoptedStyleSheets = [sheet];
      }
    } catch (e) { sheet = null; }
    if (!sheet) {
      var st = document.createElement("style");
      st.textContent = STYLE;
      root.appendChild(st);
    }
    var box = el("div", "box");
    root.appendChild(box);
    return box;
  }
  function branding(box, show) {
    if (!show) return;
    var a = el("a", "pw");
    a.href = ORIGIN;
    a.target = "_blank";
    a.rel = "noopener";
    a.appendChild(document.createTextNode("Powered by "));
    a.appendChild(el("b", "", "Tular"));
    box.appendChild(a);
  }
  function showBranding(x) {
    if (x != null) return !!x;
    return !config || config.branding !== false;
  }

  /* ---------- slots counter ---------- */
  function initSlots(node) {
    var id = node.getAttribute("data-tular-slots");
    var fmt = node.getAttribute("data-format");
    function render(s) {
      var remaining = s.remaining != null ? s.remaining : s.slots_remaining;
      var total = s.slots_total;
      var text;
      if (remaining == null) text = T().available;
      else if (remaining <= 0 && !fmt) text = T().soldOut;
      else text = (fmt || T().slots).replace("{remaining}", remaining).replace("{total}", total != null ? total : "");
      node.textContent = text;
      node.setAttribute("data-state", remaining != null && remaining <= 0 ? "sold-out" : "open");
    }
    function load() {
      if (document.hidden) return;
      api("/v1/promos/" + encodeURIComponent(id) + "/slots").then(function (r) { render(unwrap(r) || {}); emit("slots", unwrap(r)); }).catch(function () {});
    }
    load();
    setInterval(load, 30000);
  }

  /* ---------- code box ---------- */

  function renderQuote(box, q) {
    var old = box.querySelector(".res");
    if (old) old.remove();
    var res = el("div", "res");
    res.setAttribute("aria-live", "polite");
    (q.discounts || []).forEach(function (d) {
      var li = el("div", "li");
      li.appendChild(el("span", "", d.name));
      li.appendChild(el("span", "ok", "-" + money(d.amount, q.currency)));
      res.appendChild(li);
    });
    var tot = el("div", "li tot");
    tot.appendChild(el("span", "", T().total));
    tot.appendChild(el("span", "", q.formatted_total || money(q.total, q.currency)));
    res.appendChild(tot);
    var pw = box.querySelector(".pw");
    box.insertBefore(res, pw);
  }

  function initCodeBox(node) {
    var box = shell(node);
    var row = el("div", "row");
    var input = el("input");
    input.type = "text";
    input.placeholder = node.getAttribute("data-placeholder") || T().placeholder;
    input.setAttribute("aria-label", T().codeLabel);
    input.autocomplete = "off";
    input.spellcheck = false;
    var btn = el("button", "", T().apply);
    btn.type = "button";
    row.appendChild(input);
    row.appendChild(btn);
    box.appendChild(row);
    var err = el("div", "err");
    err.hidden = true;
    err.setAttribute("role", "alert");
    box.appendChild(err);
    branding(box, showBranding(node.hasAttribute("data-no-branding") ? false : null));

    function run() {
      var code = input.value.trim();
      err.hidden = true;
      var subtotal = Number(node.getAttribute("data-subtotal"));
      var sku = node.getAttribute("data-sku");
      var body = { code: code || undefined };
      if (sku) body.items = [{ sku: sku, qty: Number(node.getAttribute("data-qty")) || 1 }];
      else if (subtotal >= 0 && node.hasAttribute("data-subtotal")) body.subtotal = subtotal;
      else { err.textContent = T().needData; err.hidden = false; return; }
      btn.disabled = true;
      api("/v1/quote", { method: "POST", body: Object.assign({ ref: getRef() || undefined }, body) }).then(function (r) {
        var q = unwrap(r);
        var rej = (q.rejected || []).filter(function (x) { return !code || String(x.code).toUpperCase() === code.toUpperCase(); })[0];
        appliedCode = !rej && code ? code.toUpperCase() : "";
        renderQuote(box, q);
        if (rej) { err.textContent = T().reasons[rej.reason] || T().badCode; err.hidden = false; }
        node.dispatchEvent(new CustomEvent("tular:quote", { detail: q, bubbles: true, composed: true }));
        emit("quote", q);
      }).catch(function (e) {
        err.textContent = e.status === 429 ? T().tooMany : T().quoteFail;
        err.hidden = false;
      }).then(function () { btn.disabled = false; });
    }
    btn.addEventListener("click", run);
    input.addEventListener("keydown", function (e) { if (e.key === "Enter") { e.preventDefault(); run(); } });
    var pre = urlParams().get("code");
    if (pre) { input.value = pre; }
  }

  /* ---------- share card ---------- */
  function initShare(node) {
    var token = node.getAttribute("data-token");
    var box = shell(node);
    box.appendChild(el("div", "meta", T().preparing));
    api("/v1/share-kit?token=" + encodeURIComponent(token)).then(function (r) {
      var kit = unwrap(r);
      box.textContent = "";
      box.appendChild(el("pre", "msg", kit.message));
      var acts = el("div", "acts");
      [["WhatsApp", kit.wa_url], ["Telegram", kit.telegram_url], ["X", kit.x_url]].forEach(function (p) {
        var href = safeUrl(p[1]);
        if (!href) return;
        var a = el("a", "btn", p[0]);
        a.href = href;
        a.target = "_blank";
        a.rel = "noopener";
        acts.appendChild(a);
      });
      var copy = el("button", "btn2", T().copy);
      copy.type = "button";
      copy.addEventListener("click", function () {
        var done = function () { copy.textContent = T().copied; setTimeout(function () { copy.textContent = T().copy; }, 1600); };
        if (navigator.clipboard) navigator.clipboard.writeText(kit.message).then(done, function () {});
      });
      acts.appendChild(copy);
      box.appendChild(acts);
      var meta = [];
      if (kit.friend_discount) meta.push(T().friend.replace("{v}", kit.friend_discount));
      if (kit.commission) meta.push(T().commission.replace("{v}", kit.commission));
      if (meta.length) box.appendChild(el("div", "meta", meta.join(" ")));
      branding(box, showBranding(kit.branding));
      emit("share", kit);
    }).catch(function () {
      box.textContent = "";
      box.appendChild(el("div", "err", T().shareFail));
    });
  }

  function scan(root) {
    root = root || document;
    var map = [["[data-tular-slots]", initSlots], ["[data-tular-code-box]", initCodeBox], ["[data-tular-share]", initShare]];
    map.forEach(function (m) {
      root.querySelectorAll(m[0]).forEach(function (n) {
        if (seen.has(n)) return;
        seen.add(n);
        m[1](n);
      });
    });
  }

  /* ---------- public API ---------- */
  function quote(input) {
    input = input || {};
    var body = { code: input.code || undefined, customer: input.customer || undefined, ref: input.ref || getRef() || undefined };
    if (input.items) body.items = input.items;
    else body.subtotal = input.subtotal;
    return api("/v1/quote", { method: "POST", body: body }).then(unwrap);
  }

  var ready = api("/v1/config?page=" + encodeURIComponent(location.origin + location.pathname)).then(function (r) { config = unwrap(r); return config; }, function () { return null; }).then(function (c) {
    handleLanding();
    emit("ready", c);
    return c;
  });

  window.Tular = {
    getRef: getRef,
    getCode: function () { return appliedCode; },
    quote: quote,
    on: on,
    scan: scan,
    ready: ready,
  };

  function start() { ready.then(function () { scan(document); }); }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();
