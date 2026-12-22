/* Tular landing: scroll reveal, price simulator, AI replay, hero video. Vanilla, no framework.
   The pricing math mirrors docs/CONTRACT.md section 5 (sequential: fixed_price, code %, referral %,
   each step floors) and section 6 (commission = floor(rate * amount_paid)). */
(function (root) {
  "use strict";

  /* ---------- pure math (also checked from node) ---------- */
  function bp(amount, pct) {
    return Math.floor((amount * Math.round(pct * 100)) / 10000);
  }

  /** One checkout. eb = early-bird fixed price or null when no slot is left. */
  function quote(o) {
    var running = o.price;
    var out = { price: o.price, early: 0, code: 0, friend: 0, total: 0 };
    if (o.eb !== null && o.eb !== undefined && o.eb < running) {
      out.early = running - o.eb;
      running = o.eb;
    }
    if (o.codePct > 0) {
      out.code = Math.min(bp(running, o.codePct), running);
      running -= out.code;
    }
    if (o.friendPct > 0) {
      out.friend = Math.min(bp(running, o.friendPct), running);
      running -= out.friend;
    }
    out.total = Math.max(0, running);
    return out;
  }

  /** Commissions on what the buyer paid: L1 = parent, L2 = parent of parent. */
  function commissions(total, l1Pct, l2Pct, hasL1, hasL2) {
    var a = hasL1 && total > 0 ? bp(total, l1Pct) : 0;
    var b = hasL1 && hasL2 && total > 0 ? bp(total, l2Pct) : 0;
    return { l1: a, l2: b };
  }

  var NAMES = ["Andi", "Budi", "Citra", "Dewi", "Eko", "Fajar", "Gita", "Hadi", "Indah", "Joko"];
  var PARENT = [-1, 0, 1, 1, 2, 0, 5, -1, 7, 3];

  var api = { bp: bp, quote: quote, commissions: commissions, NAMES: NAMES, PARENT: PARENT };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  if (typeof document === "undefined") return;

  /* ---------- helpers ---------- */
  var doc = document;
  var LANG = doc.documentElement.lang === "en" ? "en" : "id";
  var SEP = LANG === "en" ? "," : ".";
  var reduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var T = {
    id: {
      run: "Simulasikan pembeli", pause: "Jeda", again: "Ulangi simulasi",
      left: "Sisa {n} dari {t}", soldout: "Slot habis, harga normal berlaku",
      early: "Early bird", normal: "Harga normal", friend: "dari teman", direct: "langsung",
      replay: "Putar ulang", pays: "{n} bayar",
    },
    en: {
      run: "Simulate buyers", pause: "Pause", again: "Run again",
      left: "{n} of {t} left", soldout: "Sold out, normal price applies",
      early: "Early bird", normal: "Normal price", friend: "via friend", direct: "direct",
      replay: "Replay", pays: "{n} pays",
    },
  }[LANG];
  function fmt(s, v) { return s.replace(/\{(\w+)\}/g, function (_, k) { return v[k]; }); }
  function rp(n) {
    var neg = n < 0;
    var s = String(Math.abs(Math.round(n))).replace(/\B(?=(\d{3})+(?!\d))/g, SEP);
    return (neg ? "-" : "") + "Rp" + s;
  }
  function $(sel, el) { return (el || doc).querySelector(sel); }
  function $$(sel, el) { return Array.prototype.slice.call((el || doc).querySelectorAll(sel)); }
  function ease(t) { return 1 - Math.pow(1 - t, 3); }
  var SVGNS = "http://www.w3.org/2000/svg";
  function svg(tag, attrs) {
    var e = doc.createElementNS(SVGNS, tag);
    for (var k in attrs) e.setAttribute(k, attrs[k]);
    return e;
  }

  /* ---------- scroll reveal ---------- */
  function initReveal() {
    var els = $$(".lp-reveal");
    if (!els.length || !("IntersectionObserver" in window)) return;
    var vh = window.innerHeight || 800;
    var pending = els.filter(function (e) { return e.getBoundingClientRect().top > vh * 0.92; });
    if (!pending.length) return;
    doc.documentElement.classList.add("lp-js");
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (en) {
        if (!en.isIntersecting) return;
        en.target.classList.add("lp-in");
        io.unobserve(en.target);
      });
    }, { rootMargin: "0px 0px -8% 0px", threshold: 0.05 });
    els.forEach(function (e) {
      if (pending.indexOf(e) === -1) e.classList.add("lp-in");
      else io.observe(e);
    });
  }

  /* ---------- number tween ---------- */
  function tweenNum(el, to, format) {
    var from = el._v || 0;
    el._v = to;
    if (reduced || from === to) { el.textContent = format(to); return; }
    var t0 = performance.now();
    cancelAnimationFrame(el._raf);
    (function step(now) {
      var p = Math.min(1, (now - t0) / 350);
      el.textContent = format(Math.round(from + (to - from) * ease(p)));
      if (p < 1) el._raf = requestAnimationFrame(step);
    })(t0);
  }

  /* ---------- simulator ---------- */
  function initSim(box) {
    var inputs = {};
    $$("[data-in]", box).forEach(function (i) { inputs[i.getAttribute("data-in")] = i; });
    var out = {};
    $$("[data-out]", box).forEach(function (o) { out[o.getAttribute("data-out")] = o; });
    var btnRun = $("[data-sim-run]", box);
    var btnReset = $("[data-sim-reset]", box);
    var log = $("[data-sim-log]", box);
    var svgEl = $("[data-sim-tree]", box);
    var gEdges = svg("g", {}), gNodes = svg("g", {}), gFx = svg("g", {});
    svgEl.appendChild(gEdges); svgEl.appendChild(gNodes); svgEl.appendChild(gFx);

    var sold = [];   // {i, q, c, early}
    var nodes = {};  // i -> {x,y,sx,sy,tx,ty,g,edge,earn,earned}
    var timer = null;
    var state = "idle";
    var W = 320, H = 280;

    function clamp(v, a, b) { return Math.max(a, Math.min(b, v)); }
    function read() {
      var price = clamp(parseInt(inputs.price.value, 10) || 0, 1000, 1000000000);
      var eb = clamp(parseInt(inputs.eb.value, 10) || 0, 0, price);
      var slots = clamp(parseInt(inputs.slots.value, 10) || 1, 1, 500);
      var code = clamp(parseFloat(inputs.code.value) || 0, 0, 100);
      var friend = clamp(parseFloat(inputs.friend.value) || 0, 0, 100);
      var l1 = clamp(parseFloat(inputs.l1.value) || 0, 0, 100);
      var l2 = clamp(parseFloat(inputs.l2.value) || 0, 0, 100 - l1);
      return { price: price, eb: eb, slots: slots, code: code, friend: friend, l1: l1, l2: l2 };
    }
    var cfg = read();

    function setBar(el, pct, full) {
      el.style.width = pct + "%";
      el.parentNode.setAttribute("data-full", full ? "true" : "false");
    }

    function renderPreview() {
      var early = sold.length < cfg.slots;
      var q = quote({ price: cfg.price, eb: early ? cfg.eb : null, codePct: cfg.code, friendPct: cfg.friend });
      var c = commissions(q.total, cfg.l1, cfg.l2, true, true);
      tweenNum(out.price, q.price, rp);
      out.early.parentNode.hidden = q.early === 0;
      tweenNum(out.early, -q.early, rp);
      out.code.parentNode.hidden = q.code === 0;
      tweenNum(out.code, -q.code, rp);
      out.friend.parentNode.hidden = q.friend === 0;
      tweenNum(out.friend, -q.friend, rp);
      tweenNum(out.total, q.total, rp);
      tweenNum(out.pl1, c.l1, rp);
      tweenNum(out.pl2, c.l2, rp);
      var left = Math.max(0, cfg.slots - sold.length);
      out.slotText.textContent = left > 0 ? fmt(T.left, { n: left, t: cfg.slots }) : T.soldout;
      setBar(out.slotBar, Math.min(100, (sold.length / cfg.slots) * 100), left === 0);
    }

    function renderStats() {
      var rev = 0, disc = 0, k1 = 0, k2 = 0;
      sold.forEach(function (s) {
        rev += s.q.total;
        disc += s.q.price - s.q.total;
        k1 += s.c.l1;
        k2 += s.c.l2;
      });
      tweenNum(out.sRev, rev, rp);
      tweenNum(out.sDisc, disc, rp);
      tweenNum(out.sL1, k1, rp);
      tweenNum(out.sL2, k2, rp);
    }

    /* tree layout */
    function layout() {
      var kids = {}, roots = [];
      sold.forEach(function (s) {
        var p = PARENT[s.i];
        if (p < 0) roots.push(s.i);
        else (kids[p] = kids[p] || []).push(s.i);
      });
      var leaves = 0;
      sold.forEach(function (s) { if (!kids[s.i]) leaves++; });
      var pos = {}, k = 0;
      var unit = W / Math.max(1, leaves);
      (function walk(list, depth) {
        list.forEach(function (i) {
          if (kids[i]) {
            walk(kids[i], depth + 1);
            var xs = kids[i].map(function (c) { return pos[c].x; });
            pos[i] = { x: (Math.min.apply(null, xs) + Math.max.apply(null, xs)) / 2, y: 34 + depth * 62 };
          } else {
            pos[i] = { x: (k + 0.5) * unit, y: 34 + depth * 62 };
            k++;
          }
        });
      })(roots, 0);
      return pos;
    }

    function curve(px, py, x, y) {
      var m = (y - py) / 2;
      return "M" + px.toFixed(1) + " " + (py + 17).toFixed(1) + " C" + px.toFixed(1) + " " + (py + 17 + m).toFixed(1) + " " + x.toFixed(1) + " " + (y - 17 - m).toFixed(1) + " " + x.toFixed(1) + " " + (y - 17).toFixed(1);
    }
    function draw(n, i) {
      n.g.setAttribute("transform", "translate(" + n.x.toFixed(1) + " " + n.y.toFixed(1) + ")");
      var p = PARENT[i];
      if (p >= 0 && nodes[p]) n.edge.setAttribute("d", curve(nodes[p].x, nodes[p].y, n.x, n.y));
    }
    var raf = 0;
    function animateTo(dur) {
      cancelAnimationFrame(raf);
      var keys = Object.keys(nodes);
      keys.forEach(function (k) { nodes[k].sx = nodes[k].x; nodes[k].sy = nodes[k].y; });
      if (reduced || dur === 0) {
        keys.forEach(function (k) { nodes[k].x = nodes[k].tx; nodes[k].y = nodes[k].ty; });
        keys.forEach(function (k) { draw(nodes[k], +k); });
        return;
      }
      var t0 = performance.now();
      (function step(now) {
        var p = Math.min(1, (now - t0) / dur), e = ease(p);
        keys.forEach(function (k) {
          var n = nodes[k];
          n.x = n.sx + (n.tx - n.sx) * e;
          n.y = n.sy + (n.ty - n.sy) * e;
        });
        keys.forEach(function (k) { draw(nodes[k], +k); });
        if (p < 1) raf = requestAnimationFrame(step);
      })(t0);
    }

    function addNode(s) {
      var i = s.i;
      var g = svg("g", { "class": "lp-node new" + (PARENT[i] < 0 ? " root" : "") });
      g.appendChild(svg("circle", { r: 17 }));
      var ini = svg("text", { "class": "ini" }); ini.textContent = NAMES[i].charAt(0); g.appendChild(ini);
      var nm = svg("text", { "class": "nm", y: 33 }); nm.textContent = NAMES[i]; g.appendChild(nm);
      var earn = svg("text", { "class": "earn", y: 46 }); g.appendChild(earn);
      var edge = svg("path", { "class": "lp-edge" });
      gEdges.appendChild(edge); gNodes.appendChild(g);
      var p = PARENT[i] >= 0 ? nodes[PARENT[i]] : null;
      nodes[i] = { x: p ? p.x : 0, y: p ? p.y : 0, sx: 0, sy: 0, tx: 0, ty: 0, g: g, edge: edge, earn: earn, earned: 0 };
      if (!p) { nodes[i].x = W / 2; nodes[i].y = -10; }
      setTimeout(function () { g.setAttribute("class", g.getAttribute("class").replace(" new", "")); }, 320);
    }

    function pop(i, text, cls, dy) {
      var n = nodes[i];
      if (!n) return;
      var t = svg("text", { "class": "lp-pop " + cls, x: n.tx.toFixed(1), y: (n.ty - 24 - dy).toFixed(1) });
      t.textContent = text;
      gFx.appendChild(t);
      setTimeout(function () { if (t.parentNode) t.parentNode.removeChild(t); }, 950);
    }

    function addBuyer() {
      var i = sold.length;
      if (i >= NAMES.length) return false;
      var early = sold.length < cfg.slots;
      var refd = PARENT[i] >= 0;
      var q = quote({ price: cfg.price, eb: early ? cfg.eb : null, codePct: cfg.code, friendPct: cfg.friend * (refd ? 1 : 0) });
      var p1 = PARENT[i];
      var p2 = p1 >= 0 ? PARENT[p1] : -1;
      var c = commissions(q.total, cfg.l1, cfg.l2, p1 >= 0, p2 >= 0);
      var s = { i: i, q: q, c: c, early: early && q.early > 0 };
      sold.push(s);
      box.setAttribute("data-started", "1");
      addNode(s);
      var pos = layout();
      Object.keys(pos).forEach(function (k) { nodes[k].tx = pos[k].x; nodes[k].ty = pos[k].y; });
      animateTo(300);
      if (p1 >= 0 && c.l1 > 0) {
        nodes[p1].earned += c.l1;
        nodes[p1].earn.textContent = rp(nodes[p1].earned);
        pop(p1, "+" + rp(c.l1), "l1", 0);
      }
      if (p2 >= 0 && c.l2 > 0) {
        nodes[p2].earned += c.l2;
        nodes[p2].earn.textContent = rp(nodes[p2].earned);
        pop(p2, "+" + rp(c.l2), "l2", 0);
        var tmp = svg("path", { "class": "lp-edge2", d: "M" + nodes[p2].tx + " " + (nodes[p2].ty + 17) + " L" + pos[i].x + " " + (pos[i].y - 17) });
        gFx.appendChild(tmp);
        setTimeout(function () { if (tmp.parentNode) tmp.parentNode.removeChild(tmp); }, 900);
      }
      var li = doc.createElement("li");
      var tag = s.early ? T.early : T.normal;
      li.innerHTML = "<span></span><b></b>";
      li.firstChild.textContent = NAMES[i] + " (" + (refd ? T.friend : T.direct) + ") ";
      var em = doc.createElement("em");
      em.textContent = tag;
      if (!s.early) em.className = "norm";
      li.firstChild.appendChild(em);
      li.lastChild.textContent = fmt(T.pays, { n: rp(q.total) });
      log.insertBefore(li, log.firstChild);
      while (log.children.length > 4) log.removeChild(log.lastChild);
      renderPreview();
      renderStats();
      return true;
    }

    function clearAll() {
      clearInterval(timer); timer = null;
      sold = []; nodes = {};
      box.removeAttribute("data-started");
      [gEdges, gNodes, gFx].forEach(function (g) { while (g.firstChild) g.removeChild(g.firstChild); });
      log.innerHTML = "";
      state = "idle";
      btnRun.textContent = T.run;
      btnRun.setAttribute("data-state", "idle");
    }
    function recalc() {
      cfg = read();
      clearAll();
      renderPreview();
      renderStats();
    }
    function run() {
      if (state === "done") recalc();
      state = "running";
      btnRun.textContent = T.pause;
      addBuyer();
      timer = setInterval(function () {
        if (!addBuyer() || sold.length >= NAMES.length) {
          clearInterval(timer); timer = null;
          state = "done";
          btnRun.textContent = T.again;
        }
      }, 750);
    }
    function pauseRun() {
      clearInterval(timer); timer = null;
      state = "paused";
      btnRun.textContent = T.run;
    }
    btnRun.addEventListener("click", function () {
      if (state === "running") pauseRun(); else run();
    });
    btnReset.addEventListener("click", recalc);
    Object.keys(inputs).forEach(function (k) {
      inputs[k].addEventListener("input", recalc);
      inputs[k].addEventListener("blur", function () {
        var c = read();
        inputs.price.value = c.price; inputs.eb.value = c.eb; inputs.slots.value = c.slots;
        inputs.code.value = c.code; inputs.friend.value = c.friend; inputs.l1.value = c.l1; inputs.l2.value = c.l2;
        recalc();
      });
    });
    function measure() {
      var w = svgEl.clientWidth || 320;
      W = w;
      H = svgEl.clientHeight || 280;
      svgEl.setAttribute("viewBox", "0 0 " + W + " " + H);
      if (sold.length) {
        var pos = layout();
        Object.keys(pos).forEach(function (k) { nodes[k].tx = pos[k].x; nodes[k].ty = pos[k].y; });
        animateTo(0);
      }
    }
    if ("ResizeObserver" in window) new ResizeObserver(measure).observe(svgEl);
    measure();
    renderPreview();
    renderStats();
  }

  /* ---------- AI replay (also the hero chat) ---------- */
  function initReplay(box) {
    var steps = $$(".lp-step", box);
    var btn = $("[data-replay-btn]", box);
    var timers = [];
    var typing = null;
    function typeInto(el, ms) {
      var full = el.getAttribute("data-full") || el.textContent;
      el.setAttribute("data-full", full);
      el.innerHTML = '<span class="done"></span><span class="rest"></span>';
      var done = el.firstChild, rest = el.lastChild;
      var t0 = performance.now();
      clearInterval(typing);
      typing = setInterval(function () {
        var p = Math.min(1, (performance.now() - t0) / ms);
        var n = Math.ceil(full.length * p);
        done.textContent = full.slice(0, n);
        rest.textContent = full.slice(n);
        if (p >= 1) { clearInterval(typing); typing = null; }
      }, 30);
    }
    function play() {
      timers.forEach(clearTimeout); timers = [];
      clearInterval(typing); typing = null;
      steps.forEach(function (s) { s.classList.remove("show"); });
      box.classList.add("lp-replay-armed");
      var at = 150;
      steps.forEach(function (s) {
        var tp = $("[data-typed]", s);
        var ms = tp ? Math.min(1800, (tp.getAttribute("data-full") || tp.textContent).length * 18) : 0;
        timers.push(setTimeout(function () {
          s.classList.add("show");
          if (tp) typeInto(tp, ms);
        }, at));
        at += ms + (s.classList.contains("out") ? 900 : s.classList.contains("user") ? 800 : 520);
      });
    }
    if (btn) btn.addEventListener("click", function () { if (!reduced) play(); });
    if (reduced || !("IntersectionObserver" in window)) return;
    var io = new IntersectionObserver(function (en) {
      if (en[0].isIntersecting) { io.disconnect(); play(); }
    }, { threshold: 0.25 });
    io.observe(box);
  }

  /* ---------- hero video ---------- */
  // The <source> has only data-src, so no video bytes move until start() runs: on its own when the
  // video is in view on a wide screen, otherwise only after a tap on the play button.
  function initVideo(v) {
    var src = $("source", v), play = $("[data-video-play]", v.parentNode);
    var wide = window.matchMedia("(min-width: 768px)");
    var saveData = !!(navigator.connection && navigator.connection.saveData);
    var inView = false, tapped = false, blocked = false;
    function showPlay(on) { if (play) play.hidden = !on; }
    function allowed() { return tapped || (wide.matches && !reduced && !saveData); }
    function start() {
      if (!src.getAttribute("src")) { src.setAttribute("src", src.getAttribute("data-src")); v.load(); }
      showPlay(false);
      var pr = v.play();
      if (pr && pr.catch) pr.catch(function (e) {
        if (e && e.name === "AbortError") return; // scrolled away while loading
        blocked = true; showPlay(true);
      });
    }
    function update() {
      if (!inView) { v.pause(); return; }
      if (allowed() && !blocked) start(); else if (v.paused) showPlay(true);
    }
    if (play) play.addEventListener("click", function () { tapped = true; blocked = false; start(); });
    if (wide.addEventListener) wide.addEventListener("change", update);
    if ("IntersectionObserver" in window) {
      new IntersectionObserver(function (en) {
        inView = en[en.length - 1].isIntersecting;
        update();
      }, { threshold: 0.1 }).observe(v);
    } else { inView = true; update(); }
  }

  /* ---------- live strip (widget slots event) ---------- */
  function initLive(box) {
    var bar = $("[data-live-bar]", box);
    if (!window.Tular || !window.Tular.on || !bar) return;
    window.Tular.on("slots", function (s) {
      if (!s) return;
      var rem = s.remaining != null ? s.remaining : s.slots_remaining;
      var tot = s.slots_total;
      if (rem == null || !tot) return;
      bar.style.width = Math.max(0, Math.min(100, ((tot - rem) / tot) * 100)) + "%";
      bar.parentNode.setAttribute("data-full", rem <= 0 ? "true" : "false");
    });
  }

  function boot() {
    initReveal();
    $$("[data-sim]").forEach(initSim);
    $$("[data-replay]").forEach(initReplay);
    $$("[data-hero-video]").forEach(initVideo);
    $$("[data-live]").forEach(initLive);
  }
  if (doc.readyState === "loading") doc.addEventListener("DOMContentLoaded", boot); else boot();
})(typeof window !== "undefined" ? window : globalThis);
