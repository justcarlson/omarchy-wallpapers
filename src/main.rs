//! `gallery`: keeps the wallpaper collection, its previews, Aether blueprints
//! and pages in step with `wallpapers.tsv`.

mod build;
mod manifest;
mod model;
mod render;
mod site;

use anyhow::{Context, Result, bail, ensure};
use manifest::Row;
use model::{
    ThemeBlueprint, blueprint_path, check_preview_collisions, cover_path, preview_path, read_blueprint, theme_blueprint_path, theme_page_path,
    theme_preview_path,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const USAGE: &str = "\
Usage: gallery <command>

  sync <dir> [--cache <dir>]...
                    Copy a curator's manifest (themes.tsv, optional dracula.tsv, images/, optional custom-themes/) into this repository
  build [--force] [--cache <dir>]...
                    Fetch originals, extract Aether palettes, draw previews and mosaics, then render
                    Also draws each bundled custom theme's desktop preview and Aether blueprint
  render            Rebuild README.md, themes/*.md and the docs/ site from the committed data
  check             Verify the manifest, blueprints, previews and pages agree (CI runs this)
";

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::env::current_dir()?;
    ensure!(root.join("wallpapers.tsv").exists() || args.first().map(String::as_str) == Some("sync"), "run gallery from the repository root");
    match args.first().map(String::as_str) {
        Some("sync") => {
            let mut caches = build::default_caches();
            let mut dir = None;
            let mut rest = args[1..].iter();
            while let Some(arg) = rest.next() {
                match arg.as_str() {
                    "--cache" => caches.push(rest.next().context("--cache needs a directory")?.into()),
                    _ if dir.is_none() && !arg.starts_with('-') => dir = Some(PathBuf::from(arg)),
                    _ => bail!(USAGE),
                }
            }
            sync(&root, &dir.context(USAGE)?, &caches)
        }
        Some("build") => {
            let mut options = build::Options { caches: build::default_caches(), force: false };
            let mut rest = args[1..].iter();
            while let Some(arg) = rest.next() {
                match arg.as_str() {
                    "--force" => options.force = true,
                    "--cache" => options.caches.push(rest.next().context("--cache needs a directory")?.into()),
                    _ => bail!(USAGE),
                }
            }
            build::run(&root, &options)?;
            prune(&root)?;
            write_outputs(&root)
        }
        Some("render") => write_outputs(&root),
        Some("check") => check(&root),
        _ => {
            eprint!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn sha256(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Full-size Wikimedia Commons files. Commons answers repeated downloads of
/// these with HTTP 429 and asks clients to use thumbnails, so a painting with
/// no large enough thumbnail is stored in `images/` instead.
fn commons_original(source: &str) -> bool {
    source.starts_with("https://upload.wikimedia.org/") && !source.contains("/thumb/")
}

/// Import the curator's manifests. Dracula rows use the older three-column form.
fn sync(root: &Path, from: &Path, caches: &[PathBuf]) -> Result<()> {
    let mut rows = manifest::read(&from.join("themes.tsv"))?;
    let dracula = from.join("dracula.tsv");
    if dracula.exists() {
        for line in std::fs::read_to_string(&dracula)?.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let [sha256, file, source] = fields[..] else { bail!("dracula.tsv: want 3 fields: {line}") };
            if file.ends_with(".txt") {
                continue; // Licence files; CREDITS.md links them.
            }
            rows.push(Row { theme: "dracula".into(), sha256: sha256.into(), file: format!("curated-{file}"), source: source.into(), origin: None });
        }
    }
    manifest::validate(&rows)?;

    std::fs::create_dir_all(root.join("images"))?;
    for r in rows.iter().filter(|r| r.local()) {
        std::fs::copy(from.join(&r.source), root.join(&r.source)).with_context(|| format!("copy {}", r.source))?;
    }
    for r in rows.iter_mut().filter(|r| commons_original(&r.source)) {
        let stored = format!("images/{}", r.file.strip_prefix("curated-").unwrap_or(&r.file));
        let target = root.join(&stored);
        if !(target.exists() && sha256(&target)? == r.sha256) {
            std::fs::copy(build::fetch(&r.source, &r.sha256, caches)?, &target).with_context(|| format!("store {stored}"))?;
        }
        r.origin = Some(std::mem::replace(&mut r.source, stored));
    }
    manifest::validate(&rows)?;

    let wanted: BTreeSet<&str> = rows.iter().filter(|r| r.local()).map(|r| r.source.as_str()).collect();
    if let Ok(entries) = std::fs::read_dir(root.join("images")) {
        for entry in entries {
            let path = entry?.path();
            let relative = format!("images/{}", path.file_name().unwrap().to_string_lossy());
            if !wanted.contains(relative.as_str()) && !relative.ends_with(".md") {
                std::fs::remove_file(&path)?;
                eprintln!("removed {relative}");
            }
        }
    }

    let custom = sync_custom_themes(root, from, &rows)?;

    let before = manifest::read(&root.join("wallpapers.tsv")).unwrap_or_default();
    let key = |r: &Row| format!("{}/{}/{}", r.theme, r.file, r.sha256);
    let old: BTreeSet<String> = before.iter().map(key).collect();
    let new: BTreeSet<String> = rows.iter().map(key).collect();
    manifest::write(&root.join("wallpapers.tsv"), &rows)?;
    eprintln!(
        "Synced {} wallpapers and {} custom themes: {} added or changed, {} removed. Next: gallery build",
        rows.len(),
        custom,
        new.difference(&old).count(),
        old.difference(&new).count()
    );
    Ok(())
}

/// Copy `<from>/custom-themes/<name>/{colors.toml,preview.png}` into this
/// repository, drop themes the curator removed, and write `custom-themes.tsv`.
/// Returns the number of bundled themes.
fn sync_custom_themes(root: &Path, from: &Path, rows: &[Row]) -> Result<usize> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(from.join("custom-themes")) {
        let mut names = entries.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect::<Result<Vec<_>>>()?;
        names.sort();
        for name in names {
            ensure!(manifest::valid_name(&name), "custom-themes/{name}: theme must be lowercase letters, digits and dashes");
            ensure!(rows.iter().any(|r| r.theme == name), "custom-themes/{name}: the theme has no wallpapers in themes.tsv");
            std::fs::create_dir_all(root.join("custom-themes").join(&name))?;
            for file in manifest::CUSTOM_FILES {
                let to = root.join("custom-themes").join(&name).join(file);
                std::fs::copy(from.join("custom-themes").join(&name).join(file), &to).with_context(|| format!("copy custom-themes/{name}/{file}"))?;
                files.push(manifest::CustomFile::new(&name, file, sha256(&to)?));
            }
        }
    }
    manifest::validate_custom(&files)?;
    let wanted = manifest::custom_themes(&files);
    if let Ok(entries) = std::fs::read_dir(root.join("custom-themes")) {
        for entry in entries {
            let path = entry?.path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !wanted.contains(&name) {
                if path.is_dir() { std::fs::remove_dir_all(&path)? } else { std::fs::remove_file(&path)? }
                eprintln!("removed custom-themes/{name}");
            }
        }
    }
    manifest::write_custom(&root.join("custom-themes.tsv"), &files)?;
    Ok(wanted.len())
}

/// Generated files that the manifest no longer names.
fn orphans(root: &Path, rows: &[Row], custom: &BTreeSet<String>) -> Result<Vec<PathBuf>> {
    let mut wanted: BTreeSet<PathBuf> = BTreeSet::new();
    for theme in custom {
        wanted.insert(theme_preview_path(theme));
        wanted.insert(theme_blueprint_path(theme));
        for file in manifest::CUSTOM_FILES {
            wanted.insert(format!("custom-themes/{theme}/{file}").into());
        }
    }
    for r in rows {
        wanted.insert(blueprint_path(r));
        wanted.insert(preview_path(r));
    }
    for theme in manifest::by_theme(rows).keys() {
        wanted.insert(format!("docs/mosaics/{theme}.jpg").into());
        wanted.insert(cover_path(theme));
        wanted.insert(theme_page_path(theme));
        wanted.insert(format!("themes/{theme}.md").into());
    }
    let mut found = Vec::new();
    for dir in ["blueprints", "docs/previews", "docs/p", "docs/covers", "docs/mosaics", "docs/themes", "docs/t", "themes", "custom-themes"] {
        walk(root, &root.join(dir), &mut found)?;
    }
    Ok(found.into_iter().filter(|p| !wanted.contains(p)).collect())
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            walk(root, &path, out)?;
        } else {
            out.push(path.strip_prefix(root)?.to_path_buf());
        }
    }
    Ok(())
}

fn prune(root: &Path) -> Result<()> {
    let rows = manifest::read(&root.join("wallpapers.tsv"))?;
    let custom = manifest::custom_themes(&manifest::read_custom(&root.join("custom-themes.tsv"))?);
    for path in orphans(root, &rows, &custom)? {
        std::fs::remove_file(root.join(&path))?;
        eprintln!("removed {}", path.display());
    }
    for dir in ["docs/previews", "docs/t"] {
        remove_empty_dirs(&root.join(dir))?;
    }
    Ok(())
}

fn remove_empty_dirs(dir: &Path) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            remove_empty_dirs(&path)?;
        }
    }
    if std::fs::read_dir(dir)?.next().is_none() {
        std::fs::remove_dir(dir)?;
    }
    Ok(())
}

fn write_outputs(root: &Path) -> Result<()> {
    let inputs = render::load(root)?;
    for (path, text) in render::outputs(root, &inputs)? {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap())?;
        if std::fs::read_to_string(&path).ok().as_deref() != Some(&text) {
            std::fs::write(&path, text)?;
            eprintln!("wrote {}", path.strip_prefix(root)?.display());
        }
    }
    Ok(())
}

/// Bundled themes: files match `custom-themes.tsv`, the blueprint is current
/// and safe to publish, and the desktop preview exists.
fn check_custom_themes(root: &Path, inputs: &render::Inputs, files: &[manifest::CustomFile], custom: &BTreeSet<String>, problems: &mut Vec<String>) {
    for f in files {
        if sha256(&root.join(&f.source)).ok().as_deref() != Some(f.sha256.as_str()) {
            problems.push(format!("{}: missing or does not match its SHA-256 in custom-themes.tsv", f.source));
        }
    }
    for (name, theme) in &inputs.themes {
        if theme.custom != custom.contains(name) {
            problems.push(format!("{name}: themes.json custom flag disagrees with custom-themes.tsv; run gallery build"));
        }
    }
    for name in custom {
        let Some(theme) = inputs.themes.get(name) else {
            problems.push(format!("{name}: bundled theme has no wallpapers in wallpapers.tsv"));
            continue;
        };
        if !root.join(theme_preview_path(name)).exists() {
            problems.push(format!("{name}: no desktop preview; run gallery build"));
        }
        let path = root.join(theme_blueprint_path(name));
        let Some(blueprint) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<ThemeBlueprint>(&t).ok()) else {
            problems.push(format!("{name}: no readable theme blueprint; run gallery build"));
            continue;
        };
        let palette = &blueprint.palette;
        let hex = |c: &String| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if palette.colors.len() != 16 || !palette.colors.iter().chain(palette.extended_colors.values()).all(hex) {
            problems.push(format!("{name}: theme blueprint needs 16 lowercase #rrggbb colours and valid extended colours"));
        }
        if !palette.wallpaper_url.starts_with("https://") {
            problems.push(format!("{name}: theme blueprint wallpaperUrl must be an HTTPS URL"));
        }
        if palette.mode != theme.mode || palette.light_mode != theme.light() {
            problems.push(format!("{name}: theme blueprint mode does not match the theme"));
        }
        let first = inputs.rows.iter().find(|r| &r.theme == name);
        if first.map(|r| build::theme_blueprint(root, name, theme, r)).and_then(Result::ok).map(|b| (b.palette.colors, b.palette.extended_colors, b.palette.wallpaper_url))
            != Some((palette.colors.clone(), palette.extended_colors.clone(), palette.wallpaper_url.clone()))
        {
            problems.push(format!("{name}: theme blueprint is stale; run gallery build"));
        }
    }
}

fn check(root: &Path) -> Result<()> {
    let inputs = render::load(root)?;
    let mut problems = Vec::new();
    if let Err(err) = check_preview_collisions(&inputs.rows) {
        problems.push(err.to_string());
    }
    for r in &inputs.rows {
        let at = format!("{}/{}", r.theme, r.file);
        if r.local() && sha256(&root.join(&r.source)).ok().as_deref() != Some(r.sha256.as_str()) {
            problems.push(format!("{at}: {} is missing or does not match its SHA-256", r.source));
        }
        let blueprint = read_blueprint(root, r)?;
        if blueprint.wallpaper_sha256 != r.sha256 || blueprint.palette.wallpaper_url != r.url() {
            problems.push(format!("{at}: blueprint is stale; run gallery build"));
        }
        let colors = &blueprint.palette.colors;
        if colors.len() != 16 || !colors.iter().all(|c| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())) {
            problems.push(format!("{at}: blueprint palette must be 16 #rrggbb colours"));
        }
        if blueprint.palette.light_mode != inputs.themes[&r.theme].light() {
            problems.push(format!("{at}: blueprint mode does not match the theme"));
        }
        if !root.join(preview_path(r)).exists() {
            problems.push(format!("{at}: no preview; run gallery build"));
        }
    }
    for theme in manifest::by_theme(&inputs.rows).keys() {
        if !root.join(format!("docs/mosaics/{theme}.jpg")).exists() {
            problems.push(format!("{theme}: no mosaic; run gallery build"));
        }
        if !root.join(cover_path(theme)).exists() {
            problems.push(format!("{theme}: no cover; run gallery build"));
        }
    }
    let custom_files = manifest::read_custom(&root.join("custom-themes.tsv"))?;
    let custom = manifest::custom_themes(&custom_files);
    check_custom_themes(root, &inputs, &custom_files, &custom, &mut problems);
    for path in orphans(root, &inputs.rows, &custom)? {
        problems.push(format!("{}: not in the manifest", path.display()));
    }
    for (path, text) in render::outputs(root, &inputs)? {
        if std::fs::read_to_string(root.join(&path)).ok().as_deref() != Some(text.as_str()) {
            problems.push(format!("{}: out of date; run gallery render", path.display()));
        }
    }
    if !problems.is_empty() {
        for p in &problems {
            eprintln!("{p}");
        }
        bail!("{} problems", problems.len());
    }
    println!(
        "{} wallpapers across {} themes ({} bundled) check out.",
        inputs.rows.len(),
        manifest::by_theme(&inputs.rows).len(),
        custom.len()
    );
    Ok(())
}
