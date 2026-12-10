/* AutoForum Search — interface (JavaScript sans dépendance) */
"use strict";
(() => {
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => Array.from(el.querySelectorAll(s));

  const S = {
    meta: null, stats: null, filtersData: null, sites: [], sitesLoaded: false,
    q: "", res: null, ctrl: null, seq: 0, browse: false,
    upTimer: null, upWasRunning: false, upMin: false, upHidden: true, upTick: 0,
    sel: new Set(), trError: "",
    dataInfo: null, dataCheck: null, closed: false, quitting: false, pingFails: 0,
  };

  const CAT_ORDER = ["dtc", "ecu", "chip", "part", "immo", "tool", "measure", "vehicle"];
  const ACCESS_SHORT = {
    libre: "Libre", compte: "Compte", cookies: "Cookies", cloudflare: "Anti-robot", abonnement: "Abonnement",
    pro: "Pro", invitation: "Invitation", api: "API", autre: "Autre",
  };
  const EXAMPLES = [
    "démarreur ne tourne pas", "P0401 vanne EGR", "Golf 4 antidémarrage", "EDC16C34 lecture eeprom",
    "airbag crash data", "BSI 307 clé", "injecteur codage", "boîte automatique à-coups",
  ];
  const ICON = {
    car: '<svg class="ico" viewBox="0 0 24 24"><path d="M5 17h14M3 13l2-6h14l2 6v4h-2M3 13v4h2M3 13h18"/><circle cx="7" cy="17" r="2"/><circle cx="17" cy="17" r="2"/></svg>',
    cal: '<svg class="ico" viewBox="0 0 24 24"><rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/></svg>',
    user: '<svg class="ico" viewBox="0 0 24 24"><circle cx="12" cy="8" r="4"/><path d="M4 21c0-4 4-6 8-6s8 2 8 6"/></svg>',
    globe: '<svg class="ico" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/></svg>',
    ext: '<svg class="ico" viewBox="0 0 24 24"><path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>',
    key: '<svg class="ico" viewBox="0 0 24 24"><circle cx="8" cy="15" r="4"/><path d="M11 12l9-9M17 6l3 3"/></svg>',
    cookie: '<svg class="ico" viewBox="0 0 24 24"><path d="M12 3a9 9 0 1 0 9 9 4 4 0 0 1-5-5 4 4 0 0 1-4-4z"/><circle cx="9" cy="13" r="1"/><circle cx="14" cy="16" r="1"/></svg>',
    reply: '<svg class="ico" viewBox="0 0 24 24"><path d="M21 12a8 8 0 0 1-11.5 7.2L4 21l1.8-5.5A8 8 0 1 1 21 12z"/></svg>',
    tr: '<svg class="ico" viewBox="0 0 24 24"><path d="M4 5h8M8 3v2M6 5c0 4 3 7 6 8M10 5c-1 4-3 7-6 8M13 21l4-9 4 9M14.5 18h5"/></svg>',
  };

  // ------------------------------------------------------------------ utilitaires
  function esc(s) {
    return String(s == null ? "" : s).replace(/[&<>"']/g, (c) => (
      { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  }
  function safeUrl(u) {
    u = String(u || "").trim();
    return /^https?:\/\//i.test(u) ? u : "#";
  }
  function nf(n) { return Number(n || 0).toLocaleString("fr-FR"); }
  function plural(n, one, many) { return `${nf(n)} ${Math.abs(n) > 1 ? many : one}`; }
  function hostOf(u) {
    try { return new URL(u).hostname.replace(/^www\./, ""); } catch (e) { return u || ""; }
  }
  function cssKey(s) {
    return String(s || "").normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase().replace(/[^a-z0-9]+/g, "-");
  }
  function parseDate(iso) {
    if (!iso) return null;
    const s = String(iso);
    const d = new Date(s.length === 10 ? s + "T12:00:00" : s);
    return isNaN(d) ? null : d;
  }
  function hasTime(iso) { return /T\d\d:\d\d/.test(iso || "") && !/T00:00(:00)?$/.test(iso); }
  function fmtDate(iso, withTime = true) {
    const d = parseDate(iso);
    if (!d) return iso || "";
    let out = d.toLocaleDateString("fr-FR", { day: "numeric", month: "long", year: "numeric" });
    if (withTime && hasTime(iso)) out += " à " + d.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
    return out;
  }
  const RTF = new Intl.RelativeTimeFormat("fr", { numeric: "auto" });
  function relDate(iso) {
    const d = parseDate(iso);
    if (!d) return "";
    const diff = (d - Date.now()) / 1000;
    const abs = Math.abs(diff);
    const units = [["year", 31536000], ["month", 2592000], ["week", 604800], ["day", 86400], ["hour", 3600], ["minute", 60]];
    for (const [u, sec] of units) if (abs >= sec) return RTF.format(Math.round(diff / sec), u);
    return "à l'instant";
  }
  function langName(code) { return (S.meta && S.meta.languages[code]) || String(code || "").toUpperCase(); }
  function langBadge(code) {
    return code && code !== "auto" ? `<span class="lang" title="${esc(langName(code))}">${esc(code.toUpperCase())}</span>` : "";
  }
  function catLabel(cat) { return (S.meta && S.meta.categories[cat]) || cat; }
  function statusLabel(st) { return (S.meta && S.meta.status_labels[st]) || st || ""; }
  function debounce(fn, ms) {
    let t = null;
    return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
  }

  async function api(path, opts = {}) {
    const o = { method: opts.method || "GET", headers: {}, signal: opts.signal };
    if (o.method !== "GET") {
      o.headers["X-AFS"] = "1";
      o.headers["Content-Type"] = "application/json";
      o.body = JSON.stringify(opts.body || {});
    }
    let r;
    try { r = await fetch(path, o); } catch (e) {
      if (e.name === "AbortError") throw e;
      throw new Error("Application injoignable (fermée ?). Relancez AutoForum Search.");
    }
    let data = null;
    try { data = await r.json(); } catch (e) { /* réponse vide */ }
    if (r.status === 503 && data && data.datadir_error) showDataBanner(data.error);
    if (!r.ok) {
      const err = new Error((data && (data.error || data.message)) || `Erreur ${r.status}`);
      err.status = r.status;
      err.data = data;
      throw err;
    }
    return data;
  }

  function toast(msg, kind = "info", ms = 5000) {
    const t = document.createElement("div");
    t.className = "toast " + kind;
    t.textContent = msg;
    $("#toasts").appendChild(t);
    setTimeout(() => t.classList.add("out"), ms);
    setTimeout(() => t.remove(), ms + 400);
  }

  // ------------------------------------------------------------------ fenêtres
  function openModal(id) {
    const m = $("#" + id);
    m.hidden = false;
    document.body.classList.add("modal-open");
    return m;
  }
  function closeModal(m) {
    if (typeof m === "string") m = $("#" + m);
    if (!m) return;
    m.hidden = true;
    if (!$$(".modal:not([hidden])").length) document.body.classList.remove("modal-open");
  }
  function bindModals() {
    document.addEventListener("click", (e) => {
      const c = e.target.closest("[data-close]");
      if (c) closeModal(c.closest(".modal"));
      if (!e.target.closest(".dropdown")) $$(".dropdown .menu").forEach((m) => { m.hidden = true; });
      if (!e.target.closest("#row-menu") && !e.target.closest("[data-sact='menu']")) hideRowMenu();
    });
    $$(".modal").forEach((m) => {
      let down = null;
      m.addEventListener("mousedown", (e) => { down = e.target; });
      m.addEventListener("mouseup", (e) => { if (down === m && e.target === m) closeModal(m); down = null; });
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        hideRowMenu();
        const open = $$(".modal:not([hidden])");
        if (open.length) closeModal(open[open.length - 1]);
      } else if (e.key === "/" && !/INPUT|TEXTAREA|SELECT/.test(document.activeElement.tagName)) {
        e.preventDefault();
        $("#q").focus();
        $("#q").select();
      }
    });
  }

  // ------------------------------------------------------------------ en-tête / statistiques
  function renderStats() {
    const st = S.stats;
    if (!st) return;
    const upd = st.last_update
      ? `<span title="Dernière MAJ : ${esc(fmtDate(st.last_update))}">MAJ ${esc(relDate(st.last_update))}</span>`
      : "<span>jamais mis à jour</span>";
    $("#stats").innerHTML = `<span><b>${nf(st.posts)}</b> messages</span><span><b>${nf(st.threads)}</b> sujets</span>`
      + `<span><b>${nf(st.sites_enabled)}</b>/${nf(st.sites)} sites actifs</span>${upd}`
      + (st.data_network ? `<span class="net-db" title="Base partagée : ${esc(st.data_dir || "")}">base réseau</span>` : "");
  }
  async function refreshStats() {
    try {
      const [stats, filters] = await Promise.all([api("/api/stats"), api("/api/filters")]);
      S.stats = stats;
      S.filtersData = filters;
      renderStats();
      fillFilterSelects();
    } catch (e) { /* serveur occupé */ }
  }

  function renderLegend() {
    const items = [["q", "Terme recherché"]].concat(CAT_ORDER.map((c) => [c, catLabel(c)]));
    const h = items.map(([c, l]) => `<span class="lg"><span class="hl-${c}">${esc(l)}</span></span>`).join("");
    $("#legend").innerHTML = `<span class="lg-title">Couleurs :</span>${h}`;
    $("#help-legend").innerHTML = h;
  }

  // ------------------------------------------------------------------ filtres
  function setOptions(sel, items, emptyLabel) {
    const cur = sel.value;
    sel.innerHTML = `<option value="">${esc(emptyLabel)}</option>` + items.map((i) =>
      `<option value="${esc(i.id)}">${esc(i.label)}${i.n != null ? ` (${nf(i.n)})` : ""}</option>`).join("");
    ensureOption(sel, cur);
  }
  function ensureOption(sel, val, label) {
    if (!val) { sel.value = ""; return; }
    if (![...sel.options].some((o) => o.value === String(val))) {
      const o = document.createElement("option");
      o.value = val;
      o.textContent = label || val;
      sel.appendChild(o);
    }
    sel.value = String(val);
  }
  function fillFilterSelects() {
    const fd = S.filtersData || { sites: [], langs: [], makes: [] };
    setOptions($("#f-site"), fd.sites.map((s) => ({ id: s.id, label: s.name, n: s.n })), "Tous les sites");
    setOptions($("#f-lang"), fd.langs.map((l) => ({ id: l.id, label: langName(l.id), n: l.n })), "Toutes les langues");
    setOptions($("#f-make"), fd.makes.map((m) => ({ id: m.id, label: m.id, n: m.n })), "Toutes les marques");
  }
  const FILTERS = [["site", "#f-site"], ["lang", "#f-lang"], ["make", "#f-make"], ["date_from", "#f-from"], ["date_to", "#f-to"]];

  function readUrl() {
    const p = new URLSearchParams(location.search);
    $("#q").value = p.get("q") || "";
    for (const [k, sel] of FILTERS) {
      const el = $(sel);
      if (el.tagName === "SELECT") ensureOption(el, p.get(k) || "", k === "lang" ? langName(p.get(k)) : null);
      else el.value = p.get(k) || "";
    }
    $("#f-sort").value = p.get("sort") || "pertinence";
    $("#f-translate").checked = p.get("translate") !== "0";
    $("#f-fuzzy").checked = p.get("fuzzy") !== "0";
    S.browse = p.get("browse") === "1";
    return { page: parseInt(p.get("page") || "1", 10) || 1, has: p.has("q") || S.browse || FILTERS.some(([k]) => p.get(k)) };
  }
  function currentParams(page) {
    const p = new URLSearchParams();
    const q = $("#q").value.trim();
    if (q) p.set("q", q);
    for (const [k, sel] of FILTERS) if ($(sel).value) p.set(k, $(sel).value);
    const sort = $("#f-sort").value;
    if (sort && sort !== "pertinence") p.set("sort", sort);
    if (!$("#f-translate").checked) p.set("translate", "0");
    if (!$("#f-fuzzy").checked) p.set("fuzzy", "0");
    if (!q && S.browse) p.set("browse", "1");
    if (page > 1) p.set("page", String(page));
    return p;
  }

  // ------------------------------------------------------------------ recherche
  function setLoading(on, translating) {
    $("#btn-search").disabled = on;
    $("#main").classList.toggle("loading", on);
    if (on) {
      const langs = translating ? " — traduction de la requête dans les langues des forums" : "";
      $("#results-head").hidden = false;
      $("#results-head").innerHTML = `<span class="spinner"></span> Recherche en cours${langs}…`;
    }
  }

  async function doSearch({ page = 1, push = true } = {}) {
    const p = currentParams(page);
    const q = p.get("q") || "";
    const hasFilter = FILTERS.some(([k]) => p.has(k));
    if (q) S.browse = false;
    const url = p.toString() ? "?" + p.toString() : location.pathname;
    if (push && url !== location.search) history.pushState(null, "", url);
    if (!q && !hasFilter && !S.browse) { showWelcome(); return; }
    if (S.ctrl) S.ctrl.abort();
    const ctrl = new AbortController();
    S.ctrl = ctrl;
    const seq = ++S.seq;
    S.trError = "";
    $("#welcome").hidden = true;
    if (!S.upWasRunning && !$("#update-panel").hidden) { S.upMin = true; $("#update-panel").classList.add("min"); }
    setLoading(true, q && $("#f-translate").checked);
    try {
      const res = await api("/api/search?" + p.toString(), { signal: ctrl.signal });
      if (seq !== S.seq) return;
      S.res = res;
      S.q = q;
      renderSearch(res);
      if (push) window.scrollTo({ top: 0 });
      if (res.auto_translate) translateResults(seq);
    } catch (e) {
      if (e.name === "AbortError") return;
      $("#results-head").hidden = false;
      $("#results-head").innerHTML = `<span class="err">Erreur : ${esc(e.message)}</span>`;
    } finally {
      if (seq === S.seq) {
        $("#btn-search").disabled = false;
        $("#main").classList.remove("loading");
      }
    }
  }

  function renderSearch(res) {
    $("#welcome").hidden = true;
    renderAnalysis(res.info);
    renderActiveFilters();
    renderFacets(res.facets || {});
    $("#legend").hidden = !res.results.length;
    const head = $("#results-head");
    head.hidden = false;
    const secs = (res.elapsed_ms / 1000).toFixed(2).replace(".", ",");
    if (!res.results.length) {
      head.innerHTML = "";
      $("#results").innerHTML = noResultsHtml(res);
    } else {
      const sortLbl = { recent: "plus récents d'abord", ancien: "plus anciens d'abord" }[$("#f-sort").value] || "par pertinence";
      head.innerHTML = res.info && res.info.browse
        ? `<b>Derniers messages collectés</b> <span class="muted">· ${plural(res.total_threads, "sujet", "sujets")}</span>`
        : `<b>${plural(res.total_threads, "sujet", "sujets")}</b> <span class="muted">(${plural(res.total_posts, "message correspondant", "messages correspondants")}) · triés ${sortLbl} · ${secs} s${res.capped ? " · limité aux meilleurs résultats" : ""}</span>`
          + `<span class="grow"></span><span class="tr-state" id="tr-state"></span>`;
      $("#results").innerHTML = res.results.map(resultHtml).join("");
    }
    renderPager(res);
  }

  function noResultsHtml(res) {
    const empty = S.stats && !S.stats.posts;
    if (empty) {
      return `<div class="noresult"><h3>La base est vide</h3><p>Lancez une mise à jour (bouton <b>MAJ</b>) pour collecter les forums, puis relancez la recherche.</p>
        <button type="button" class="btn maj" data-maj>Lancer la MAJ</button></div>`;
    }
    const tips = [];
    if (!$("#f-fuzzy").checked) tips.push("activez « Mots approchants »");
    if (!$("#f-translate").checked) tips.push("activez « Traduction »");
    if (FILTERS.some(([, s]) => $(s).value)) tips.push(`<button type="button" class="link" data-reset>retirez les filtres</button>`);
    tips.push("utilisez moins de mots ou des termes plus généraux");
    tips.push("lancez une MAJ pour enrichir la base");
    return `<div class="noresult"><h3>Aucun résultat pour « ${esc(res.info && res.info.query)} »</h3>
      <p>Suggestions : ${tips.join(", ")}.</p></div>`;
  }

  function conceptChip(c) {
    const kind = { vehicle: "véhicule", code: "code / référence", phrase: "expression", word: "mot" }[c.kind] || c.kind;
    const fz = (c.fuzzy || []).length ? `<em title="Orthographes approchantes trouvées dans la base">≈ ${esc(c.fuzzy.join(", "))}</em>` : "";
    const n = Object.values(c.alts || {}).reduce((a, x) => a + x.length, 0);
    return `<span class="concept k-${esc(c.kind)}" title="${esc(kind)}${(c.glossary || []).length ? " · glossaire : " + esc(c.glossary.join(", ")) : ""}">`
      + `${esc(c.label)}${n ? `<small>+${n}</small>` : ""}${fz}</span>`;
  }

  function renderAnalysis(info) {
    const el = $("#analysis");
    if (!info || info.browse || !info.query) { el.hidden = true; el.innerHTML = ""; return; }
    const concepts = info.concepts || [];
    const trs = Object.entries(info.translations || {});
    let h = `<div class="an-line"><span class="an-k">Requête</span>${langBadge(info.lang)}${concepts.map(conceptChip).join("")}`;
    if (info.vehicle) h += `<span class="an-veh">${ICON.car} ${esc(info.vehicle)}</span>`;
    h += "</div>";
    if (trs.length) {
      h += `<div class="an-line"><span class="an-k">Traduite</span>${trs.map(([l, t]) =>
        `<span class="trq">${langBadge(l)} ${esc(t)}</span>`).join("")}</div>`;
    }
    if (info.mt_error && $("#f-translate").checked && (info.languages || []).length) {
      h += `<div class="an-line warn">Traduction automatique momentanément indisponible (${esc(info.mt_error)}) : la recherche multilingue utilise le glossaire technique intégré.</div>`;
    }
    if (info.error) h += `<div class="an-line err">${esc(info.error)}</div>`;
    const det = concepts.filter((c) => Object.keys(c.alts || {}).length || (c.fuzzy || []).length);
    if (det.length) {
      h += `<details class="an-det"><summary>Équivalents recherchés (traductions, synonymes, variantes)</summary><table>`
        + det.map((c) => `<tr><th>${esc(c.label)}</th><td>${Object.entries(c.alts || {}).map(([l, a]) =>
          `<div>${langBadge(l)} ${a.map(esc).join(", ")}</div>`).join("")}${(c.fuzzy || []).length
          ? `<div><span class="lang">≈</span> ${c.fuzzy.map(esc).join(", ")}</div>` : ""}</td></tr>`).join("")
        + "</table></details>";
    }
    el.innerHTML = h;
    el.hidden = false;
  }

  function renderActiveFilters() {
    const el = $("#active-filters");
    const items = [];
    const sel = (s) => $(s).selectedOptions[0] ? $(s).selectedOptions[0].textContent.replace(/\s\(\d[\d\s\u202f]*\)$/, "") : $(s).value;
    if ($("#f-site").value) items.push(["site", "Site : " + sel("#f-site")]);
    if ($("#f-lang").value) items.push(["lang", "Langue : " + langName($("#f-lang").value)]);
    if ($("#f-make").value) items.push(["make", "Marque : " + $("#f-make").value]);
    if ($("#f-from").value) items.push(["date_from", "Depuis le " + fmtDate($("#f-from").value, false)]);
    if ($("#f-to").value) items.push(["date_to", "Jusqu'au " + fmtDate($("#f-to").value, false)]);
    el.innerHTML = items.map(([k, l]) => `<button type="button" class="chip on" data-clear="${k}" title="Retirer ce filtre">${esc(l)} <b>&#215;</b></button>`).join("");
    el.hidden = !items.length;
  }

  function renderFacets(f) {
    const el = $("#facets");
    const groups = [];
    if ((f.sites || []).length > 1 && !$("#f-site").value) groups.push(["Sites", f.sites.map((x) => ["site", x.id, x.name, x.n])]);
    if ((f.langs || []).length > 1 && !$("#f-lang").value) groups.push(["Langues", f.langs.map((x) => ["lang", x.id, langName(x.id), x.n])]);
    if ((f.makes || []).length && !$("#f-make").value) groups.push(["Marques", f.makes.map((x) => ["make", x.id, x.id, x.n])]);
    if ((f.years || []).length > 1 && !$("#f-from").value && !$("#f-to").value) groups.push(["Années", f.years.map((x) => ["year", x.id, x.id, x.n])]);
    if (!groups.length) { el.hidden = true; el.innerHTML = ""; return; }
    el.innerHTML = groups.map(([title, items]) => `<div class="facet"><span class="f-title">${title}</span>`
      + items.map(([k, id, label, n], i) => `<button type="button" class="chip${i >= 10 ? " extra" : ""}" data-facet="${k}" data-val="${esc(id)}" data-label="${esc(label)}">${esc(label)} <small>${nf(n)}</small></button>`).join("")
      + (items.length > 10 ? `<button type="button" class="chip more" data-more>+ ${items.length - 10}</button>` : "")
      + "</div>").join("");
    el.hidden = false;
  }

  function renderPager(res) {
    const el = $("#pager");
    if (!res.pages || res.pages <= 1) { el.hidden = true; el.innerHTML = ""; return; }
    const cur = res.page, n = res.pages;
    const set = new Set([1, n, cur - 2, cur - 1, cur, cur + 1, cur + 2]);
    const list = [...set].filter((x) => x >= 1 && x <= n).sort((a, b) => a - b);
    let h = `<button type="button" class="btn small" data-page="${cur - 1}" ${cur <= 1 ? "disabled" : ""}>&#8249; Précédent</button>`;
    let prev = 0;
    for (const x of list) {
      if (x - prev > 1) h += '<span class="gap">…</span>';
      h += `<button type="button" class="btn small${x === cur ? " primary" : ""}" data-page="${x}">${x}</button>`;
      prev = x;
    }
    h += `<button type="button" class="btn small" data-page="${cur + 1}" ${cur >= n ? "disabled" : ""}>Suivant &#8250;</button>`;
    el.innerHTML = h;
    el.hidden = false;
  }

  function vehicleBadge(v, small) {
    if (!v) return "";
    let label = v.label || [v.make, v.model].filter(Boolean).join(" ");
    if (!label) return "";
    if (v.year && !String(label).includes(String(v.year))) label += " (" + v.year + ")";
    return `<span class="veh${small ? " small" : ""}" title="Véhicule">${ICON.car}${esc(label)}</span>`;
  }

  function tagsHtml(posts) {
    const seen = new Map();
    for (const p of posts) {
      for (const [cat, vals] of Object.entries(p.tags || {})) {
        if (cat === "vehicle") continue;
        for (const v of vals || []) {
          const k = cat + "|" + String(v).toLowerCase();
          if (!seen.has(k)) seen.set(k, [cat, v]);
        }
      }
    }
    return [...seen.values()]
      .sort((a, b) => CAT_ORDER.indexOf(a[0]) - CAT_ORDER.indexOf(b[0]))
      .slice(0, 14)
      .map(([cat, v]) => `<button type="button" class="tag hl-${esc(cat)}" data-search="${esc(v)}" title="${esc(catLabel(cat))} — cliquer pour rechercher">${esc(v)}</button>`)
      .join("");
  }

  function needsTr(lang) { return lang !== "fr"; }

  function postHtml(p, r) {
    if (p.is_title) return "";
    const date = p.date
      ? `<time datetime="${esc(p.date)}" title="${esc(p.date_raw || "")}">${ICON.cal}${esc(fmtDate(p.date))}</time>`
      : (p.date_raw ? `<span>${ICON.cal}${esc(p.date_raw)}</span>` : "");
    const veh = p.vehicle && (!r.vehicle || p.vehicle.label !== r.vehicle.label) ? vehicleBadge(p.vehicle, true) : "";
    return `<div class="post" data-id="${p.id}">
      <div class="p-meta">
        ${p.author ? `<span class="author">${ICON.user}${esc(p.author)}</span>` : ""}${date}
        ${p.lang && p.lang !== r.lang ? langBadge(p.lang) : ""}${veh}
        <span class="grow"></span>
        <a class="p-link" href="${esc(safeUrl(p.url))}" target="_blank" rel="noopener noreferrer">Voir le message ${ICON.ext}</a>
      </div>
      <div class="excerpt"${p.lang ? ` lang="${esc(p.lang)}"` : ""}>${p.excerpt_html}</div>
      <div class="tr-slot" data-key="p${p.id}"></div>
      <div class="p-actions">
        ${p.truncated ? `<button type="button" class="link" data-act="full" data-id="${p.id}">Lire le message complet</button>` : ""}
        ${needsTr(p.lang) ? `<button type="button" class="link" data-act="tr" data-id="${p.id}">${ICON.tr}Traduire en français</button>` : ""}
      </div>
    </div>`;
  }

  function resultHtml(r) {
    const site = r.site || {};
    const date = r.date
      ? `<time datetime="${esc(r.date)}" title="${esc(fmtDate(r.date))} — ${esc(relDate(r.date))}">${ICON.cal}${esc(fmtDate(r.date, false))}</time>`
      : '<span class="muted">date inconnue</span>';
    const partial = r.match_full ? "" : '<span class="badge partial" title="Tous les termes de la recherche ne sont pas présents">correspondance partielle</span>';
    const posts = r.posts.map((p) => postHtml(p, r)).join("");
    return `<article class="result">
      <div class="r-top">
        <a class="site-badge" href="${esc(safeUrl(site.url))}" target="_blank" rel="noopener noreferrer" title="${esc(site.url)}">${ICON.globe}<b>${esc(site.name)}</b><span class="host">${esc(hostOf(site.url))}</span></a>
        ${r.forum ? `<span class="forum" title="Rubrique du forum">${esc(r.forum)}</span>` : ""}
        ${langBadge(r.lang)}
        ${r.replies != null ? `<span class="muted" title="Réponses">${ICON.reply}${nf(r.replies)}</span>` : ""}
        <span class="grow"></span>
        <span class="r-date">${date}</span>
      </div>
      <h3 class="r-title"><a href="${esc(safeUrl(r.url))}" target="_blank" rel="noopener noreferrer">${r.title_html || esc(r.title) || "(sans titre)"}</a></h3>
      <div class="tr-slot" data-key="t${r.thread_id}"></div>
      <div class="r-meta">${vehicleBadge(r.vehicle)}${tagsHtml(r.posts)}${partial}</div>
      ${posts ? `<div class="posts">${posts}</div>` : ""}
      ${r.title_only ? '<div class="note">Sujet réservé aux membres : seul le titre a pu être indexé (renseignez un compte pour ce site).</div>' : ""}
      ${r.more_posts ? `<div class="more">+ ${plural(r.more_posts, "autre message correspondant", "autres messages correspondants")} dans ce sujet — <a href="${esc(safeUrl(r.url))}" target="_blank" rel="noopener noreferrer">ouvrir le sujet</a></div>` : ""}
    </article>`;
  }

  // ------------------------------------------------------------------ traduction des résultats
  function trItems(res) {
    const items = [];
    for (const r of res.results) {
      const tl = r.title_lang || r.lang;
      if (needsTr(tl) && r.title) items.push({ key: "t" + r.thread_id, text: r.title, lang: tl || "auto" });
      for (const p of r.posts) {
        if (!p.is_title && needsTr(p.lang) && p.excerpt) items.push({ key: "p" + p.id, text: p.excerpt, lang: p.lang || "auto" });
      }
    }
    return items;
  }
  function slot(key) { return document.querySelector(`.tr-slot[data-key="${key}"]`); }
  function applyTranslations(chunk, out) {
    const tr = (out && out.translations) || {};
    for (const it of chunk) {
      const el = slot(it.key);
      if (!el) continue;
      const t = tr[it.key];
      if (t) {
        el.innerHTML = `<div class="tr${it.key[0] === "t" ? " tr-title" : ""}"><span class="tr-lbl" title="Traduction automatique en français">FR</span><span>${t.html}</span></div>`;
        const b = document.querySelector(`[data-act="tr"][data-id="${it.key.slice(1)}"]`);
        if (b && it.key[0] === "p") b.remove();
      } else {
        el.innerHTML = "";
      }
    }
  }
  async function translateResults(seq) {
    const items = trItems(S.res);
    if (!items.length) return;
    for (const it of items) {
      const el = slot(it.key);
      if (el) el.innerHTML = '<div class="tr pending"><span class="tr-lbl">FR</span><span>traduction…</span></div>';
    }
    let okCount = 0, err = "";
    for (let i = 0; i < items.length; i += 24) {
      if (seq !== S.seq) return;
      const chunk = items.slice(i, i + 24);
      try {
        const out = await api("/api/translate", { method: "POST", body: { items: chunk, q: S.q } });
        if (seq !== S.seq) return;
        applyTranslations(chunk, out);
        okCount += Object.keys(out.translations || {}).length;
        if (out.error) err = out.error;
      } catch (e) {
        if (seq !== S.seq) return;
        applyTranslations(chunk, null);
        err = e.message;
      }
    }
    const st = $("#tr-state");
    if (st && seq === S.seq) {
      st.innerHTML = okCount ? `${ICON.tr} extraits traduits en français`
        : (err ? `<span class="warn-txt" title="${esc(err)}">${ICON.tr} traduction des extraits indisponible</span>` : "");
    }
  }
  async function translateOne(id, btn) {
    let item = null;
    for (const r of (S.res ? S.res.results : [])) {
      for (const p of r.posts) if (String(p.id) === String(id)) item = { key: "p" + p.id, text: p.excerpt, lang: p.lang || "auto" };
    }
    if (!item) return;
    btn.disabled = true;
    btn.textContent = "Traduction…";
    try {
      const out = await api("/api/translate", { method: "POST", body: { items: [item], q: S.q } });
      if (!out.translations[item.key]) throw new Error(out.error || "aucune traduction (texte déjà en français ?)");
      applyTranslations([item], out);
    } catch (e) {
      btn.disabled = false;
      btn.innerHTML = `${ICON.tr}Traduire en français`;
      toast("Traduction impossible : " + e.message, "warn");
    }
  }

  // ------------------------------------------------------------------ message complet
  async function openPost(id) {
    openModal("m-post");
    const body = $("#post-body");
    $("#m-post-title").textContent = "Message";
    body.innerHTML = '<p class="muted"><span class="spinner"></span> Chargement…</p>';
    try {
      const params = new URLSearchParams({ q: S.q });
      if (!$("#f-translate").checked) params.set("translate", "0");
      const p = await api(`/api/post/${encodeURIComponent(id)}?${params}`);
      const th = p.thread || {};
      const site = th.site || {};
      $("#m-post-title").textContent = th.title || "Message";
      body.innerHTML = `<div class="r-top">
          <a class="site-badge" href="${esc(safeUrl(site.url))}" target="_blank" rel="noopener noreferrer">${ICON.globe}<b>${esc(site.name)}</b><span class="host">${esc(hostOf(site.url))}</span></a>
          ${th.forum ? `<span class="forum">${esc(th.forum)}</span>` : ""}${langBadge(p.lang)}
          <span class="grow"></span>${p.date ? `<span class="r-date">${ICON.cal}${esc(fmtDate(p.date))}</span>` : ""}
        </div>
        <div class="p-meta">${p.author ? `<span class="author">${ICON.user}${esc(p.author)}</span>` : ""}${vehicleBadge(p.vehicle, true)}
          <span class="grow"></span><a class="p-link" href="${esc(safeUrl(p.url))}" target="_blank" rel="noopener noreferrer">Voir sur le forum ${ICON.ext}</a></div>
        <div class="excerpt full"${p.lang ? ` lang="${esc(p.lang)}"` : ""}>${p.excerpt_html}</div>
        <div class="tr-slot" data-key="f${p.id}"></div>
        <div class="p-actions">${needsTr(p.lang) ? `<button type="button" class="btn small" id="full-tr">${ICON.tr} Traduire en français</button>` : ""}</div>`;
      const go = async () => {
        const b = $("#full-tr");
        if (b) { b.disabled = true; b.textContent = "Traduction…"; }
        const item = { key: "f" + p.id, text: p.excerpt, lang: p.lang || "auto" };
        try {
          const out = await api("/api/translate", { method: "POST", body: { items: [item], q: S.q } });
          if (!out.translations[item.key]) throw new Error(out.error || "aucune traduction");
          applyTranslations([item], out);
          if (b) b.remove();
        } catch (e) {
          if (b) { b.disabled = false; b.innerHTML = `${ICON.tr} Traduire en français`; }
          toast("Traduction impossible : " + e.message, "warn");
        }
      };
      const b = $("#full-tr");
      if (b) {
        b.addEventListener("click", go);
        if (S.res && S.res.auto_translate) go();
      }
    } catch (e) {
      body.innerHTML = `<p class="err">Erreur : ${esc(e.message)}</p>`;
    }
  }

  // ------------------------------------------------------------------ accueil
  function showWelcome() {
    for (const id of ["#analysis", "#active-filters", "#facets", "#results-head", "#pager", "#legend"]) $(id).hidden = true;
    $("#results").innerHTML = "";
    S.res = null;
    const st = S.stats || {};
    const el = $("#welcome");
    const ex = `<div class="examples"><span class="muted">Exemples :</span>${EXAMPLES.map((e) =>
      `<button type="button" class="chip" data-search="${esc(e)}">${esc(e)}</button>`).join("")}</div>`;
    if (!st.posts) {
      el.innerHTML = `<div class="hero">
        <h1>Recherche dans les forums d'électronique et de réparation automobile</h1>
        <p class="lead">La base est encore vide. Trois étapes :</p>
        <ol class="steps">
          <li><b>Vérifiez la liste des sites.</b> ${nf(st.sites)} forums sont préchargés (${nf(st.sites_enabled)} actifs).
            Pour les forums qui exigent un compte, renseignez vos identifiants ou cookies de session.
            <div><button type="button" class="btn" data-open-sites>Ouvrir la liste des sites</button></div></li>
          <li><b>Lancez la MAJ.</b> La collecte est progressive et respectueuse des sites (délai entre les pages, robots.txt) :
            chaque MAJ ajoute des pages, les premiers résultats arrivent en quelques minutes.
            <div><button type="button" class="btn maj" data-maj>Lancer la MAJ</button></div></li>
          <li><b>Cherchez en français</b> (ou dans n'importe quelle langue) : la requête est traduite automatiquement
            dans les langues des forums, les résultats sont colorés et traduits en français.</li>
        </ol></div>`;
    } else {
      const langs = (st.languages || []).slice(0, 10).map((l) => `<span class="chip static">${esc(langName(l.lang))} <small>${nf(l.n)}</small></span>`).join("");
      el.innerHTML = `<div class="hero">
        <h1>Recherche dans les forums d'électronique et de réparation automobile</h1>
        <p class="lead"><b>${nf(st.posts)}</b> messages, <b>${nf(st.threads)}</b> sujets${st.last_update ? `, dernière MAJ ${esc(relDate(st.last_update))}` : ""}.</p>
        ${ex}
        ${langs ? `<div class="examples"><span class="muted">Langues :</span>${langs}</div>` : ""}
        <p><button type="button" class="btn" data-browse>Parcourir les derniers messages</button></p>
      </div>`;
    }
    el.hidden = false;
  }

  // ------------------------------------------------------------------ sites
  async function loadSites() {
    S.sites = await api("/api/sites");
    S.sitesLoaded = true;
    const ids = new Set(S.sites.map((s) => s.id));
    for (const id of [...S.sel]) if (!ids.has(id)) S.sel.delete(id);
  }
  function fillSitesFilters() {
    const cats = [...new Set(S.sites.map((s) => s.category || ""))].filter(Boolean).sort((a, b) => a.localeCompare(b, "fr"));
    const keep = (sel, opts, label) => {
      const cur = sel.value;
      sel.innerHTML = `<option value="">${esc(label)}</option>` + opts.map(([v, l]) => `<option value="${esc(v)}">${esc(l)}</option>`).join("");
      sel.value = cur;
    };
    keep($("#s-cat"), cats.map((c) => [c, c]), "Toutes catégories");
    keep($("#s-access"), Object.entries(S.meta.access_types), "Tous les accès");
    keep($("#s-status"), Object.entries(S.meta.status_labels), "Tous les statuts");
    $("#cat-list").innerHTML = cats.map((c) => `<option value="${esc(c)}"></option>`).join("");
  }
  function filteredSites() {
    const txt = $("#s-filter").value.trim().toLowerCase();
    const cat = $("#s-cat").value, acc = $("#s-access").value, st = $("#s-status").value, en = $("#s-enabled").value;
    return S.sites.filter((s) => (!txt || [s.name, s.url, s.access_notes, s.category, s.username].join(" ").toLowerCase().includes(txt))
      && (!cat || s.category === cat) && (!acc || s.access === acc) && (!st || (s.status || "jamais") === st)
      && (en === "" || String(s.enabled) === en));
  }
  function siteRow(s) {
    const st = s.status || "jamais";
    const creds = [];
    if (s.username) creds.push(`<span class="cred" title="Identifiant enregistré${s.has_password ? " (avec mot de passe)" : " (sans mot de passe)"}">${ICON.key}${esc(s.username)}</span>`);
    if (s.has_cookies) creds.push(`<span class="cred" title="Cookies de session enregistrés">${ICON.cookie}${plural(s.cookies_count, "cookie", "cookies")}</span>`);
    return `<tr data-id="${s.id}" class="${s.enabled ? "" : "off"}">
      <td class="c-sel"><input type="checkbox" data-sel="${s.id}"${S.sel.has(s.id) ? " checked" : ""} aria-label="Sélectionner"></td>
      <td class="c-on"><label class="switch" title="${s.enabled ? "Actif : inclus dans la MAJ" : "Inactif"}"><input type="checkbox" data-toggle="${s.id}"${s.enabled ? " checked" : ""}><span></span></label></td>
      <td class="c-site"><div class="s-name">${esc(s.name)} ${langBadge(s.lang)}</div>
        <a class="s-url" href="${esc(safeUrl(s.url))}" target="_blank" rel="noopener noreferrer">${esc(s.url)}</a></td>
      <td class="c-access"><span class="acc acc-${esc(s.access)}" title="${esc(s.access_label)}">${esc(ACCESS_SHORT[s.access] || s.access)}</span>${creds.join("")}
        ${s.access_notes ? `<div class="s-notes" title="${esc(s.access_notes)}">${esc(s.access_notes)}</div>` : ""}</td>
      <td class="c-status"><span class="st st-${cssKey(st)}">${esc(s.status_label || statusLabel(st))}</span>
        ${s.last_update ? `<div class="muted small" title="${esc(fmtDate(s.last_update))}">${esc(relDate(s.last_update))}${s.detected_engine ? " · " + esc(s.detected_engine) : ""}</div>` : ""}
        ${s.status_detail ? `<div class="s-detail" title="${esc(s.status_detail)}">${esc(s.status_detail)}</div>` : ""}</td>
      <td class="num">${nf(s.posts_count)} <span class="muted">msg</span><br><span class="muted">${nf(s.threads_count)} sujets</span></td>
      <td class="c-act"><button type="button" class="btn small" data-sact="edit">Modifier</button><button type="button" class="icon-btn" data-sact="menu" title="Plus d'actions">&#8943;</button></td>
    </tr>`;
  }
  function renderSites() {
    if (!S.sitesLoaded) {
      $("#sites-body").innerHTML = '<tr><td colspan="7" class="muted"><span class="spinner"></span> Chargement…</td></tr>';
      return;
    }
    fillSitesFilters();
    const list = filteredSites();
    $("#sites-count").textContent = `${nf(S.sites.filter((s) => s.enabled).length)} actifs sur ${nf(S.sites.length)}`;
    let h = "", last = null;
    for (const s of list) {
      if ((s.category || "") !== last) {
        last = s.category || "";
        h += `<tr class="cat-row"><td colspan="7">${esc(last || "Sans catégorie")}</td></tr>`;
      }
      h += siteRow(s);
    }
    $("#sites-body").innerHTML = h;
    $("#sites-empty").hidden = list.length > 0;
    updateSelUi();
  }
  function updateSelUi() {
    const n = S.sel.size;
    $("#sel-actions").hidden = !n;
    $("#sel-count").textContent = plural(n, "site sélectionné", "sites sélectionnés");
    const vis = filteredSites();
    $("#sel-all").checked = vis.length > 0 && vis.every((s) => S.sel.has(s.id));
  }
  async function openSites() {
    openModal("m-sites");
    renderSites();
    try { await loadSites(); } catch (e) { toast("Liste des sites indisponible : " + e.message, "err"); }
    renderSites();
  }
  function siteById(id) { return S.sites.find((s) => s.id === Number(id)); }
  function patchSite(s) {
    const i = S.sites.findIndex((x) => x.id === s.id);
    if (i >= 0) S.sites[i] = s; else S.sites.push(s);
  }

  // menu « ⋯ » d'une ligne
  let rowMenu = null;
  function hideRowMenu() { if (rowMenu) { rowMenu.remove(); rowMenu = null; } }
  function showRowMenu(btn, s) {
    hideRowMenu();
    rowMenu = document.createElement("div");
    rowMenu.id = "row-menu";
    rowMenu.className = "menu floating";
    rowMenu.innerHTML = `<button type="button" data-ract="test">Tester l'accès</button>
      <button type="button" data-ract="maj">Mettre à jour ce site</button>
      <a href="${esc(safeUrl(s.url))}" target="_blank" rel="noopener noreferrer">Ouvrir le site</a>
      <hr><button type="button" data-ract="clear">Vider les données collectées</button>
      <button type="button" data-ract="delete" class="danger">Supprimer le site</button>`;
    document.body.appendChild(rowMenu);
    const r = btn.getBoundingClientRect();
    const w = rowMenu.offsetWidth, hgt = rowMenu.offsetHeight;
    rowMenu.style.left = Math.max(8, Math.min(window.innerWidth - w - 8, r.right - w)) + "px";
    rowMenu.style.top = (r.bottom + hgt + 8 > window.innerHeight ? r.top - hgt - 4 : r.bottom + 4) + "px";
    rowMenu.addEventListener("click", async (e) => {
      const a = e.target.closest("[data-ract]");
      if (!a) return;
      hideRowMenu();
      const act = a.dataset.ract;
      if (act === "test") testSite(s.id);
      else if (act === "maj") startUpdate([s.id]);
      else if (act === "clear") {
        if (!confirm(`Vider toutes les données collectées pour « ${s.name} » ? (le site reste dans la liste)`)) return;
        try { await api(`/api/sites/${s.id}/clear`, { method: "POST" }); toast("Données supprimées.", "ok"); await reloadSitesAndStats(); }
        catch (err) { toast(err.message, "err"); }
      } else if (act === "delete") {
        if (!confirm(`Supprimer « ${s.name} » et toutes ses données ?`)) return;
        try { await api(`/api/sites/${s.id}`, { method: "DELETE" }); S.sel.delete(s.id); toast("Site supprimé.", "ok"); await reloadSitesAndStats(); }
        catch (err) { toast(err.message, "err"); }
      }
    });
  }
  async function reloadSitesAndStats() {
    await loadSites();
    if (!$("#m-sites").hidden) renderSites();
    refreshStats();
  }

  async function testSite(id) {
    const s = siteById(id);
    openModal("m-test");
    $("#m-test-title").textContent = "Test d'accès" + (s ? " : " + s.name : "");
    $("#test-body").innerHTML = '<p><span class="spinner"></span> Connexion au site (quelques secondes)…</p>';
    try {
      const r = await api(`/api/sites/${id}/test`, { method: "POST" });
      const cls = r.ok ? "ok" : "ko";
      $("#test-body").innerHTML = `<p class="test-res ${cls}"><b>${r.ok ? "Accès possible" : "Accès impossible"}</b>${r.status ? ` — ${esc(statusLabel(r.status))}` : ""}</p>
        <ol class="test-steps">${(r.steps || []).map((x) => `<li>${esc(x)}</li>`).join("")}</ol>
        ${(r.sample || []).length ? `<p class="muted">Exemples trouvés sur la page :</p><ul class="sample">${r.sample.map((x) => `<li>${esc(x)}</li>`).join("")}</ul>` : ""}`;
    } catch (e) {
      $("#test-body").innerHTML = `<p class="err">Erreur : ${esc(e.message)}</p>`;
    }
  }

  // ------------------------------------------------------------------ formulaire site
  const SITE_TEXT = ["url", "name", "category", "lang", "engine", "access", "access_notes", "username", "login_url",
    "start_urls", "include_rx", "exclude_rx", "max_pages", "delay", "user_agent"];
  function fillSelect(sel, obj) {
    sel.innerHTML = Object.entries(obj).map(([k, v]) => `<option value="${esc(k)}">${esc(v)}</option>`).join("");
  }
  function openSiteForm(site) {
    const f = $("#site-form");
    f.reset();
    fillSelect(f.elements.lang, S.meta.languages);
    fillSelect(f.elements.engine, S.meta.engines);
    fillSelect(f.elements.access, S.meta.access_types);
    f.dataset.id = site ? site.id : "";
    f.dataset.clearPw = "";
    f.dataset.clearCk = "";
    $("#m-site-title").textContent = site ? "Modifier : " + site.name : "Ajouter un site";
    for (const k of SITE_TEXT) {
      const def = { lang: "auto", engine: "auto", access: "libre" }[k] || "";
      f.elements[k].value = site && site[k] != null ? site[k] : def;
    }
    f.elements.enabled.checked = site ? !!site.enabled : true;
    f.elements.respect_robots.checked = site ? !!site.respect_robots : true;
    f.elements.password.value = "";
    f.elements.cookies.value = "";
    f.elements.password.placeholder = site && site.has_password ? "•••••••• (enregistré)" : "";
    $("#pw-note").innerHTML = site && site.has_password
      ? 'Laisser vide pour conserver le mot de passe enregistré. <button type="button" class="link" data-clear-secret="pw">Effacer</button>' : "";
    f.elements.cookies.placeholder = site && site.has_cookies
      ? `${plural(site.cookies_count, "cookie enregistré", "cookies enregistrés")} — laisser vide pour les conserver`
      : "nom=valeur; nom2=valeur2 — ou contenu d'un fichier cookies.txt / export JSON";
    const ckc = $("#ck-clear");
    if (ckc) ckc.remove();
    if (site && site.has_cookies) {
      $("#ck-note").insertAdjacentHTML("beforebegin", '<small id="ck-clear"><button type="button" class="link" data-clear-secret="ck">Effacer les cookies enregistrés</button></small>');
    }
    $("#site-test-btn").hidden = !site;
    $("#site-error").hidden = true;
    $("details.adv", f).open = !!(site && (site.start_urls || site.include_rx || site.exclude_rx || site.max_pages || site.delay || site.user_agent));
    updateAccessUi();
    openModal("m-site");
    setTimeout(() => f.elements[site ? "name" : "url"].focus(), 30);
  }
  function updateAccessUi() {
    const f = $("#site-form");
    const acc = f.elements.access.value;
    const w = $("#access-warn");
    const msg = {
      cloudflare: "Ce site est protégé par un système anti-robot : la collecte automatique sera probablement refusée. L'application le signalera (statut « Protégé anti-robot ») sans contourner la protection.",
      compte: "Renseignez l'identifiant et le mot de passe de votre compte (ou vos cookies de session) : sans compte, seules les parties publiques seront lues.",
      cookies: "Collez vos cookies de session : connectez-vous au forum dans votre navigateur, puis copiez-les ici.",
      abonnement: "Contenu réservé aux abonnés : renseignez les identifiants de votre compte abonné.",
      pro: "Réservé aux professionnels : renseignez les identifiants de votre compte.",
      invitation: "Accès sur invitation : renseignez les identifiants de votre compte une fois inscrit.",
      api: "Lecture via l'API publique du site : aucun compte requis.",
    }[acc];
    w.hidden = !msg;
    w.textContent = msg || "";
    $("#access-fields").classList.toggle("dim", acc === "api");
  }
  async function saveSite(e) {
    e.preventDefault();
    const f = $("#site-form");
    const data = {};
    for (const k of SITE_TEXT) data[k] = f.elements[k].value;
    data.enabled = f.elements.enabled.checked;
    data.respect_robots = f.elements.respect_robots.checked;
    data.password = f.elements.password.value;
    data.cookies = f.elements.cookies.value;
    if (f.dataset.clearPw) data.clear_password = true;
    if (f.dataset.clearCk) data.clear_cookies = true;
    const id = f.dataset.id;
    $("#site-save").disabled = true;
    try {
      const s = id ? await api(`/api/sites/${id}`, { method: "PUT", body: data })
        : await api("/api/sites", { method: "POST", body: data });
      patchSite(s);
      closeModal("m-site");
      toast(id ? "Site enregistré." : `« ${s.name} » ajouté. Cliquez sur MAJ pour le collecter.`, "ok");
      if (!$("#m-sites").hidden) renderSites();
      refreshStats();
    } catch (err) {
      $("#site-error").textContent = err.message;
      $("#site-error").hidden = false;
    } finally {
      $("#site-save").disabled = false;
    }
  }

  async function importSeed() {
    try {
      const r = await api("/api/sites/import-seed", { method: "POST" });
      toast(r.added ? `${plural(r.added, "site ajouté", "sites ajoutés")} depuis la liste fournie.` : "Tous les sites de la liste fournie sont déjà présents.", "ok");
      await reloadSitesAndStats();
    } catch (e) { toast(e.message, "err"); }
  }
  async function importFile(file) {
    try {
      const data = JSON.parse(await file.text());
      const sites = Array.isArray(data) ? data : (data.sites || []);
      const r = await api("/api/sites/import", { method: "POST", body: { sites } });
      toast(`${plural(r.added, "site importé", "sites importés")}${r.errors.length ? ` (${r.errors.length} ignoré(s) : déjà présents ou invalides)` : ""}.`, "ok", 7000);
      await reloadSitesAndStats();
    } catch (e) { toast("Import impossible : " + e.message, "err"); }
  }

  // ------------------------------------------------------------------ réglages
  async function openSettings() {
    let st;
    try { st = await api("/api/settings"); } catch (e) { toast(e.message, "err"); return; }
    const f = $("#settings-form");
    for (const el of f.elements) {
      if (!el.name) continue;
      const v = st[el.name];
      if (el.type === "checkbox") el.checked = !!v;
      else el.value = v == null ? "" : v;
    }
    openModal("m-settings");
  }
  async function saveSettings(e) {
    e.preventDefault();
    const f = $("#settings-form");
    const data = {};
    for (const el of f.elements) {
      if (!el.name) continue;
      data[el.name] = el.type === "checkbox" ? el.checked : el.value;
    }
    try {
      await api("/api/settings", { method: "PUT", body: data });
      closeModal("m-settings");
      toast("Réglages enregistrés.", "ok");
    } catch (err) { toast(err.message, "err"); }
  }

  // ------------------------------------------------------------------ MAJ
  async function startUpdate(ids) {
    try {
      const r = await api("/api/update", { method: "POST", body: ids ? { site_ids: ids } : {} });
      toast(r.message, "ok");
      S.upHidden = false;
      S.upMin = false;
      S.upWasRunning = true;
      pollUpdate();
    } catch (e) {
      if (e.status === 409 && /cours/.test(e.message)) {
        S.upHidden = false;
        pollUpdate();
      }
      toast(e.message, "warn");
    }
  }
  async function pollUpdate() {
    clearTimeout(S.upTimer);
    let st;
    try { st = await api("/api/update/status"); } catch (e) { S.upTimer = setTimeout(pollUpdate, 5000); return; }
    renderUpdate(st);
    if (st.running) {
      S.upWasRunning = true;
      S.upTick += 1;
      if (S.upTick % 5 === 0) {
        refreshStats();
        if (!$("#m-sites").hidden) loadSites().then(renderSites).catch(() => {});
      }
      S.upTimer = setTimeout(pollUpdate, 1500);
    } else if (S.upWasRunning) {
      S.upWasRunning = false;
      onUpdateDone(st);
    }
  }
  function renderMajButton(st) {
    const btn = $("#btn-maj");
    const remote = !st.running && st.remote;
    btn.classList.toggle("running", !!st.running);
    btn.classList.toggle("remote", !!remote);
    $(".lbl", btn).textContent = st.running ? `MAJ ${st.done}/${st.total}` : (remote ? "MAJ (autre poste)" : "MAJ");
    btn.title = st.running ? "Mise à jour en cours — cliquer pour voir l'avancement"
      : (remote || "Relancer la collecte de tous les sites actifs pour mettre à jour la base");
  }
  function renderUpdate(st) {
    renderMajButton(st);
    const panel = $("#update-panel");
    if (!st.started_at || S.upHidden) { panel.hidden = true; return; }
    panel.hidden = false;
    panel.classList.toggle("min", S.upMin);
    $("#up-title").textContent = st.running ? "Mise à jour en cours…" : "Mise à jour terminée";
    $("#up-stop").hidden = !st.running;
    const pct = st.total ? Math.round(100 * st.done / st.total) : 0;
    $("#up-bar").style.width = Math.max(st.running ? 2 : 0, pct) + "%";
    $("#up-summary").innerHTML = `<b>${nf(st.done)}</b>/${nf(st.total)} sites · <b>${nf(st.pages)}</b> pages lues · <b>${nf(st.total_new)}</b> nouveaux messages`;
    const sites = st.sites || [];
    const running = sites.filter((s) => s.state === "en cours");
    const waiting = sites.filter((s) => s.state === "en attente");
    const done = sites.filter((s) => s.state !== "en cours" && s.state !== "en attente");
    const row = (s) => `<div class="up-site"><span class="st st-${cssKey(s.state)}">${esc(statusLabel(s.state))}</span>
      <b>${esc(s.name)}</b> <span class="muted">${nf(s.pages)} p. · ${nf(s.new_posts)} nouv.</span>
      ${s.message ? `<div class="up-msg" title="${esc(s.message)}">${esc(s.message)}</div>` : ""}</div>`;
    $("#up-sites").innerHTML = running.map(row).join("") + done.slice().reverse().map(row).join("")
      + (waiting.length ? `<div class="up-site muted">${plural(waiting.length, "site en attente", "sites en attente")}…</div>` : "");
    const log = $("#up-log");
    const atBottom = log.scrollTop + log.clientHeight >= log.scrollHeight - 10;
    log.textContent = (st.log || []).slice(-80).join("\n");
    if (atBottom) log.scrollTop = log.scrollHeight;
  }
  function onUpdateDone(st) {
    // le panneau se réduit tout seul après quelques secondes (le détail reste consultable)
    setTimeout(() => { if (!S.upWasRunning) { S.upMin = true; $("#update-panel").classList.add("min"); } }, 7000);
    const bad = (st.sites || []).filter((s) => !["ok", "vide", "interrompu"].includes(s.state)).length;
    toast(`MAJ terminée : ${plural(st.total_new, "nouveau message", "nouveaux messages")}${bad ? ` — ${plural(bad, "site à vérifier", "sites à vérifier")} (voir Sites)` : ""}.`, "ok", 8000);
    refreshStats().then(() => {
      if (!$("#welcome").hidden) showWelcome();
      else if (S.res) {
        const h = $("#results-head");
        if (h && !$(".refresh-hint", h)) h.insertAdjacentHTML("beforeend", ' <button type="button" class="link refresh-hint" data-rerun>Nouveaux messages disponibles : relancer la recherche</button>');
      }
    });
    if (!$("#m-sites").hidden) loadSites().then(renderSites).catch(() => {});
    else loadSites().catch(() => {});
  }

  // ------------------------------------------------------------------ dossier des données
  function showDataBanner(msg) {
    $("#data-banner-msg").textContent = msg || "";
    $("#data-banner").hidden = false;
  }
  function hideDataBanner() { $("#data-banner").hidden = true; }
  function fmtSize(n) {
    const u = ["o", "Ko", "Mo", "Go", "To"];
    let v = Number(n || 0);
    let i = 0;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i += 1; }
    return `${v.toLocaleString("fr-FR", { maximumFractionDigits: i ? 1 : 0 })} ${u[i]}`;
  }
  function renderDataCurrent(info) {
    const st = info.stats || {};
    const kind = info.network ? '<span class="dtag net">disque réseau</span>' : (info.exists ? '<span class="dtag">disque local</span>' : "");
    const state = info.ok ? '<span class="st st-ok">accessible</span>' : '<span class="st st-erreur">inaccessible</span>';
    $("#data-current").innerHTML = `
      <div class="dc-row"><span class="dc-k">Dossier utilisé</span>
        <span class="dc-v"><code class="path">${esc(info.path)}</code> ${kind} ${state}</span></div>
      ${info.unc ? `<div class="dc-row"><span class="dc-k">Chemin réseau</span><span class="dc-v"><code class="path">${esc(info.unc)}</code></span></div>` : ""}
      ${info.ok ? `<div class="dc-row"><span class="dc-k">Contenu</span><span class="dc-v">${plural(st.sites || 0, "site", "sites")} · ${plural(st.threads || 0, "sujet", "sujets")} · ${plural(st.posts || 0, "message", "messages")} · ${esc(fmtSize(info.db_size))}</span></div>` : ""}
      ${info.log_file ? `<div class="dc-row muted"><span class="dc-k">Journal du poste</span><span class="dc-v"><code class="path">${esc(info.log_file)}</code></span></div>` : ""}
      ${info.error ? `<div class="form-error">${esc(info.error)}</div>` : ""}
      ${info.env_override ? '<p class="note">La variable d\'environnement AFS_DATA_DIR impose ce dossier sur ce poste.</p>' : ""}
      ${info.remote ? `<p class="note">${esc(info.remote)}</p>` : ""}
      <div class="dc-actions">
        ${info.exists ? '<button type="button" class="btn small" data-dact="open">Ouvrir le dossier</button>' : ""}
        ${info.ok ? "" : '<button type="button" class="btn small" data-dact="retry">Réessayer</button>'}
      </div>`;
    $("#data-default").hidden = !!(info.is_default && info.ok);
  }
  async function openData() {
    openModal("m-data");
    $("#data-check").hidden = true;
    S.dataCheck = null;
    try {
      S.dataInfo = await api("/api/datadir");
      renderDataCurrent(S.dataInfo);
    } catch (e) { $("#data-current").innerHTML = `<div class="form-error">${esc(e.message)}</div>`; }
    $("#data-path").focus();
  }
  async function checkDataPath() {
    const path = $("#data-path").value.trim();
    const box = $("#data-check");
    S.dataCheck = null;
    if (!path) { box.hidden = true; $("#data-path").focus(); return; }
    box.hidden = false;
    box.innerHTML = '<p class="muted working"><span class="spinner"></span> Vérification du dossier…</p>';
    let c;
    try { c = await api("/api/datadir/check", { method: "POST", body: { path } }); } catch (e) {
      box.innerHTML = `<div class="form-error">${esc(e.message)}</div>`;
      return;
    }
    if ($("#data-path").value.trim() !== path) return;   // saisie modifiée entre-temps
    S.dataCheck = c;
    renderDataCheck(c);
  }
  function renderDataCheck(c) {
    const lines = [];
    const actions = [];
    if (c.error) lines.push(`<div class="form-error">${esc(c.error)}</div>`);
    for (const w of c.warnings || []) lines.push(`<p class="note">${esc(w)}</p>`);
    if (c.unc && c.unc !== c.path) {
      actions.push(`<button type="button" class="btn small" data-dact="unc" data-unc="${esc(c.unc)}">Utiliser le chemin réseau ${esc(c.unc)}</button>`);
    }
    if (c.same) lines.push('<p class="ok-txt">C\'est déjà le dossier utilisé par l\'application.</p>');
    else if (c.ok && c.db_exists) {
      const d = c.db || {};
      lines.push(`<p>Ce dossier contient une base AutoForum : <b>${plural(d.sites || 0, "site", "sites")}</b>, `
        + `<b>${plural(d.posts || 0, "message", "messages")}</b>${d.last_update ? `, dernière MAJ ${esc(relDate(d.last_update))}` : ""}.</p>`);
      actions.unshift('<button type="button" class="btn primary" data-dact="use">Utiliser cette base</button>');
    } else if (c.ok) {
      lines.push(`<p>${c.exists ? "Ce dossier ne contient pas encore de base AutoForum." : "Ce dossier n'existe pas encore : il sera créé."}</p>`);
      const cur = S.dataInfo && S.dataInfo.ok ? (S.dataInfo.stats || {}) : null;
      const create = `<button type="button" class="btn${cur ? "" : " primary"}" data-dact="create">Créer une base neuve (forums préchargés)</button>`;
      if (cur) actions.unshift(`<button type="button" class="btn primary" data-dact="copy">Copier la base actuelle ici (${plural(cur.posts || 0, "message", "messages")})</button>`, create);
      else actions.unshift(create);
    }
    const box = $("#data-check");
    box.innerHTML = lines.join("") + (actions.length ? `<div class="dc-actions">${actions.join("")}</div>` : "");
    box.hidden = false;
  }
  async function applyDataDir(mode, path) {
    const box = $("#data-check");
    const label = {
      use: "Ouverture de la base…", create: "Création de la base…", default: "Retour au dossier local…",
      copy: "Copie de la base en cours (cela peut prendre un moment sur le réseau)…",
    }[mode] || "…";
    $$("button", box).forEach((b) => { b.disabled = true; });
    box.hidden = false;
    box.insertAdjacentHTML("beforeend", `<p class="muted working"><span class="spinner"></span> ${esc(label)}</p>`);
    try {
      const info = await api("/api/datadir", { method: "POST", body: { path, mode } });
      S.dataInfo = info;
      renderDataCurrent(info);
      $("#data-path").value = "";
      box.hidden = true;
      hideDataBanner();
      toast(`Dossier des données : ${info.path}`, "ok", 6000);
      for (const w of info.warnings || []) toast(w, "warn", 10000);
      await reloadAll();
    } catch (e) {
      $$("button", box).forEach((b) => { b.disabled = false; });
      const w = $(".working", box);
      if (w) w.remove();
      box.insertAdjacentHTML("beforeend", `<div class="form-error">${esc(e.message)}</div>`);
    }
  }
  async function browseDataDir() {
    const btn = $("#data-browse");
    btn.disabled = true;
    try {
      const r = await api("/api/datadir/browse", { method: "POST", body: { path: $("#data-path").value.trim() } });
      if (r.path) { $("#data-path").value = r.path; checkDataPath(); }
    } catch (e) { toast(e.message, "warn", 7000); } finally { btn.disabled = false; }
  }
  async function retryDataDir() {
    try {
      const info = await api("/api/datadir/retry", { method: "POST" });
      S.dataInfo = info;
      if (!$("#m-data").hidden) renderDataCurrent(info);
      if (info.ok) {
        hideDataBanner();
        toast("Base de données de nouveau accessible.", "ok");
        await reloadAll();
      } else {
        showDataBanner(info.error);
        toast(info.error || "Dossier toujours inaccessible.", "warn", 7000);
      }
    } catch (e) { toast(e.message, "err"); }
  }
  async function reloadAll() {
    S.res = null;
    S.sel.clear();
    try {
      const [stats, filters] = await Promise.all([api("/api/stats"), api("/api/filters")]);
      S.stats = stats;
      S.filtersData = filters;
    } catch (e) { return; }
    renderStats();
    fillFilterSelects();
    showWelcome();
    loadSites().then(() => { if (!$("#m-sites").hidden) renderSites(); }).catch(() => {});
    pollUpdate();
  }

  // ------------------------------------------------------------------ présence et fermeture
  // L'application (serveur local) se ferme d'elle-même quand plus aucune fenêtre ne lui est ouverte.
  const CID = Math.random().toString(36).slice(2) + Date.now().toString(36);
  async function ping() {
    if (S.quitting) return;
    try {
      const r = await fetch(`/api/ping?c=${CID}`, { cache: "no-store" });
      if (!r.ok) throw new Error(String(r.status));
      const st = await r.json();
      S.pingFails = 0;
      if (S.closed) { S.closed = false; $("#closed").hidden = true; }
      if (st.running && !S.upWasRunning) pollUpdate();
      else if (!st.running) renderMajButton({ running: false, remote: st.remote });
    } catch (e) {
      S.pingFails += 1;
      if (S.pingFails >= 2 && !S.closed) {
        showClosed("Connexion perdue avec l'application",
          "AutoForum Search ne répond plus (application fermée ?). Relancez-la depuis son raccourci, puis cliquez sur « Réessayer la connexion ».");
      }
    }
  }
  function showClosed(title, msg) {
    S.closed = true;
    clearTimeout(S.upTimer);
    $("#closed-title").textContent = title;
    $("#closed-msg").textContent = msg;
    $("#closed").hidden = false;
  }
  function startPresence() {
    ping();
    setInterval(ping, 20000);
    const bye = () => {
      if (S.quitting) return; // application déjà fermée
      try {
        fetch("/api/bye", { method: "POST", keepalive: true, headers: { "X-AFS": "1", "Content-Type": "application/json" }, body: JSON.stringify({ c: CID }) });
      } catch (e) { /* ignore */ }
    };
    window.addEventListener("pagehide", bye);
    window.addEventListener("pageshow", (e) => { if (e.persisted) ping(); });
    document.addEventListener("visibilitychange", () => { if (!document.hidden) ping(); });
  }
  async function quitApp() {
    let running = false;
    try { running = !!(await api("/api/update/status")).running; } catch (e) { /* ignore */ }
    if (running && !confirm("Une mise à jour est en cours sur ce poste. L'arrêter et fermer l'application ?")) return;
    S.quitting = true;
    try { await api("/api/quit", { method: "POST" }); } catch (e) { /* déjà fermée */ }
    showClosed("AutoForum Search est fermé",
      "Vous pouvez fermer cette fenêtre. Pour rouvrir l'application, utilisez son raccourci (menu Démarrer ou Bureau).");
    setTimeout(() => { try { window.close(); } catch (e) { /* fenêtre non fermable par script */ } }, 400);
  }

  // ------------------------------------------------------------------ évènements
  function bindEvents() {
    bindModals();
    $("#search-form").addEventListener("submit", (e) => { e.preventDefault(); S.browse = false; doSearch(); });
    const rerun = () => { if ($("#q").value.trim() || S.res) doSearch(); };
    for (const s of ["#f-site", "#f-lang", "#f-make", "#f-sort", "#f-from", "#f-to"]) $(s).addEventListener("change", () => { if (S.res || $("#q").value.trim()) doSearch(); });
    $("#f-translate").addEventListener("change", rerun);
    $("#f-fuzzy").addEventListener("change", rerun);
    $("#btn-reset").addEventListener("click", () => {
      for (const [, s] of FILTERS) $(s).value = "";
      $("#f-sort").value = "pertinence";
      if (S.res) doSearch();
    });
    window.addEventListener("popstate", () => {
      const st = readUrl();
      if (st.has) doSearch({ page: st.page, push: false }); else showWelcome();
    });

    document.addEventListener("click", (e) => {
      const t = e.target;
      const srch = t.closest("[data-search]");
      if (srch) { $("#q").value = srch.dataset.search; S.browse = false; doSearch(); return; }
      if (t.closest("[data-maj]")) { startUpdate(null); return; }
      if (t.closest("[data-open-sites]")) { openSites(); return; }
      if (t.closest("[data-browse]")) { S.browse = true; $("#q").value = ""; doSearch(); return; }
      if (t.closest("[data-reset]")) { $("#btn-reset").click(); return; }
      if (t.closest("[data-rerun]")) { doSearch({ page: S.res ? S.res.page : 1 }); return; }
    });

    $("#results").addEventListener("click", (e) => {
      const b = e.target.closest("[data-act]");
      if (!b) return;
      if (b.dataset.act === "full") openPost(b.dataset.id);
      else if (b.dataset.act === "tr") translateOne(b.dataset.id, b);
    });
    $("#pager").addEventListener("click", (e) => {
      const b = e.target.closest("[data-page]");
      if (b && !b.disabled) doSearch({ page: Number(b.dataset.page) });
    });
    $("#active-filters").addEventListener("click", (e) => {
      const b = e.target.closest("[data-clear]");
      if (!b) return;
      const f = FILTERS.find(([k]) => k === b.dataset.clear);
      if (f) $(f[1]).value = "";
      doSearch();
    });
    $("#facets").addEventListener("click", (e) => {
      if (e.target.closest("[data-more]")) { e.target.closest(".facet").classList.add("expanded"); return; }
      const b = e.target.closest("[data-facet]");
      if (!b) return;
      const k = b.dataset.facet, v = b.dataset.val;
      if (k === "year") { $("#f-from").value = `${v}-01-01`; $("#f-to").value = `${v}-12-31`; }
      else if (k === "site") ensureOption($("#f-site"), v, b.dataset.label);
      else if (k === "lang") ensureOption($("#f-lang"), v, langName(v));
      else if (k === "make") ensureOption($("#f-make"), v, v);
      doSearch();
    });

    // en-tête
    $("#btn-maj").addEventListener("click", async () => {
      if ($("#btn-maj").classList.contains("running")) { S.upHidden = false; S.upMin = false; pollUpdate(); return; }
      startUpdate(null);
    });
    $("#btn-sites").addEventListener("click", openSites);
    $("#btn-settings").addEventListener("click", openSettings);
    $("#btn-help").addEventListener("click", () => openModal("m-help"));
    $("#settings-form").addEventListener("submit", saveSettings);
    $("#btn-data").addEventListener("click", openData);
    $("#btn-quit").addEventListener("click", quitApp);

    // dossier des données
    $("#data-retry").addEventListener("click", retryDataDir);
    $("#data-choose").addEventListener("click", openData);
    $("#data-verify").addEventListener("click", checkDataPath);
    $("#data-browse").addEventListener("click", browseDataDir);
    $("#data-default").addEventListener("click", () => {
      if (confirm("Utiliser le dossier des données local de ce poste (au lieu du dossier actuel) ?")) applyDataDir("default", "");
    });
    $("#data-path").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); checkDataPath(); } });
    $("#data-path").addEventListener("input", () => { $("#data-check").hidden = true; S.dataCheck = null; });
    $("#m-data").addEventListener("click", (e) => {
      const b = e.target.closest("[data-dact]");
      if (!b) return;
      const act = b.dataset.dact;
      if (act === "unc") { $("#data-path").value = b.dataset.unc; checkDataPath(); }
      else if (act === "open") api("/api/datadir/open", { method: "POST" }).catch((err) => toast(err.message, "warn"));
      else if (act === "retry") retryDataDir();
      else applyDataDir(act, (S.dataCheck && S.dataCheck.path) || $("#data-path").value.trim());
    });
    $("#closed-retry").addEventListener("click", async () => {
      S.pingFails = 0;
      S.quitting = false;
      await ping();
      if (!S.closed) location.reload();
    });

    // panneau MAJ
    $("#up-stop").addEventListener("click", async () => {
      try { await api("/api/update/stop", { method: "POST" }); toast("Arrêt demandé : fin des requêtes en cours…", "info"); } catch (e) { toast(e.message, "err"); }
    });
    $("#up-min").addEventListener("click", () => { S.upMin = !S.upMin; $("#update-panel").classList.toggle("min", S.upMin); });
    $("#up-close").addEventListener("click", () => { S.upHidden = true; $("#update-panel").hidden = true; });
    $(".up-head").addEventListener("dblclick", () => { S.upMin = !S.upMin; $("#update-panel").classList.toggle("min", S.upMin); });

    // fenêtre Sites
    $("#btn-add-site").addEventListener("click", () => openSiteForm(null));
    $("#btn-sites-more").addEventListener("click", (e) => { e.stopPropagation(); $("#sites-more-menu").hidden = !$("#sites-more-menu").hidden; });
    $("#sites-more-menu").addEventListener("click", (e) => {
      const b = e.target.closest("[data-act]");
      $("#sites-more-menu").hidden = true;
      if (!b) return;
      if (b.dataset.act === "seed") importSeed();
      else if (b.dataset.act === "file") $("#import-file").click();
    });
    $("#import-file").addEventListener("change", (e) => {
      const file = e.target.files[0];
      if (file) importFile(file);
      e.target.value = "";
    });
    const rs = debounce(renderSites, 150);
    $("#s-filter").addEventListener("input", rs);
    for (const s of ["#s-cat", "#s-access", "#s-status", "#s-enabled"]) $(s).addEventListener("change", renderSites);
    $("#sel-all").addEventListener("change", (e) => {
      for (const s of filteredSites()) { if (e.target.checked) S.sel.add(s.id); else S.sel.delete(s.id); }
      renderSites();
    });
    $("#sel-actions").addEventListener("click", async (e) => {
      const b = e.target.closest("[data-bulk]");
      if (!b) return;
      const ids = [...S.sel];
      if (b.dataset.bulk === "maj") { startUpdate(ids); return; }
      try {
        await api("/api/sites/bulk", { method: "POST", body: { ids, enabled: b.dataset.bulk === "on" } });
        await reloadSitesAndStats();
      } catch (err) { toast(err.message, "err"); }
    });
    $("#sites-body").addEventListener("change", async (e) => {
      const t = e.target;
      if (t.dataset.sel) {
        const id = Number(t.dataset.sel);
        if (t.checked) S.sel.add(id); else S.sel.delete(id);
        updateSelUi();
      } else if (t.dataset.toggle) {
        const id = Number(t.dataset.toggle);
        try {
          const s = await api(`/api/sites/${id}`, { method: "PUT", body: { enabled: t.checked } });
          patchSite(s);
          const tr = t.closest("tr");
          tr.classList.toggle("off", !s.enabled);
          $("#sites-count").textContent = `${nf(S.sites.filter((x) => x.enabled).length)} actifs sur ${nf(S.sites.length)}`;
          if (s.enabled && s.access === "cloudflare") toast(`« ${s.name} » est protégé par un anti-robot : la collecte sera probablement refusée.`, "warn", 7000);
          else if (s.enabled && ["compte", "abonnement", "pro", "invitation", "cookies"].includes(s.access) && !s.username && !s.has_cookies) {
            toast(`« ${s.name} » demande un compte : sans identifiants, seules les parties publiques seront lues.`, "info", 7000);
          }
          refreshStats();
        } catch (err) { t.checked = !t.checked; toast(err.message, "err"); }
      }
    });
    $("#sites-body").addEventListener("click", (e) => {
      const b = e.target.closest("[data-sact]");
      if (!b) return;
      const s = siteById(b.closest("tr").dataset.id);
      if (!s) return;
      if (b.dataset.sact === "edit") openSiteForm(s);
      else if (b.dataset.sact === "menu") { e.stopPropagation(); if (rowMenu) hideRowMenu(); else showRowMenu(b, s); }
    });
    $(".modal-body.flush", $("#m-sites")).addEventListener("scroll", hideRowMenu);

    // formulaire site
    $("#site-form").addEventListener("submit", saveSite);
    $("#site-form").elements.access.addEventListener("change", updateAccessUi);
    $("#site-form").addEventListener("click", (e) => {
      const c = e.target.closest("[data-clear-secret]");
      if (!c) return;
      const f = $("#site-form");
      if (c.dataset.clearSecret === "pw") { f.dataset.clearPw = "1"; f.elements.password.placeholder = "(sera effacé à l'enregistrement)"; }
      else { f.dataset.clearCk = "1"; f.elements.cookies.placeholder = "(seront effacés à l'enregistrement)"; }
      c.replaceWith(document.createTextNode("effacement à l'enregistrement"));
    });
    $("#site-test-btn").addEventListener("click", () => { const id = $("#site-form").dataset.id; if (id) testSite(id); });
  }

  // ------------------------------------------------------------------ démarrage
  async function init() {
    bindEvents();
    startPresence();
    try {
      S.meta = await api("/api/meta");
    } catch (e) {
      $("#welcome").hidden = false;
      $("#welcome").innerHTML = `<div class="hero"><h1>Application injoignable</h1><p class="err">${esc(e.message)}</p><p>Relancez AutoForum Search depuis son raccourci.</p></div>`;
      return;
    }
    renderLegend();
    try {
      const [stats, filters] = await Promise.all([api("/api/stats"), api("/api/filters")]);
      S.stats = stats;
      S.filtersData = filters;
    } catch (e) {
      $("#welcome").hidden = false;
      if (e.data && e.data.datadir_error) {
        $("#welcome").innerHTML = `<div class="hero"><h1>Base de données inaccessible</h1><p class="err">${esc(e.message)}</p>
          <p>Si la base est sur un disque réseau, vérifiez que ce poste y a accès puis cliquez sur « Réessayer » ;
          sinon choisissez un autre dossier des données.</p></div>`;
        openData();
      } else {
        $("#welcome").innerHTML = `<div class="hero"><h1>Erreur</h1><p class="err">${esc(e.message)}</p></div>`;
      }
      return;
    }
    renderStats();
    fillFilterSelects();
    const st = readUrl();
    if (st.has) doSearch({ page: st.page, push: false }); else showWelcome();
    try {
      const up = await api("/api/update/status");
      S.upHidden = !up.running;
      S.upWasRunning = !!up.running;
      renderUpdate(up);
      if (up.running) pollUpdate();
    } catch (e) { /* ignore */ }
    loadSites().catch(() => {});
  }

  document.addEventListener("DOMContentLoaded", init);
})();
