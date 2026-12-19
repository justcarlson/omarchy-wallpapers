//! Multi-page static site generator for `docs/`:
//! - `docs/index.html` (compact landing directory + search/browse shell)
//! - `docs/t/<theme>/index.html` (dedicated lightweight per-theme pages)
//! - `docs/style.css` & `docs/app.js` (shared cached assets)
//! - `docs/catalog.json` (lazy-loaded index for search, browse & lightbox)

use crate::build::{COVER, HERO_TILE, PREVIEW, THEME_PREVIEW, hero_grid};
use crate::manifest::{self, RAW_BASE, REPO, Row, SITE};
use crate::model::{Theme, blueprint_path, check_preview_collisions, preview_id, theme_page_path};
use crate::render::{INSTALL, Inputs, aether_link, blueprint_url, escape, plural, theme_aether_link, theme_blueprint_url};
use anyhow::Result;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;

const STYLE: &str = include_str!("site.css");
const SCRIPT: &str = include_str!("site.js");
const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Crect width='16' height='16' rx='3' fill='%23d8a657'/%3E%3Crect x='3' y='9' width='10' height='4' fill='%23282828'/%3E%3C/svg%3E";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    raw: &'static str,
    themes: BTreeMap<String, CatalogTheme>,
    wallpapers: Vec<CatalogWallpaper>,
}

#[derive(Serialize)]
struct CatalogTheme {
    title: String,
    mode: String,
    bg: String,
    fg: String,
    accent: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    custom: bool,
    count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogWallpaper {
    id: String,
    title: String,
    credit: String,
    credit_url: String,
    url: String,
    cat: &'static str,
    modes: Vec<String>,
    bp: String,
    colors: Vec<String>,
    themes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist: Option<&'static str>,
}

struct AssetVersions {
    css: String,
    js: String,
}

pub fn outputs(inputs: &Inputs) -> Result<BTreeMap<PathBuf, String>> {
    check_preview_collisions(&inputs.rows)?;
    let versions = AssetVersions { css: short_hash(STYLE), js: short_hash(SCRIPT) };
    let groups = manifest::by_theme(&inputs.rows);
    let catalog = build_catalog(inputs, &groups);
    let theme_order = ordered_themes(&groups, &inputs.themes);

    // Map each preview id to the ordered list of theme slugs that include it.
    let mut themes_by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for w in &catalog.wallpapers {
        themes_by_id.insert(w.id.clone(), w.themes.clone());
    }

    let mut files = BTreeMap::new();
    files.insert("docs/style.css".into(), STYLE.to_string());
    files.insert("docs/app.js".into(), SCRIPT.to_string());
    files.insert("docs/catalog.json".into(), serde_json::to_string(&catalog)?);
    files.insert("docs/index.html".into(), render_index(inputs, &groups, &catalog, &versions)?);

    for (idx, theme_slug) in theme_order.iter().enumerate() {
        let prev = theme_order[(idx + theme_order.len() - 1) % theme_order.len()];
        let next = theme_order[(idx + 1) % theme_order.len()];
        let html = render_theme_page(
            inputs,
            theme_slug,
            &groups[*theme_slug],
            &theme_order,
            prev,
            next,
            &themes_by_id,
            &versions,
        )?;
        files.insert(theme_page_path(theme_slug), html);
    }
    Ok(files)
}

fn short_hash(text: &str) -> String {
    let hex = format!("{:x}", Sha256::digest(text.as_bytes()));
    hex[..8].to_string()
}

/// Custom themes first (alphabetical), followed by stock themes (alphabetical).
fn ordered_themes<'a>(groups: &BTreeMap<&'a str, Vec<&Row>>, themes: &BTreeMap<String, Theme>) -> Vec<&'a str> {
    let mut order: Vec<&'a str> = groups.keys().copied().filter(|t| themes[*t].custom).collect();
    order.extend(groups.keys().copied().filter(|t| !themes[*t].custom));
    order
}

