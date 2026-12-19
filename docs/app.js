(() => {
  const ROOT = document.body.dataset.root || ".";
  const CURRENT_THEME = document.body.dataset.theme || "";
  const BATCH = 24;

  // --- Clipboard helper with fallback ---
  async function copyText(text) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        // Fall through to execCommand fallback.
      }
    }
    const prev = document.activeElement;
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    const host = dialog && dialog.open ? dialog : document.body;
    host.appendChild(ta);
    ta.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    ta.remove();
    if (prev && typeof prev.focus === "function") prev.focus({ preventScroll: true });
    return ok;
  }

  document.addEventListener("click", async (event) => {
    const button = event.target.closest("button[data-copy], button[data-copy-arg]");
    if (!button) return;
    const baseInstall = document.body.dataset.install || "";
    const text = button.dataset.copy
      ? document.getElementById(button.dataset.copy)?.textContent || ""
      : `${baseInstall} -s -- ${button.dataset.copyArg || ""}`;
    if (!text) return;
    if (!button.dataset.origLabel) button.dataset.origLabel = button.textContent;
    const ok = await copyText(text);
    button.textContent = ok ? "Copied" : "Select it";
    clearTimeout(Number(button.dataset.timerId || 0));
    button.dataset.timerId = String(
      setTimeout(() => {
        button.textContent = button.dataset.origLabel;
      }, 1600),
    );
  });

  // --- Quick Theme Switcher (per-theme pages) ---
  const switcher = document.getElementById("theme-switcher");
  if (switcher) {
    switcher.addEventListener("change", () => {
      if (switcher.value) location.href = `../${encodeURIComponent(switcher.value)}/`;
    });
  }

  // --- Utilities ---
  function contrastInk(hex) {
    const v = parseInt(hex.replace("#", ""), 16) || 0;
    const ch = (shift) => {
      const s = ((v >> shift) & 255) / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    const l = 0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0);
    return l > 0.34 ? "#0b0b0c" : "#ffffff";
  }

  function paletteGradient(colors) {
    if (!colors || !colors.length) return "";
    const n = colors.length;
    return (
      "linear-gradient(90deg," +
      colors.map((c, i) => `${c} ${(i * 100) / n}% ${((i + 1) * 100) / n}%`).join(",") +
      ")"
    );
  }

  function themeHref(slug) {
    return CURRENT_THEME ? `../${slug}/` : `t/${slug}/`;
  }

  function aetherUrl(rawBase, bpRel) {
    return `aether://apply?external_theme=${encodeURIComponent(`${rawBase}/${bpRel}`)}`;
  }

  // --- Lightbox (<dialog>) ---
  let dialog = null;
  let lbItems = [];
  let lbIndex = 0;

  function ensureDialog() {
    if (dialog) return dialog;
    dialog = document.createElement("dialog");
    dialog.className = "lightbox";
    dialog.setAttribute("aria-label", "Wallpaper inspector");
    dialog.innerHTML = `
      <div class="lb-shell">
        <div class="lb-top">
          <h2 class="lb-title" id="lb-title"></h2>
          <span class="lb-counter" id="lb-counter"></span>
          <button type="button" class="lb-nav-btn" data-lb="prev" aria-label="Previous wallpaper" title="Previous (←)">←</button>
          <button type="button" class="lb-nav-btn" data-lb="next" aria-label="Next wallpaper" title="Next (→)">→</button>
          <button type="button" class="lb-nav-btn" data-lb="close" aria-label="Close" title="Close (Esc)">×</button>
        </div>
        <div class="lb-media"><a id="lb-img-link" target="_blank" rel="noopener"><img id="lb-img" alt="" width="640" height="360"></a></div>
        <div class="lb-body">
          <div class="lb-palette-head">
            <span>Aether 16-colour palette — click any swatch to copy hex</span>
            <span class="lb-status" id="lb-status" aria-live="polite"></span>
          </div>
          <div class="lb-swatches" id="lb-swatches"></div>
          <div class="lb-meta">
            <span>Credit: <a id="lb-credit" target="_blank" rel="noopener"></a></span>
            <div class="lb-themes" id="lb-themes"></div>
          </div>
          <div class="lb-actions">
            <a id="lb-aether" title="Opens Aether with this palette and wallpaper">Open in Aether</a>
            <a id="lb-bp" target="_blank" rel="noopener">Blueprint</a>
            <a id="lb-full" target="_blank" rel="noopener">Full size</a>
          </div>
        </div>
      </div>`;
    document.body.appendChild(dialog);

    dialog.addEventListener("click", async (event) => {
      if (event.target === dialog) {
        dialog.close();
        return;
      }
      const action = event.target.closest("[data-lb]");
      if (action) {
        const kind = action.dataset.lb;
        if (kind === "close") dialog.close();
        if (kind === "prev") stepLightbox(-1);
        if (kind === "next") stepLightbox(1);
        return;
      }
      const swatch = event.target.closest("button.lb-swatch");
      if (swatch) {
        const hex = swatch.dataset.hex;
        const ok = await copyText(hex);
        const status = dialog.querySelector("#lb-status");
        status.textContent = ok ? `Copied ${hex}` : hex;
        dialog.querySelectorAll(".lb-swatch.copied").forEach((el) => el.classList.remove("copied"));
        swatch.classList.add("copied");
        setTimeout(() => swatch.classList.remove("copied"), 1200);
      }
    });

    document.addEventListener("keydown", (event) => {
      if (!dialog || !dialog.open) return;
      if (event.key === "ArrowLeft") {
        event.preventDefault();
        stepLightbox(-1);
      } else if (event.key === "ArrowRight") {
        event.preventDefault();
        stepLightbox(1);
      }
    });

    return dialog;
  }

  function renderLightbox() {
    const item = lbItems[lbIndex];
    if (!item) return;
    const d = ensureDialog();
    d.querySelector("#lb-title").textContent = item.title;
    d.querySelector("#lb-counter").textContent = `${lbIndex + 1} / ${lbItems.length}`;
    const img = d.querySelector("#lb-img");
    img.src = `${ROOT}/p/${item.id}.jpg`;
    img.alt = item.title;
    d.querySelector("#lb-img-link").href = item.url;
    const credit = d.querySelector("#lb-credit");
    credit.textContent = item.credit;
    credit.href = item.creditUrl;
    d.querySelector("#lb-aether").href = item.aether;
    d.querySelector("#lb-bp").href = item.bp;
    d.querySelector("#lb-full").href = item.url;
    d.querySelector("#lb-status").textContent = "";

    const swatches = d.querySelector("#lb-swatches");
    swatches.textContent = "";
    for (const hex of item.colors || []) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "lb-swatch";
      btn.dataset.hex = hex;
      btn.style.background = hex;
      btn.style.color = contrastInk(hex);
      btn.textContent = hex;
      btn.title = `Copy ${hex}`;
      swatches.appendChild(btn);
    }

    const themesEl = d.querySelector("#lb-themes");
    themesEl.textContent = "";
    if (item.themes && item.themes.length) {
      const label = document.createElement("span");
      label.textContent = "Themes:";
      themesEl.appendChild(label);
      for (const [slug, title] of item.themes) {
        const a = document.createElement("a");
        a.href = themeHref(slug);
        a.textContent = title;
        if (slug === CURRENT_THEME) a.className = "current";
        themesEl.appendChild(a);
      }
    }
  }

  function openLightbox(items, index) {
    if (!items || !items.length) return;
    lbItems = items;
    lbIndex = ((index % items.length) + items.length) % items.length;
    const d = ensureDialog();
    renderLightbox();
    if (!d.open) d.showModal();
  }

  function stepLightbox(delta) {
    if (!lbItems.length) return;
    lbIndex = (lbIndex + delta + lbItems.length) % lbItems.length;
    renderLightbox();
  }

  // --- Theme page lightbox bindings (read directly from DOM figures) ---
  if (CURRENT_THEME) {
    const titleBySlug = {};
    if (switcher) {
      for (const opt of switcher.options) titleBySlug[opt.value] = opt.textContent;
    }
    const figures = Array.from(document.querySelectorAll(".grid figure[data-id]"));
    const pageItems = figures.map((fig) => {
      const actions = fig.querySelectorAll(".actions a");
      const credit = fig.querySelector(".credit");
      const styleAttr = fig.querySelector(".palette")?.getAttribute("style") || "";
      const colors = styleAttr.match(/#[0-9a-f]{6}/gi) || [];
      const slugs = (fig.dataset.themes || CURRENT_THEME).split(",").filter(Boolean);
      return {
        id: fig.dataset.id,
        title: fig.querySelector("figcaption strong")?.textContent || "",
        credit: credit?.textContent || "",
        creditUrl: credit?.getAttribute("href") || "",
        aether: actions[0]?.getAttribute("href") || "",
        bp: actions[1]?.getAttribute("href") || "",
        url: actions[2]?.getAttribute("href") || "",
        colors: colors.map((c) => c.toLowerCase()),
        themes: slugs.map((s) => [s, titleBySlug[s] || s]),
      };
    });
    document.addEventListener("click", (event) => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
      const trigger = event.target.closest("[data-lb-open]");
      if (!trigger) return;
      const fig = trigger.closest("figure[data-id]");
      const idx = figures.indexOf(fig);
      if (idx === -1) return;
      event.preventDefault();
      openLightbox(pageItems, idx);
    });
    return;
  }

  // --- Landing Page: Tabs, Instant Search & Browse Wallpapers ---
  const searchInput = document.getElementById("search");
  const directory = document.getElementById("directory");
  const panel = document.getElementById("wallpapers-panel");
  const customSection = document.getElementById("custom-section");
  const stockSection = document.getElementById("stock-section");
  const stockCount = document.getElementById("stock-count");
  const tabButtons = Array.from(document.querySelectorAll(".tab[data-tab]"));
  if (!searchInput || !directory || !panel) return;

  const state = {
    tab: "all",
    query: "",
    subfilter: "all",
    shown: BATCH,
  };

  let catalogPromise = null;
  let catalogData = null;

  function loadCatalog() {
    if (catalogData) return Promise.resolve(catalogData);
    if (!catalogPromise) {
      catalogPromise = fetch(`${ROOT}/catalog.json`)
        .then((r) => {
          if (!r.ok) throw new Error(`HTTP ${r.status}`);
          return r.json();
        })
        .then((data) => {
          // Precompute search haystack per wallpaper for fast instant search.
          const themeMap = data.themes || {};
          for (const w of data.wallpapers || []) {
            const themeNames = w.themes.map((s) => `${s} ${(themeMap[s]?.title || "").toLowerCase()}`).join(" ");
            const catLabel = w.cat === "paintings" ? "paintings painting" : w.cat === "dithering" ? "dithering dither" : "photos art illustration";
            w._haystack = `${w.title} ${w.credit} ${w.artist || ""} ${catLabel} ${w.modes.join(" ")} ${themeNames}`.toLowerCase();
            w._lb = {
              id: w.id,
              title: w.title,
              credit: w.credit,
              creditUrl: w.creditUrl,
              url: w.url,
              bp: `${data.raw}/${w.bp}`,
              aether: aetherUrl(data.raw, w.bp),
              colors: w.colors,
              themes: w.themes.map((s) => [s, themeMap[s]?.title || s]),
            };
          }
          catalogData = data;
          return data;
        });
    }
    return catalogPromise;
  }

  function applyDirectoryFilter() {
    const tab = state.tab;
    if (customSection) {
      let customVisible = 0;
      for (const card of customSection.querySelectorAll(".custom-card")) {
        const show = tab === "all" || tab === "custom" || card.dataset.mode === tab;
        card.hidden = !show;
        if (show) customVisible++;
      }
      customSection.hidden = customVisible === 0;
    }
    if (stockSection) {
      let stockVisible = 0;
      const showStockSection = tab !== "custom";
      for (const card of stockSection.querySelectorAll(".theme-dir-card")) {
        const show = showStockSection && (tab === "all" || card.dataset.mode === tab);
        card.hidden = !show;
        if (show) stockVisible++;
      }
      stockSection.hidden = stockVisible === 0;
      if (stockCount) stockCount.textContent = `${stockVisible} ${stockVisible === 1 ? "theme" : "themes"}`;
    }
  }

  function setActiveTab(tab) {
    state.tab = tab;
    state.shown = BATCH;
    for (const btn of tabButtons) {
      const active = btn.dataset.tab === tab;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
    }
  }

  function createWallpaperCard(w, lbList, idx) {
    const fig = document.createElement("figure");

    const shot = document.createElement("a");
    shot.className = "shot";
    shot.href = w.url;
    shot.addEventListener("click", (e) => {
      if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
      e.preventDefault();
      openLightbox(lbList, idx);
    });
    const img = document.createElement("img");
    img.src = `${ROOT}/p/${w.id}.jpg`;
    img.alt = w.title;
    img.width = 640;
    img.height = 360;
    img.loading = idx < 4 ? "eager" : "lazy";
    img.decoding = "async";
    shot.appendChild(img);
    fig.appendChild(shot);

    const pal = document.createElement("button");
    pal.type = "button";
    pal.className = "palette palette-btn";
    pal.style.background = paletteGradient(w.colors);
    pal.setAttribute("aria-label", `Inspect ${w.title} Aether palette`);
    pal.title = "Inspect 16-colour Aether palette";
    pal.addEventListener("click", () => openLightbox(lbList, idx));
    fig.appendChild(pal);

    const cap = document.createElement("figcaption");
    const strong = document.createElement("strong");
    strong.textContent = w.title;
    const credit = document.createElement("a");
    credit.className = "credit";
    credit.href = w.creditUrl;
    credit.textContent = w.credit;
    cap.append(strong, credit);
    fig.appendChild(cap);

    const themeRow = document.createElement("div");
    themeRow.className = "card-themes";
    for (const [slug, title] of w._lb.themes) {
      const pill = document.createElement("a");
      pill.href = `t/${slug}/`;
      pill.textContent = title;
      themeRow.appendChild(pill);
    }
    fig.appendChild(themeRow);

    const actions = document.createElement("div");
    actions.className = "actions";
    const aether = document.createElement("a");
    aether.href = w._lb.aether;
    aether.textContent = "Open in Aether";
    aether.title = "Opens Aether with this palette and wallpaper";
    const bp = document.createElement("a");
    bp.href = w._lb.bp;
    bp.textContent = "Blueprint";
    const full = document.createElement("a");
    full.href = w.url;
    full.textContent = "Full size";
    actions.append(aether, bp, full);
    fig.appendChild(actions);

    return fig;
  }

  function renderPanel(data) {
    panel.textContent = "";
    const q = state.query.trim().toLowerCase();
    const allWallpapers = data.wallpapers || [];
    const themeEntries = Object.entries(data.themes || {});

    let matchedWallpapers = allWallpapers;
    let matchedThemes = [];

    if (q) {
      const tokens = q.split(/\s+/).filter(Boolean);
      matchedThemes = themeEntries.filter(([slug, t]) => {
        const hay = `${slug} ${t.title} ${t.mode} ${t.custom ? "custom bundled" : "stock"}`.toLowerCase();
        return tokens.every((tok) => hay.includes(tok));
      });
      matchedWallpapers = allWallpapers.filter((w) => tokens.every((tok) => w._haystack.includes(tok)));

      const status = document.createElement("p");
      status.className = "panel-status";
      status.textContent = `${matchedThemes.length} ${matchedThemes.length === 1 ? "theme" : "themes"} and ${matchedWallpapers.length} ${matchedWallpapers.length === 1 ? "wallpaper" : "wallpapers"} matching “${state.query.trim()}”`;
      panel.appendChild(status);

      if (matchedThemes.length) {
        const row = document.createElement("div");
        row.className = "matched-themes";
        for (const [slug, t] of matchedThemes) {
          const pill = document.createElement("a");
          pill.className = "theme-pill";
          pill.href = `t/${slug}/`;
          pill.style.setProperty("--bg", t.bg);
          pill.style.setProperty("--fg", t.fg);
          pill.style.setProperty("--accent", t.accent);
          pill.textContent = t.title;
          const meta = document.createElement("small");
          meta.textContent = `${t.count}`;
          pill.appendChild(meta);
          row.appendChild(pill);
        }
        panel.appendChild(row);
      }

      if (!matchedThemes.length && !matchedWallpapers.length) {
        const empty = document.createElement("div");
        empty.className = "empty-state";
        const p = document.createElement("p");
        p.textContent = `No themes or wallpapers match “${state.query.trim()}”.`;
        const clear = document.createElement("button");
        clear.type = "button";
        clear.className = "btn subtle";
        clear.textContent = "Clear search";
        clear.addEventListener("click", () => {
          searchInput.value = "";
          state.query = "";
          updateView();
          searchInput.focus();
        });
        empty.append(p, clear);
        panel.appendChild(empty);
        return;
      }
    } else {
      const filters = [
        ["all", "All", () => true],
        ["paintings", "Paintings", (w) => w.cat === "paintings"],
        ["dithering", "Dithering", (w) => w.cat === "dithering"],
        ["art", "Photos & Art", (w) => w.cat === "art"],
        ["dark", "Dark", (w) => w.modes.includes("dark")],
        ["light", "Light", (w) => w.modes.includes("light")],
      ];
      const bar = document.createElement("div");
      bar.className = "panel-bar";
      const sub = document.createElement("div");
      sub.className = "subfilters";
      for (const [id, label, pred] of filters) {
        const count = allWallpapers.filter(pred).length;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = `chip${state.subfilter === id ? " active" : ""}`;
        btn.dataset.subfilter = id;
        btn.append(document.createTextNode(label));
        const sp = document.createElement("span");
        sp.textContent = String(count);
        btn.appendChild(sp);
        btn.addEventListener("click", () => {
          state.subfilter = id;
          state.shown = BATCH;
          renderPanel(data);
        });
        sub.appendChild(btn);
      }
      const activePred = filters.find(([id]) => id === state.subfilter)?.[2] || (() => true);
      matchedWallpapers = allWallpapers.filter(activePred);
      bar.appendChild(sub);
      panel.appendChild(bar);
    }

    if (!matchedWallpapers.length) return;

    const lbList = matchedWallpapers.map((w) => w._lb);
    const grid = document.createElement("div");
    grid.className = "grid";
    const visible = matchedWallpapers.slice(0, state.shown);
    visible.forEach((w, idx) => grid.appendChild(createWallpaperCard(w, lbList, idx)));
    panel.appendChild(grid);

    const remaining = matchedWallpapers.length - visible.length;
    if (remaining > 0) {
      const wrap = document.createElement("div");
      wrap.className = "load-more-wrap";
      const more = document.createElement("button");
      more.type = "button";
      more.className = "load-more";
      more.textContent = `Load more (${remaining} remaining)`;
      more.addEventListener("click", () => {
        const start = state.shown;
        state.shown += BATCH;
        const nextSlice = matchedWallpapers.slice(start, state.shown);
        nextSlice.forEach((w, offset) => grid.appendChild(createWallpaperCard(w, lbList, start + offset)));
        const left = matchedWallpapers.length - Math.min(state.shown, matchedWallpapers.length);
        if (left > 0) {
          more.textContent = `Load more (${left} remaining)`;
        } else {
          wrap.remove();
        }
      });
      wrap.appendChild(more);
      panel.appendChild(wrap);
    }
  }

  async function updateView() {
    const showPanel = state.query.trim().length > 0 || state.tab === "wallpapers";
    if (!showPanel) {
      panel.hidden = true;
      directory.hidden = false;
      applyDirectoryFilter();
      return;
    }
    directory.hidden = true;
    panel.hidden = false;
    if (!catalogData) {
      panel.textContent = "";
      const loading = document.createElement("p");
      loading.className = "panel-status";
      loading.textContent = "Loading wallpaper catalog…";
      panel.appendChild(loading);
    }
    try {
      const data = await loadCatalog();
      renderPanel(data);
    } catch {
      panel.textContent = "";
      const err = document.createElement("p");
      err.className = "panel-status";
      err.textContent = "Could not load catalog.json.";
      panel.appendChild(err);
    }
  }

  for (const btn of tabButtons) {
    btn.addEventListener("click", () => {
      if (state.query) {
        searchInput.value = "";
        state.query = "";
      }
      setActiveTab(btn.dataset.tab);
      updateView();
    });
  }

  let searchTimer = 0;
  searchInput.addEventListener("input", () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      state.query = searchInput.value;
      state.shown = BATCH;
      updateView();
    }, 50);
  });

  searchInput.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && searchInput.value) {
      event.preventDefault();
      searchInput.value = "";
      state.query = "";
      state.shown = BATCH;
      updateView();
    }
  });

  document.addEventListener("keydown", (event) => {
    if (event.key !== "/" || event.ctrlKey || event.metaKey || event.altKey) return;
    if (dialog && dialog.open) return;
    const tag = document.activeElement?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    event.preventDefault();
    searchInput.focus();
  });
})();
