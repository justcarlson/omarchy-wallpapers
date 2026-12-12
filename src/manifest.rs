//! `wallpapers.tsv`: one row per wallpaper per theme.
//!
//! Columns: theme, SHA-256, installed file name, source, and an optional
//! origin. The source is an HTTPS URL or a path under `images/` in this
//! repository. The origin is where a stored image came from, for credits.

use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

pub const REPO: &str = "justcarlson/omarchy-wallpapers";
pub const RAW_BASE: &str = "https://raw.githubusercontent.com/justcarlson/omarchy-wallpapers/main";
pub const SITE: &str = "https://justcarlson.github.io/omarchy-wallpapers";

pub const HEADER: &str = "# theme\tsha256\tfile\tsource\torigin\n\
# Generated from the curator's manifest. Edit upstream, then run `gallery sync`.\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub theme: String,
    pub sha256: String,
    pub file: String,
    pub source: String,
    pub origin: Option<String>,
}

/// Painters whose public-domain works are in the collection, by file prefix.
const ARTISTS: &[(&str, &str)] = &[
    ("alexandre-cabanel-", "Alexandre Cabanel"),
    ("john-martin-", "John Martin"),
    ("sargent-", "John Singer Sargent"),
];

const SMALL_WORDS: &[&str] = &["a", "an", "and", "at", "by", "for", "in", "of", "on", "or", "the", "to", "with"];

pub struct Credit {
    pub label: String,
    pub url: String,
}

impl Row {
    /// The file name without `curated-` and the extension. Unique per theme.
    pub fn slug(&self) -> &str {
        let stem = self.file.rsplit_once('.').map_or(self.file.as_str(), |(s, _)| s);
        stem.strip_prefix("curated-").unwrap_or(stem)
    }

    /// The HTTPS URL to fetch. `images/` rows resolve against this repository.
    pub fn url(&self) -> String {
        if self.source.starts_with("https://") {
            self.source.clone()
        } else {
            format!("{RAW_BASE}/{}", self.source)
        }
    }

    pub fn local(&self) -> bool {
        !self.source.starts_with("https://")
    }

    pub fn artist(&self) -> Option<&'static str> {
        ARTISTS.iter().find(|(prefix, _)| self.slug().starts_with(prefix)).map(|(_, name)| *name)
    }

    /// Where the image came from: its origin if stored here, else its source.
    fn provenance(&self) -> &str {
        self.origin.as_deref().unwrap_or(&self.source)
    }

    /// The GitHub owner and repository for a raw.githubusercontent.com source.
    fn github(&self) -> Option<(&str, &str, &str)> {
        let rest = self.provenance().strip_prefix("https://raw.githubusercontent.com/")?;
        let mut parts = rest.splitn(4, '/');
        Some((parts.next()?, parts.next()?, rest))
    }

    pub fn title(&self) -> String {
        let mut words = self.slug();
        // Strip a leading `NN-` ordering prefix.
        if let [a, b, b'-', ..] = words.as_bytes() {
            if a.is_ascii_digit() && b.is_ascii_digit() {
                words = &words[3..];
            }
        }
        if let Some((prefix, _)) = ARTISTS.iter().find(|(p, _)| words.starts_with(p)) {
            words = &words[prefix.len()..];
        } else if let Some((owner, _, _)) = self.github() {
            let owner: String = owner.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            words = words.strip_prefix(&format!("{owner}-")).unwrap_or(words);
        }
        title_case(words)
    }

    pub fn credit(&self) -> Credit {
        if let Some((owner, repo, rest)) = self.github() {
            let mut parts = rest.splitn(4, '/');
            let (_, _, commit, path) = (parts.next(), parts.next(), parts.next().unwrap_or("main"), parts.next().unwrap_or(""));
            return Credit {
                label: format!("{owner}/{repo}"),
                url: format!("https://github.com/{owner}/{repo}/blob/{commit}/{path}"),
            };
        }
        if self.provenance().starts_with("https://upload.wikimedia.org/") {
            let name = commons_file_name(self.provenance());
            return Credit {
                label: self.artist().map_or("Wikimedia Commons".into(), |a| format!("{a}, Wikimedia Commons")),
                url: format!("https://commons.wikimedia.org/wiki/File:{name}"),
            };
        }
        if self.local() && self.origin.is_none() {
            return Credit {
                label: self.artist().map_or("This repository".into(), |a| format!("{a}, restored here")),
                url: format!("https://github.com/{REPO}/blob/main/{}", self.source),
            };
        }
        Credit { label: host(self.provenance()).to_string(), url: self.provenance().to_string() }
    }
}

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or(url)
}