fn wallpaper_category(row: &Row) -> &'static str {
    if row.source.starts_with("images/dither-") {
        "dithering"
    } else if row.artist().is_some()
        || row.source.starts_with("https://upload.wikimedia.org/")
        || row.origin.as_deref().is_some_and(|o| o.starts_with("https://upload.wikimedia.org/"))
    {
        "paintings"
    } else {
        "art"
    }
}

fn build_catalog(inputs: &Inputs, groups: &BTreeMap<&str, Vec<&Row>>) -> Catalog {
    let mut themes = BTreeMap::new();
    for (slug, rows) in groups {
        let t = &inputs.themes[*slug];
        themes.insert(
            (*slug).to_string(),
            CatalogTheme {
                title: t.title.clone(),
                mode: t.mode.clone(),
                bg: t.background.clone(),
                fg: t.foreground.clone(),
                accent: t.accent.clone(),
                custom: t.custom,
                count: rows.len(),
            },
        );
    }

    let mut by_id: BTreeMap<String, usize> = BTreeMap::new();
    let mut wallpapers: Vec<CatalogWallpaper> = Vec::new();
    for row in &inputs.rows {
        let id = preview_id(&row.sha256).to_string();
        let mode = inputs.themes[&row.theme].mode.clone();
        if let Some(&idx) = by_id.get(&id) {
            let entry = &mut wallpapers[idx];
            if !entry.themes.contains(&row.theme) {
                entry.themes.push(row.theme.clone());
            }
            if !entry.modes.contains(&mode) {
                entry.modes.push(mode);
            }
            continue;
        }
        let blueprint = &inputs.blueprints[&(row.theme.clone(), row.slug().to_string())];
        let credit = row.credit();
        by_id.insert(id.clone(), wallpapers.len());
        wallpapers.push(CatalogWallpaper {
            id,
            title: row.title(),
            credit: credit.label,
            credit_url: credit.url,
            url: row.url(),
            cat: wallpaper_category(row),
            modes: vec![mode],
            bp: blueprint_path(row).display().to_string(),
            colors: blueprint.palette.colors.clone(),
            themes: vec![row.theme.clone()],
            artist: row.artist(),
        });
    }

    Catalog { raw: RAW_BASE, themes, wallpapers }
}

/// Hard-stop CSS `linear-gradient` showing all 16 Aether palette swatches in 1 DOM node.
fn palette_gradient(colors: &[String]) -> String {
    if colors.is_empty() {
        return String::new();
    }
    let n = colors.len() as f64;
    let stops: Vec<String> = colors
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let a = (i as f64 * 100.0) / n;
            let b = ((i + 1) as f64 * 100.0) / n;
            format!("{c} {a}% {b}%")
        })
        .collect();
    format!("linear-gradient(90deg,{})", stops.join(","))
}

/// Choose dark or white ink on top of an accent colour using WCAG relative luminance.
fn contrast_ink(hex: &str) -> &'static str {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let ch = |shift: u32| -> f64 {
        let s = ((v >> shift) & 0xff) as f64 / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0);
    if l > 0.34 { "#0b0b0c" } else { "#ffffff" }
}

fn safe_script_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?.replace('<', "\\u003c"))
}

