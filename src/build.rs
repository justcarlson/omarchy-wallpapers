//! Slow, local steps: fetch originals, extract Aether palettes, draw previews.
//! These need the images and the `aether` CLI, so CI does not run them.

use crate::manifest::{self, Row};
use crate::model::{
    Blueprint, Palette, Theme, ThemeBlueprint, ThemePalette, blueprint_path, check_preview_collisions, cover_path, preview_path, read_blueprint,
    theme_blueprint_path, theme_preview_path, write_json,
};
use anyhow::{Context, Result, bail, ensure};
use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const PREVIEW: (u32, u32) = (640, 360);
pub const COVER: (u32, u32) = (640, 360);
const COVER_TILE: (u32, u32) = (320, 180);
const MOSAIC_TILE: (u32, u32) = (400, 225);
const MOSAIC_COLUMNS: u32 = 4;
const MOSAIC_GAP: u32 = 12;
pub const HERO_TILE: (u32, u32) = (320, 180);
/// The desktop screenshot of a bundled theme.
pub const THEME_PREVIEW: (u32, u32) = (1280, 720);

/// Columns and lines of the hero: a full rectangle, 6 to 9 tiles wide, when the
/// theme count allows it. 27 themes make 9 by 3.
pub fn hero_grid(count: usize) -> (u32, u32) {
    let count = count.max(1) as u32;
    let columns = (6..=9).rev().find(|c| count % c == 0).unwrap_or(6);
    (columns, count.div_ceil(columns))
}

pub struct Options {
    pub caches: Vec<PathBuf>,
    pub force: bool,
}

/// The image cache the installer uses, followed by any extra caches.
pub fn default_caches() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".cache"));
    vec![cache.join("omarchy-wallpapers")]
}

pub fn run(root: &Path, options: &Options) -> Result<()> {
    let rows = manifest::read(&root.join("wallpapers.tsv"))?;
    manifest::validate(&rows)?;
    check_preview_collisions(&rows)?;
    let themes = read_themes(root, &rows)?;
    write_json(&root.join("themes.json"), &themes)?;

    // Reuse valid blueprints so preview rebuilds never rerun `aether`.
    let stale_blueprints: Vec<&Row> = rows
        .iter()
        .filter(|r| {
            options.force
                || read_blueprint(root, r).map_or(true, |b| b.wallpaper_sha256 != r.sha256 || b.palette.wallpaper_url != r.url())
        })
        .collect();
    eprintln!("{} of {} wallpapers need a blueprint.", stale_blueprints.len(), rows.len());
    for (index, r) in stale_blueprints.iter().enumerate() {
        let original = original(root, r, &options.caches)?;
        let theme = &themes[&r.theme];
        let colors = extract_palette(&original, theme.light())?;
        let blueprint = Blueprint {
            name: format!("{} - {}", theme.title, r.title()),
            palette: Palette {
                colors,
                wallpaper_url: r.url(),
                light_mode: theme.light(),
                mode: theme.mode.clone(),
            },
            timestamp: 0,
            wallpaper_sha256: r.sha256.clone(),
        };
        write_json(&root.join(blueprint_path(r)), &blueprint)?;
        eprintln!("[{:>3}/{}] blueprint {}/{}", index + 1, stale_blueprints.len(), r.theme, r.slug());
    }

    // Encode each unique wallpaper preview once under docs/p/<sha12>.jpg.
    let mut seen_sha = std::collections::HashSet::new();
    let stale_previews: Vec<&Row> = rows
        .iter()
        .filter(|r| seen_sha.insert(r.sha256.as_str()))
        .filter(|r| options.force || !root.join(preview_path(r)).exists())
        .collect();
    eprintln!("{} of {} unique previews need encoding.", stale_previews.len(), seen_sha.len());
    let sources: Vec<(&Row, PathBuf)> = stale_previews
        .iter()
        .map(|r| Ok((*r, original(root, r, &options.caches)?)))
        .collect::<Result<Vec<_>>>()?;
    sources.par_iter().try_for_each(|(r, src)| write_preview(src, &root.join(preview_path(r))))?;

    let groups = manifest::by_theme(&rows);
    for (name, theme) in themes.iter().filter(|(_, t)| t.custom) {
        write_theme_preview(&root.join(format!("custom-themes/{name}/preview.png")), &root.join(theme_preview_path(name)))?;
        write_json(&root.join(theme_blueprint_path(name)), &theme_blueprint(root, name, theme, groups[name.as_str()][0])?)?;
        eprintln!("custom theme {name}");
    }
    groups.par_iter().try_for_each(|(theme, rows)| {
        write_mosaic(root, &themes[*theme], rows)?;
        write_cover(root, &themes[*theme], rows)
    })?;
    write_hero(root, &groups)?;
    Ok(())
}

/// The value of `key = "..."` in a `colors.toml`.
fn toml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        let v = v.trim();
        (k.trim() == key).then(|| v.strip_prefix('"').map_or(v, |rest| rest.split('"').next().unwrap_or(rest)).to_string())
    })
}