/// `…/commons/thumb/0/04/Name.jpg/3840px-Name.jpg` and `…/commons/a/ad/Name.jpg` both give `Name.jpg`.
fn commons_file_name(url: &str) -> String {
    let after = url.split("/commons/").nth(1).unwrap_or(url);
    let parts: Vec<&str> = after.split('/').collect();
    let name = if parts.first() == Some(&"thumb") { parts.get(3) } else { parts.get(2) };
    name.copied().unwrap_or(after).to_string()
}

fn title_case(words: &str) -> String {
    let words: Vec<&str> = words.split(['-', '_']).filter(|w| !w.is_empty()).collect();
    let last = words.len().saturating_sub(1);
    words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            if i != 0 && i != last && SMALL_WORDS.contains(w) {
                return (*w).to_string();
            }
            let mut chars = w.chars();
            chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse(text: &str) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let (theme, sha256, file, source, origin) = match fields[..] {
            [t, s, f, src] => (t, s, f, src, None),
            [t, s, f, src, o] => (t, s, f, src, Some(o.to_string())),
            _ => bail!("line {}: want 4 or 5 tab-separated fields, got {}", index + 1, fields.len()),
        };
        rows.push(Row { theme: theme.into(), sha256: sha256.into(), file: file.into(), source: source.into(), origin });
    }
    Ok(rows)
}

pub fn read(path: &Path) -> Result<Vec<Row>> {
    parse(&std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?)
}

pub fn write(path: &Path, rows: &[Row]) -> Result<()> {
    let mut text = HEADER.to_string();
    for r in rows {
        text.push_str(&format!("{}\t{}\t{}\t{}", r.theme, r.sha256, r.file, r.source));
        if let Some(origin) = &r.origin {
            text.push_str(&format!("\t{origin}"));
        }
        text.push('\n');
    }
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

/// Rules every manifest must meet. The installer and the gallery rely on them.
pub fn validate(rows: &[Row]) -> Result<()> {
    ensure!(!rows.is_empty(), "manifest is empty");
    let mut seen = HashSet::new();
    let mut slugs = HashSet::new();
    for r in rows {
        let at = format!("{}/{}", r.theme, r.file);
        ensure!(valid_name(&r.theme), "{at}: theme must be lowercase letters, digits and dashes");
        ensure!(r.sha256.len() == 64 && r.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{at}: bad SHA-256");
        ensure!(r.file.starts_with("curated-") && !r.file.contains('/'), "{at}: file must start with curated- and have no slash");
        let ext = r.file.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        ensure!(matches!(ext, "jpg" | "jpeg" | "png" | "webp"), "{at}: unsupported image type");
        ensure!(seen.insert(at.clone()), "{at}: duplicate row");
        ensure!(slugs.insert(format!("{}/{}", r.theme, r.slug())), "{at}: two files share a name");
        if r.local() {
            ensure!(r.source.starts_with("images/") && !r.source.contains(".."), "{at}: local source must be under images/");
        } else {
            ensure!(r.source.starts_with("https://") && !r.source.contains(char::is_whitespace), "{at}: source must be an HTTPS URL");
        }
        if let Some(origin) = &r.origin {
            ensure!(r.local(), "{at}: only images stored here have an origin");
            ensure!(origin.starts_with("https://") && !origin.contains(char::is_whitespace), "{at}: origin must be an HTTPS URL");
        }
    }
    Ok(())
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub const CUSTOM_HEADER: &str = "# theme\tsha256\tfile\tsource\n\
# Generated from the curator's manifest. Edit upstream, then run `gallery sync`.\n";

/// The files a bundled custom theme ships, in this order.
pub const CUSTOM_FILES: [&str; 2] = ["colors.toml", "preview.png"];

/// One file of a bundled custom theme, from `custom-themes.tsv`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomFile {
    pub theme: String,
    pub sha256: String,
    pub file: String,
    pub source: String,
}

impl CustomFile {
    pub fn new(theme: &str, file: &str, sha256: String) -> Self {
        CustomFile { theme: theme.into(), sha256, file: file.into(), source: format!("custom-themes/{theme}/{file}") }
    }
}

pub fn parse_custom(text: &str) -> Result<Vec<CustomFile>> {
    let mut files = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let [theme, sha256, file, source] = line.split('\t').collect::<Vec<_>>()[..] else {
            bail!("custom-themes.tsv line {}: want 4 tab-separated fields", index + 1);
        };
        files.push(CustomFile { theme: theme.into(), sha256: sha256.into(), file: file.into(), source: source.into() });
    }
    validate_custom(&files)?;
    Ok(files)
}

/// A missing file means no bundled themes.
pub fn read_custom(path: &Path) -> Result<Vec<CustomFile>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    parse_custom(&std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?)
}