fn render_index(
    inputs: &Inputs,
    groups: &BTreeMap<&str, Vec<&Row>>,
    catalog: &Catalog,
    versions: &AssetVersions,
) -> Result<String> {
    let (hero_columns, hero_lines) = hero_grid(groups.len());
    let (hero_w, hero_h) = (hero_columns * HERO_TILE.0, hero_lines * HERO_TILE.1);

    let custom_themes: Vec<&str> = groups.keys().copied().filter(|t| inputs.themes[*t].custom).collect();
    let stock_themes: Vec<&str> = groups.keys().copied().filter(|t| !inputs.themes[*t].custom).collect();
    let dark_count = groups.keys().filter(|t| !inputs.themes[**t].light()).count();
    let light_count = groups.keys().filter(|t| inputs.themes[**t].light()).count();
    let unique_count = catalog.wallpapers.len();

    let all_slugs_json = safe_script_json(&groups.keys().copied().collect::<Vec<_>>())?;

    let mut html = String::with_capacity(24_576);
    write!(
        html,
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="theme-color" content="#0d0d0e">
<title>Omarchy Wallpapers</title>
<meta name="description" content="{count} wallpapers ({unique_count} unique) for {themes} Omarchy themes, each matched by Aether with its own 16-colour palette.">
<meta property="og:title" content="Omarchy Wallpapers">
<meta property="og:description" content="{count} wallpapers for {themes} Omarchy themes. One command installs them.">
<meta property="og:image" content="{SITE}/hero.jpg">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" href="{FAVICON}">
<script>(function(){{var t={all_slugs_json};function go(){{var h=location.hash.slice(1);if(h&&t.indexOf(h)!==-1)location.replace("t/"+h+"/");}}go();addEventListener("hashchange",go);}})();</script>
<link rel="stylesheet" href="style.css?v={css_v}">
<script src="app.js?v={js_v}" defer></script>
</head>
<body class="home" data-root="." data-install="{install_attr}">
<header class="top">
  <img class="hero" src="hero.jpg" alt="One wallpaper from each theme in the collection" width="{hero_w}" height="{hero_h}" fetchpriority="high" decoding="async">
  <div class="intro">
    <h1>Omarchy Wallpapers</h1>
    <p class="lede">{count} curated wallpapers ({unique_count} unique) across {themes} Omarchy themes — {custom_count} bundled custom themes and {stock_count} stock sets, each with an Aether palette.</p>
    <div class="command"><code id="install">{INSTALL}</code><button type="button" data-copy="install">Copy</button></div>
    <p class="hint">Installs sets for your installed themes. Press <kbd>Super</kbd> <kbd>Ctrl</kbd> <kbd>Space</kbd> to pick one. Add <code>--themes</code> for the bundled custom themes. <a href="https://github.com/{REPO}">Source on GitHub</a>.</p>
  </div>
</header>
<div class="toolbar">
  <div class="toolbar-inner">
    <div class="search-box">
      <svg class="search-ico" viewBox="0 0 20 20" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="9" cy="9" r="6"/><path d="m14 14 4 4"/></svg>
      <input id="search" type="search" placeholder="Search themes, wallpapers, artists…" aria-label="Search themes and wallpapers" autocomplete="off">
      <kbd class="search-kbd" aria-hidden="true">/</kbd>
    </div>
    <div class="tabs" role="tablist" aria-label="Filter gallery">
      <button type="button" role="tab" class="tab active" aria-selected="true" data-tab="all">All Themes <span>{themes}</span></button>
      <button type="button" role="tab" class="tab" aria-selected="false" data-tab="custom">Custom Themes <span>{custom_count}</span></button>
      <button type="button" role="tab" class="tab" aria-selected="false" data-tab="dark">Dark <span>{dark_count}</span></button>
      <button type="button" role="tab" class="tab" aria-selected="false" data-tab="light">Light <span>{light_count}</span></button>
      <button type="button" role="tab" class="tab" aria-selected="false" data-tab="wallpapers">Browse Wallpapers <span>{unique_count}</span></button>
    </div>
  </div>
</div>
<main class="container">
<div id="directory">
"##,
        count = inputs.rows.len(),
        themes = groups.len(),
        custom_count = custom_themes.len(),
        stock_count = stock_themes.len(),
        css_v = versions.css,
        js_v = versions.js,
        install_attr = escape(INSTALL),
    )
    .unwrap();

    if !custom_themes.is_empty() {
        write!(
            html,
            r#"<section id="custom-section" class="dir-section" aria-labelledby="custom-heading">
  <div class="section-head">
    <div>
      <h2 id="custom-heading">Bundled Custom Themes</h2>
      <p class="section-sub">Complete Omarchy themes with desktop palettes and 24 original dithering wallpapers each.</p>
    </div>
    <button type="button" class="btn subtle" data-copy-arg="--themes">Copy install all {custom_count}</button>
  </div>
  <div class="custom-grid">
"#,
            custom_count = custom_themes.len(),
        )
        .unwrap();

        for name in &custom_themes {
            let t = &inputs.themes[*name];
            let rows = &groups[*name];
            let grad = inputs
                .theme_blueprints
                .get(*name)
                .map(|b| palette_gradient(&b.palette.colors))
                .unwrap_or_default();
            writeln!(
                html,
                r#"<article class="custom-card {mode}" data-theme="{name}" data-mode="{mode}" style="--bg:{bg};--fg:{fg};--accent:{accent};--accent-ink:{ink}"><a class="card-media" href="t/{name}/"><img src="themes/{name}.jpg" alt="{title} on the desktop" width="{w}" height="{h}" loading="eager" decoding="async"></a><div class="palette slim" style="background:{grad}" aria-hidden="true"></div><div class="card-body"><div class="card-head"><h3><a href="t/{name}/">{title}</a></h3><span class="badge">Custom</span><span class="meta">{count}</span></div><div class="card-actions"><a class="btn primary" href="t/{name}/">View set</a><a class="btn" href="{aether}">Open in Aether</a><button type="button" class="btn" data-copy-arg="{name}">Copy install</button></div></div></article>"#,
                mode = t.mode,
                bg = t.background,
                fg = t.foreground,
                accent = t.accent,
                ink = contrast_ink(&t.accent),
                title = escape(&t.title),
                w = THEME_PREVIEW.0,
                h = THEME_PREVIEW.1,
                count = plural(rows.len(), "wallpaper"),
                aether = escape(&theme_aether_link(name)),
            )
            .unwrap();
        }
        html.push_str("  </div>\n</section>\n");
    }

    write!(
        html,
        r#"<section id="stock-section" class="dir-section" aria-labelledby="stock-heading">
  <div class="section-head">
    <div>
      <h2 id="stock-heading">Stock Omarchy Themes</h2>
      <p class="section-sub">Curated wallpaper sets scored by Aether to match each built-in Omarchy theme.</p>
    </div>
    <span class="section-count" id="stock-count">{stock_count} themes</span>
  </div>
  <div class="theme-grid">
"#,
        stock_count = stock_themes.len(),
    )
    .unwrap();

    for name in &stock_themes {
        let t = &inputs.themes[*name];
        let rows = &groups[*name];
        let mode_label = if t.light() { "Light" } else { "Dark" };
        writeln!(
            html,
            r#"<article class="theme-dir-card {mode}" data-theme="{name}" data-mode="{mode}" style="--bg:{bg};--fg:{fg};--accent:{accent};--accent-ink:{ink}"><a class="card-media" href="t/{name}/"><img src="covers/{name}.jpg" alt="{title} wallpapers" width="{w}" height="{h}" loading="lazy" decoding="async"></a><div class="accent-bar" aria-hidden="true"></div><div class="card-body"><div class="card-head"><h3><a href="t/{name}/">{title}</a></h3><span class="mode-pill">{mode_label}</span></div><div class="card-foot"><span class="meta">{count}</span><div class="card-mini-actions"><a class="btn primary" href="t/{name}/">Open</a><button type="button" class="btn" data-copy-arg="{name}" title="Copy install command">Copy</button></div></div></div></article>"#,
            mode = t.mode,
            bg = t.background,
            fg = t.foreground,
            accent = t.accent,
            ink = contrast_ink(&t.accent),
            title = escape(&t.title),
            w = COVER.0,
            h = COVER.1,
            count = plural(rows.len(), "wallpaper"),
        )
        .unwrap();
    }

    write!(
        html,
        r#"  </div>
</section>
</div>
<section id="wallpapers-panel" class="wallpapers-panel" hidden aria-live="polite"></section>
</main>
<footer>
  <p>Images belong to their creators; each card links to its source. Paintings are public domain. <a href="https://github.com/{REPO}#credits">Credits and licences</a>.</p>
  <p>Made for <a href="https://omarchy.org">Omarchy</a>. Palettes by <a href="https://github.com/omacom/aether">Aether</a>.</p>
</footer>
</body>
</html>
"#
    )
    .unwrap();
    Ok(html)
}