/// The Aether blueprint of a bundled theme, from its `colors.toml`. The
/// wallpaper is the theme's first, as an HTTPS URL, so the file holds no local path.
pub fn theme_blueprint(root: &Path, name: &str, theme: &Theme, first: &Row) -> Result<ThemeBlueprint> {
    let path = root.join(format!("custom-themes/{name}/colors.toml"));
    let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let color = |key: &str| -> Result<String> {
        let value = toml_value(&text, key).with_context(|| format!("{}: no {key}", path.display()))?.to_lowercase();
        ensure!(value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit()), "{}: {key} is not #rrggbb", path.display());
        Ok(value)
    };
    let colors = (0..16).map(|i| color(&format!("color{i}"))).collect::<Result<Vec<_>>>()?;
    let extended_colors = ["accent", "background", "foreground", "cursor", "selection_background", "selection_foreground"]
        .into_iter()
        .map(|key| Ok((key.to_string(), color(key)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    Ok(ThemeBlueprint {
        name: theme.title.clone(),
        palette: ThemePalette { colors, extended_colors, wallpaper_url: first.url(), light_mode: theme.light(), mode: theme.mode.clone() },
        timestamp: 0,
    })
}

fn write_theme_preview(original: &Path, out: &Path) -> Result<()> {
    let image = image::ImageReader::open(original)?.with_guessed_format()?.decode().with_context(|| format!("decode {}", original.display()))?;
    write_jpeg(&image.resize_to_fill(THEME_PREVIEW.0, THEME_PREVIEW.1, FilterType::Lanczos3).to_rgb8(), out, 84)
}

/// Each theme's mode and colours from its Omarchy `colors.toml`. A theme
/// bundled in `custom-themes/` is read from there first, so builds work
/// without it installed.
fn read_themes(root: &Path, rows: &[Row]) -> Result<BTreeMap<String, Theme>> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let system = std::env::var_os("OMARCHY_PATH").map(PathBuf::from).unwrap_or_else(|| "/usr/share/omarchy".into());
    let dirs = [root.join("custom-themes"), home.join(".config/omarchy/themes"), system.join("themes")];
    let mut themes = BTreeMap::new();
    for name in manifest::by_theme(rows).keys() {
        let Some(path) = dirs.iter().map(|d| d.join(name).join("colors.toml")).find(|p| p.exists()) else {
            bail!("theme {name} is not installed; install it so its colours can be read");
        };
        let custom = path.starts_with(&dirs[0]);
        let text = std::fs::read_to_string(&path)?;
        let value = |key: &str| toml_value(&text, key);
        let background = value("background").with_context(|| format!("{}: no background", path.display()))?;
        let mode = value("mode").unwrap_or_else(|| if path.with_file_name("light.mode").exists() { "light" } else { "dark" }.into());
        themes.insert(
            name.to_string(),
            Theme {
                title: name.split('-').map(capitalize).collect::<Vec<_>>().join(" "),
                mode,
                foreground: value("foreground").unwrap_or_else(|| "#ffffff".into()),
                accent: value("accent").unwrap_or_else(|| "#888888".into()),
                background,
                custom,
            },
        );
    }
    Ok(themes)
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn sha256(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Find the original by hash in the repository or a cache; download it if missing.
fn original(root: &Path, row: &Row, caches: &[PathBuf]) -> Result<PathBuf> {
    if row.local() {
        let path = root.join(&row.source);
        ensure!(sha256(&path)? == row.sha256, "{}: checksum mismatch", path.display());
        return Ok(path);
    }
    fetch(&row.url(), &row.sha256, caches)
}

/// A file by hash from the first cache that has it, else downloaded into the first cache.
pub fn fetch(url: &str, checksum: &str, caches: &[PathBuf]) -> Result<PathBuf> {
    for cache in caches {
        let path = cache.join(checksum);
        if path.exists() && sha256(&path)? == checksum {
            return Ok(path);
        }
    }
    let cache = &caches[0];
    std::fs::create_dir_all(cache)?;
    let partial = cache.join(format!(".download.{checksum}"));
    // Wikimedia throttles bursts, so space out downloads.
    std::thread::sleep(Duration::from_secs(2));
    let status = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", "--retry", "3"])
        .args(["--user-agent", "omarchy-wallpapers-gallery/1.0", "--output"])
        .arg(&partial)
        .arg(url)
        .status()
        .context("run curl")?;
    ensure!(status.success(), "download failed: {url}");
    ensure!(sha256(&partial)? == checksum, "checksum mismatch for {url}");
    let path = cache.join(checksum);
    std::fs::rename(&partial, &path)?;
    Ok(path)
}

#[derive(serde::Deserialize)]
struct Extracted {
    colors: Vec<String>,
}

/// The 16 colours Aether picks for this image, the same palette `aether --generate` applies.
fn extract_palette(path: &Path, light: bool) -> Result<Vec<String>> {
    let mut command = Command::new("aether");
    command.arg("--extract-palette").arg(path).arg("--json");
    if light {
        command.arg("--light-mode");
    }
    let output = command.output().context("run aether; install it with `omarchy pkg add aether` or from github.com/omacom/aether")?;
    ensure!(output.status.success(), "aether failed on {}: {}", path.display(), String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json = &stdout[stdout.find('{').context("aether printed no JSON")?..];
    let extracted: Extracted = serde_json::from_str(json)?;
    ensure!(extracted.colors.len() == 16, "aether gave {} colours", extracted.colors.len());
    Ok(extracted.colors.into_iter().map(|c| c.to_lowercase()).collect())
}

fn write_jpeg(image: &RgbImage, path: &Path, quality: u8) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let file = std::fs::File::create(path)?;
    image::codecs::jpeg::JpegEncoder::new_with_quality(BufWriter::new(file), quality)
        .encode_image(image)
        .with_context(|| format!("encode {}", path.display()))
}

fn write_preview(original: &Path, out: &Path) -> Result<()> {
    let image = image::ImageReader::open(original)?
        .with_guessed_format()?
        .decode()
        .with_context(|| format!("decode {}", original.display()))?;
    let preview = image.resize_to_fill(PREVIEW.0, PREVIEW.1, FilterType::Lanczos3).to_rgb8();
    write_jpeg(&preview, out, 84)
}

fn hex(color: &str) -> Rgb<u8> {
    let v = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0);
    Rgb([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn tile(root: &Path, row: &Row, size: (u32, u32)) -> Result<RgbImage> {
    let path = root.join(preview_path(row));
    let preview = image::open(&path).with_context(|| format!("open {}", path.display()))?;
    Ok(preview.resize_to_fill(size.0, size.1, FilterType::Lanczos3).to_rgb8())
}

/// A contact sheet per theme, laid out on the theme's own background colour.
fn write_mosaic(root: &Path, theme: &Theme, rows: &[&Row]) -> Result<()> {
    let (w, h) = MOSAIC_TILE;
    let count = rows.len() as u32;
    let lines = count.div_ceil(MOSAIC_COLUMNS);
    let pad = MOSAIC_GAP * 2;
    let width = pad * 2 + MOSAIC_COLUMNS * w + (MOSAIC_COLUMNS - 1) * MOSAIC_GAP;
    let height = pad * 2 + lines * h + (lines - 1) * MOSAIC_GAP;
    let mut sheet = RgbImage::from_pixel(width, height, hex(&theme.background));
    for (i, row) in rows.iter().enumerate() {
        let (col, line) = (i as u32 % MOSAIC_COLUMNS, i as u32 / MOSAIC_COLUMNS);
        let x = pad + col * (w + MOSAIC_GAP);
        let y = pad + line * (h + MOSAIC_GAP);
        imageops::overlay(&mut sheet, &tile(root, row, MOSAIC_TILE)?, x.into(), y.into());
    }
    write_jpeg(&sheet, &root.join(format!("docs/mosaics/{}.jpg", rows[0].theme)), 82)
}

/// A lightweight 2x2 cover card (640x360) for the landing page directory.
fn write_cover(root: &Path, theme: &Theme, rows: &[&Row]) -> Result<()> {
    let (w, h) = COVER_TILE;
    let mut cover = RgbImage::from_pixel(COVER.0, COVER.1, hex(&theme.background));
    for i in 0..4usize {
        let row = rows[i % rows.len()];
        let (col, line) = (i as u32 % 2, i as u32 / 2);
        imageops::overlay(&mut cover, &tile(root, row, COVER_TILE)?, (col * w).into(), (line * h).into());
    }
    write_jpeg(&cover, &root.join(cover_path(&rows[0].theme)), 80)
}

/// One wallpaper per theme, edge to edge: an image stored in this repository
/// if the theme has one, else the first that no earlier theme already shows.
fn write_hero(root: &Path, groups: &BTreeMap<&str, Vec<&Row>>) -> Result<()> {
    let (w, h) = HERO_TILE;
    let (columns, lines) = hero_grid(groups.len());
    let mut hero = RgbImage::from_pixel(columns * w, lines * h, Rgb([12, 12, 12]));
    let mut used = std::collections::HashSet::new();
    for (i, rows) in groups.values().enumerate() {
        let (col, line) = (i as u32 % columns, i as u32 / columns);
        let fresh = |r: &&&Row| !used.contains(&r.sha256);
        let row = rows.iter().filter(|r| r.local()).find(fresh).or_else(|| rows.iter().find(fresh)).unwrap_or(&rows[0]);
        used.insert(row.sha256.clone());
        imageops::overlay(&mut hero, &tile(root, row, HERO_TILE)?, (col * w).into(), (line * h).into());
    }
    write_jpeg(&hero, &root.join("docs/hero.jpg"), 84)
}
