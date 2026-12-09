/* Tular UI helpers: copy-to-clipboard, tabs, two-step confirm, mobile nav toggle.
   No inline scripts, no native alert/confirm. Event delegation, so htmx swaps keep working. */
(function () {
  "use strict";

  var EN = document.documentElement.lang === "en";
  if (EN) {
    document.querySelectorAll(".code .copy").forEach(function (b) {
      if (b.textContent === "Salin") { b.textContent = "Copy"; b.setAttribute("aria-label", "Copy code"); }
    });
  }

  function flashLabel(el, text, attr) {
    if (!el.dataset.label) el.dataset.label = el.textContent;
    el.textContent = text;
    if (attr) el.setAttribute(attr, "true");
    clearTimeout(el._t);
    el._t = setTimeout(function () {
      el.textContent = el.dataset.label;
      if (attr) el.removeAttribute(attr);
    }, 1600);
  }

  function legacyCopy(text) {
    return new Promise(function (resolve, reject) {
      var ta = document.createElement("textarea");
      ta.value = text;
      ta.setAttribute("readonly", "");
      ta.className = "sr-only";
      document.body.appendChild(ta);
      ta.select();
      try {
        document.execCommand("copy") ? resolve() : reject(new Error("copy failed"));
      } catch (e) {
        reject(e);
      } finally {
        document.body.removeChild(ta);
      }
    });
  }

  function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      return navigator.clipboard.writeText(text).catch(function () { return legacyCopy(text); });
    }
    return legacyCopy(text);
  }

  function onCopy(btn) {
    var text = btn.getAttribute("data-copy");
    if (text === null) {
      var target = document.getElementById(btn.getAttribute("data-copy-target") || "");
      text = target ? target.innerText.replace(/\s+$/, "") : "";
    }
    copyText(text).then(
      function () { flashLabel(btn, EN ? "Copied" : "Tersalin", "data-done"); },
      function () { flashLabel(btn, EN ? "Failed, copy by hand" : "Gagal, salin manual"); }
    );
  }

  function selectTab(tab) {
    var root = tab.closest("[data-tabs]");
    if (!root) return;
    root.querySelectorAll('[role="tab"]').forEach(function (t) {
      var on = t === tab;
      t.setAttribute("aria-selected", on ? "true" : "false");
      t.tabIndex = on ? 0 : -1;
      var panel = root.querySelector('[data-panel="' + t.getAttribute("data-tab") + '"]');
      if (panel) panel.hidden = !on;
    });
  }

  function onTwoStep(btn, ev) {
    if (btn.getAttribute("data-armed") === "true") {
      clearTimeout(btn._arm);
      return; // second tap: let the form submit
    }
    ev.preventDefault();
    if (!btn.dataset.label) btn.dataset.label = btn.textContent;
    btn.setAttribute("data-armed", "true");
    btn.textContent = btn.getAttribute("data-confirm-label") || "Yakin?";
    btn._arm = setTimeout(function () {
      btn.removeAttribute("data-armed");
      btn.textContent = btn.dataset.label;
    }, 4000);
  }

  function onNavToggle(btn) {
    var menu = document.getElementById(btn.getAttribute("aria-controls") || "");
    if (!menu) return;
    var open = btn.getAttribute("aria-expanded") !== "true";
    btn.setAttribute("aria-expanded", open ? "true" : "false");
    btn.setAttribute("aria-label", EN ? (open ? "Close menu" : "Open menu") : (open ? "Tutup menu" : "Buka menu"));
    menu.hidden = !open;
    if (open) menu.setAttribute("data-open", "true");
    else menu.removeAttribute("data-open");
  }

  document.addEventListener("click", function (ev) {
    var t = ev.target;
    if (!(t instanceof Element)) return;
    var el;
    if ((el = t.closest("[data-copy], [data-copy-target]"))) return onCopy(el);
    if ((el = t.closest('[role="tab"][data-tab]'))) return selectTab(el);
    if ((el = t.closest("[data-two-step]"))) return onTwoStep(el, ev);
    if ((el = t.closest("[data-nav-toggle]"))) return onNavToggle(el);
    // close mobile menu after choosing a link
    if ((el = t.closest("[data-nav-menu] a"))) {
      var toggle = document.querySelector("[data-nav-toggle][aria-expanded='true']");
      if (toggle) onNavToggle(toggle);
    }
  });

  document.addEventListener("keydown", function (ev) {
    var t = ev.target;
    if (!(t instanceof Element)) return;
    if (ev.key === "Escape") {
      var toggle = document.querySelector("[data-nav-toggle][aria-expanded='true']");
      if (toggle) { onNavToggle(toggle); toggle.focus(); }
    }
    if (t.getAttribute("role") === "tab" && (ev.key === "ArrowRight" || ev.key === "ArrowLeft")) {
      var tabs = Array.prototype.slice.call(t.closest("[data-tabs]").querySelectorAll('[role="tab"]'));
      var i = tabs.indexOf(t) + (ev.key === "ArrowRight" ? 1 : -1);
      var next = tabs[(i + tabs.length) % tabs.length];
      next.focus();
      selectTab(next);
      ev.preventDefault();
    }
  });
})();