#[allow(clippy::too_many_arguments)]
fn render_theme_page(
    inputs: &Inputs,
    name: &str,
    rows: &[&Row],
    theme_order: &[&str],
    prev: &str,
    next: &str,
    themes_by_id: &BTreeMap<String, Vec<String>>,
    versions: &AssetVersions,
) -> Result<String> {
    let t = &inputs.themes[name];
    let title = &t.title;
    let ink = contrast_ink(&t.accent);
    let mode_label = if t.light() { "Light" } else { "Dark" };
    let og_image = if t.custom { format!("{SITE}/themes/{name}.jpg") } else { format!("{SITE}/covers/{name}.jpg") };

    let mut switcher = String::new();
    switcher.push_str(r#"<optgroup label="Bundled Custom Themes">"#);
    for slug in theme_order.iter().filter(|s| inputs.themes[**s].custom) {
        let sel = if *slug == name { " selected" } else { "" };
        write!(switcher, r#"<option value="{slug}"{sel}>{}</option>"#, escape(&inputs.themes[*slug].title)).unwrap();
    }
    switcher.push_str(r#"</optgroup><optgroup label="Stock Omarchy Themes">"#);
    for slug in theme_order.iter().filter(|s| !inputs.themes[**s].custom) {
        let sel = if *slug == name { " selected" } else { "" };
        write!(switcher, r#"<option value="{slug}"{sel}>{}</option>"#, escape(&inputs.themes[*slug].title)).unwrap();
    }
    switcher.push_str("</optgroup>");

    let mut cards = String::with_capacity(rows.len() * 440);
    for (idx, row) in rows.iter().enumerate() {
        let id = preview_id(&row.sha256);
        let bp = &inputs.blueprints[&(row.theme.clone(), row.slug().to_string())];
        let credit = row.credit();
        let row_title = row.title();
        let url = row.url();
        let bp_url = blueprint_url(row);
        let aether = aether_link(row);
        let loading = if idx < 4 { "eager" } else { "lazy" };
        let grad = palette_gradient(&bp.palette.colors);
        let shared = themes_by_id.get(id).map(|v| v.join(",")).unwrap_or_else(|| name.to_string());

        writeln!(
            cards,
            r#"<figure data-id="{id}" data-themes="{shared}"><a class="shot" href="{url_e}" data-lb-open><img src="../../p/{id}.jpg" alt="{title_e}" width="{w}" height="{h}" loading="{loading}" decoding="async"></a><button type="button" class="palette palette-btn" style="background:{grad}" data-lb-open aria-label="Inspect {title_e} palette"></button><figcaption><strong>{title_e}</strong><a class="credit" href="{credit_url_e}">{credit_e}</a></figcaption><div class="actions"><a href="{aether_e}">Open in Aether</a><a href="{bp_url_e}">Blueprint</a><a href="{url_e}">Full size</a></div></figure>"#,
            url_e = escape(&url),
            title_e = escape(&row_title),
            w = PREVIEW.0,
            h = PREVIEW.1,
            credit_url_e = escape(&credit.url),
            credit_e = escape(&credit.label),
            aether_e = escape(&aether),
            bp_url_e = escape(&bp_url),
        )
        .unwrap();
    }

    let custom_card = if t.custom {
        let grad = inputs
            .theme_blueprints
            .get(name)
            .map(|b| palette_gradient(&b.palette.colors))
            .unwrap_or_default();
        format!(
            r#"
  <div class="theme-card">
    <a class="desktop" href="{blueprint}"><img src="../../themes/{name}.jpg" alt="{title} on the desktop" width="{w}" height="{h}" fetchpriority="high" decoding="async"></a>
    <div class="theme-info">
      <p>A custom Omarchy theme bundled in this repository. The installer sets up the theme and all {count} below in one step.</p>
      <div class="palette" style="background:{grad}" aria-hidden="true"></div>
      <div class="actions"><a href="{aether}">Open theme in Aether</a><a href="{blueprint}">Theme blueprint</a></div>
    </div>
  </div>"#,
            title = escape(title),
            w = THEME_PREVIEW.0,
            h = THEME_PREVIEW.1,
            count = plural(rows.len(), "wallpaper"),
            aether = escape(&theme_aether_link(name)),
            blueprint = escape(&theme_blueprint_url(name)),
        )
    } else {
        String::new()
    };

    let custom_badge = if t.custom { r#"<span class="badge">Custom theme</span>"# } else { "" };

    let mut html = String::with_capacity(14_336);
    write!(
        html,
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="theme-color" content="{bg}">
<title>{title_e} — Omarchy Wallpapers</title>
<meta name="description" content="{count} for the {title_e} Omarchy theme, each with its own 16-colour Aether palette.">
<meta property="og:title" content="{title_e} — Omarchy Wallpapers">
<meta property="og:description" content="{count} matched to {title_e} by Aether.">
<meta property="og:image" content="{og_image}">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" href="{FAVICON}">
<link rel="stylesheet" href="../../style.css?v={css_v}">
<script src="../../app.js?v={js_v}" defer></script>
</head>
<body class="theme-page {mode}" data-root="../.." data-theme="{name}" style="--bg:{bg};--fg:{fg};--accent:{accent};--accent-ink:{ink}">
<nav class="theme-nav" aria-label="Theme navigation">
  <div class="theme-nav-inner">
    <a class="nav-back" href="../../">← All Themes</a>
    <div class="nav-center">
      <label class="sr-only" for="theme-switcher">Jump to theme</label>
      <select id="theme-switcher" aria-label="Jump to theme">{switcher}</select>
    </div>
    <div class="nav-pager">
      <a class="nav-step" href="../{prev}/" title="{prev_title}">← <span>{prev_title}</span></a>
      <a class="nav-step" href="../{next}/" title="{next_title}"><span>{next_title}</span> →</a>
    </div>
  </div>
</nav>
<main class="theme-main">
  <header class="theme-head">
    <div class="theme-title-row">
      <h1>{title_e}</h1>
      {custom_badge}<span class="mode-pill">{mode_label}</span>
      <span class="count">{count}</span>
    </div>
    <div class="command small"><code id="install-theme">{INSTALL} -s -- {name}</code><button type="button" data-copy="install-theme">Copy</button></div>
  </header>{custom_card}
  <div class="grid">
{cards}  </div>
</main>
<footer class="theme-footer">
  <p><a href="../../">← Back to all {total_themes} themes</a> · <a href="https://github.com/{REPO}#credits">Credits and licences</a></p>
  <p>Made for <a href="https://omarchy.org">Omarchy</a>. Palettes by <a href="https://github.com/omacom/aether">Aether</a>.</p>
</footer>
</body>
</html>
"##,
        bg = t.background,
        fg = t.foreground,
        accent = t.accent,
        title_e = escape(title),
        count = plural(rows.len(), "wallpaper"),
        css_v = versions.css,
        js_v = versions.js,
        mode = t.mode,
        prev_title = escape(&inputs.themes[prev].title),
        next_title = escape(&inputs.themes[next].title),
        total_themes = theme_order.len(),
    )
    .unwrap();
    Ok(html)
}