pub fn write_custom(path: &Path, files: &[CustomFile]) -> Result<()> {
    let mut text = CUSTOM_HEADER.to_string();
    for f in files {
        text.push_str(&format!("{}\t{}\t{}\t{}\n", f.theme, f.sha256, f.file, f.source));
    }
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

/// Names of the bundled themes.
pub fn custom_themes(files: &[CustomFile]) -> std::collections::BTreeSet<String> {
    files.iter().map(|f| f.theme.clone()).collect()
}

pub fn validate_custom(files: &[CustomFile]) -> Result<()> {
    let mut seen = HashSet::new();
    for f in files {
        let at = format!("{}/{}", f.theme, f.file);
        ensure!(valid_name(&f.theme), "{at}: theme must be lowercase letters, digits and dashes");
        ensure!(f.sha256.len() == 64 && f.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{at}: bad SHA-256");
        ensure!(CUSTOM_FILES.contains(&f.file.as_str()), "{at}: a custom theme ships colors.toml or preview.png");
        ensure!(f.source == format!("custom-themes/{}/{}", f.theme, f.file), "{at}: source must be custom-themes/{}/{}", f.theme, f.file);
        ensure!(seen.insert(at.clone()), "{at}: duplicate row");
    }
    for theme in files.iter().map(|f| f.theme.as_str()).collect::<HashSet<_>>() {
        for file in CUSTOM_FILES {
            ensure!(seen.contains(&format!("{theme}/{file}")), "{theme}/{file}: every custom theme ships {}", CUSTOM_FILES.join(" and "));
        }
    }
    Ok(())
}

/// Rows grouped by theme, in manifest order inside each theme.
pub fn by_theme(rows: &[Row]) -> BTreeMap<&str, Vec<&Row>> {
    let mut map: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for r in rows {
        map.entry(r.theme.as_str()).or_default().push(r);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(file: &str, source: &str) -> Row {
        Row { theme: "gruvbox".into(), sha256: "a".repeat(64), file: file.into(), source: source.into(), origin: None }
    }

    #[test]
    fn stored_images_credit_their_origin() {
        let mut r = row("curated-sargent-at-chioggia.jpg", "images/sargent-at-chioggia.jpg");
        r.origin = Some("https://upload.wikimedia.org/wikipedia/commons/a/ad/John_S._Sargent_-_At_Chioggia.jpg".into());
        assert_eq!(r.url(), format!("{RAW_BASE}/images/sargent-at-chioggia.jpg"));
        assert_eq!(r.credit().label, "John Singer Sargent, Wikimedia Commons");
        assert_eq!(r.credit().url, "https://commons.wikimedia.org/wiki/File:John_S._Sargent_-_At_Chioggia.jpg");
        assert!(validate(std::slice::from_ref(&r)).is_ok());
        let text = format!("{HEADER}gruvbox\t{}\t{}\t{}\t{}\n", r.sha256, r.file, r.source, r.origin.as_ref().unwrap());
        assert_eq!(parse(&text).unwrap(), [r.clone()]);
        let mut remote = row("curated-x.jpg", "https://e.com/x.jpg");
        remote.origin = Some("https://e.com/page".into());
        assert!(validate(&[remote]).is_err());
    }

    #[test]
    fn titles_drop_collection_and_artist_prefixes() {
        let r = row("curated-apeiros-46b-mist-forest-1.png", "https://raw.githubusercontent.com/Apeiros-46B/everforest-walls/8f53/nature/mist_forest_1.png");
        assert_eq!(r.title(), "Mist Forest 1");
        assert_eq!(r.credit().label, "Apeiros-46B/everforest-walls");
        assert_eq!(r.credit().url, "https://github.com/Apeiros-46B/everforest-walls/blob/8f53/nature/mist_forest_1.png");
        let r = row("curated-dharmx-a-lighthouse-in-front-of-a-building.jpg", "https://raw.githubusercontent.com/dharmx/walls/6b/x.jpg");
        assert_eq!(r.title(), "A Lighthouse in Front of a Building");
        let r = row("curated-sargent-at-chioggia.jpg", "https://upload.wikimedia.org/wikipedia/commons/a/ad/John_S._Sargent_-_At_Chioggia.jpg");
        assert_eq!(r.title(), "At Chioggia");
        assert_eq!(r.credit().url, "https://commons.wikimedia.org/wiki/File:John_S._Sargent_-_At_Chioggia.jpg");
        let r = row("curated-john-martin-dover.jpg", "https://upload.wikimedia.org/wikipedia/commons/thumb/6/6a/Dover.jpg/1920px-Dover.jpg");
        assert_eq!(r.credit().url, "https://commons.wikimedia.org/wiki/File:Dover.jpg");
        assert_eq!(r.credit().label, "John Martin, Wikimedia Commons");
    }

    #[test]
    fn titles_drop_ordering_prefixes() {
        let r = row("curated-01-gyroid-cavern-macro.png", "images/dither-gyroid-cavern-macro.png");
        assert_eq!(r.title(), "Gyroid Cavern Macro");
        assert_eq!(row("curated-2-x.png", "images/x.png").title(), "2 X");
        assert_eq!(row("curated-007.png", "images/x.png").title(), "007");
    }

    #[test]
    fn custom_manifest_round_trips_and_rejects_unsafe_rows() {
        let sha = "b".repeat(64);
        let colors = format!("ember\t{sha}\tcolors.toml\tcustom-themes/ember/colors.toml\n");
        let good = format!("{CUSTOM_HEADER}{colors}ember\t{sha}\tpreview.png\tcustom-themes/ember/preview.png\n");
        let files = parse_custom(&good).unwrap();
        assert_eq!(files[0], CustomFile::new("ember", "colors.toml", sha.clone()));
        let lone = parse_custom(&format!("{CUSTOM_HEADER}{colors}"));
        assert!(lone.is_err(), "a theme without its preview.png is rejected");
        for bad in [
            format!("Ember\t{sha}\tcolors.toml\tcustom-themes/Ember/colors.toml"),
            format!("ember\t{}\tcolors.toml\tcustom-themes/ember/colors.toml", "B".repeat(64)),
            format!("ember\t{sha}\tblueprint.json\tcustom-themes/ember/blueprint.json"),
            format!("ember\t{sha}\tcolors.toml\tcustom-themes/other/colors.toml"),
            format!("ember\t{sha}\tcolors.toml\tcustom-themes/ember/../colors.toml"),
        ] {
            assert!(parse_custom(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn validation_rejects_unsafe_rows() {
        assert!(validate(&[row("curated-x.jpg", "http://example.com/x.jpg")]).is_err());
        assert!(validate(&[row("curated-x.jpg", "images/../x.jpg")]).is_err());
        assert!(validate(&[row("x.jpg", "https://example.com/x.jpg")]).is_err());
        assert!(validate(&[row("curated-x.svg", "https://example.com/x.svg")]).is_err());
        let ok = row("curated-x.jpg", "https://example.com/x.jpg");
        assert!(validate(&[ok.clone(), ok]).is_err());
    }

    #[test]
    fn parse_skips_comments_and_round_trips() {
        let text = format!("{HEADER}gruvbox\t{}\tcurated-x.jpg\thttps://e.com/x.jpg\n", "a".repeat(64));
        let rows = parse(&text).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(parse("a\tb\n").is_err());
    }
}
