//! Markdown outputs built from the manifest, `themes.json` and blueprints.
//! Pure functions, so `gallery check` can rebuild them and compare.

use crate::manifest::{self, RAW_BASE, Row, SITE};
use crate::model::{
    Blueprint, Theme, ThemeBlueprint, blueprint_path, preview_path, read_blueprint, read_theme_blueprint, theme_blueprint_path, theme_preview_path,
};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

pub const INSTALL: &str = "curl -fsSL https://raw.githubusercontent.com/justcarlson/omarchy-wallpapers/main/install.sh | bash";

pub struct Inputs {
    pub rows: Vec<Row>,
    pub themes: BTreeMap<String, Theme>,
    pub blueprints: BTreeMap<(String, String), Blueprint>,
    pub theme_blueprints: BTreeMap<String, ThemeBlueprint>,
}

pub fn load(root: &Path) -> Result<Inputs> {
    let rows = manifest::read(&root.join("wallpapers.tsv"))?;
    manifest::validate(&rows)?;
    let themes: BTreeMap<String, Theme> =
        serde_json::from_str(&std::fs::read_to_string(root.join("themes.json")).context("read themes.json; run `gallery build`")?)?;
    let mut blueprints = BTreeMap::new();
    for r in &rows {
        if !themes.contains_key(&r.theme) {
            bail!("themes.json has no {}; run `gallery build`", r.theme);
        }
        blueprints.insert((r.theme.clone(), r.slug().to_string()), read_blueprint(root, r)?);
    }
    let mut theme_blueprints = BTreeMap::new();
    for (name, _) in themes.iter().filter(|(_, t)| t.custom) {
        theme_blueprints.insert(name.clone(), read_theme_blueprint(root, name)?);
    }
    Ok(Inputs { rows, themes, blueprints, theme_blueprints })
}

/// Every generated text file, by path relative to the repository root.
pub fn outputs(root: &Path, inputs: &Inputs) -> Result<BTreeMap<PathBuf, String>> {
    let mut files = BTreeMap::new();
    let readme = std::fs::read_to_string(root.join("README.md")).context("read README.md")?;
    files.insert("README.md".into(), readme_with_gallery(&readme, inputs)?);
    for (theme, rows) in manifest::by_theme(&inputs.rows) {
        files.insert(PathBuf::from(format!("themes/{theme}.md")), theme_page(&inputs.themes[theme], theme, &rows));
    }
    files.extend(crate::site::outputs(inputs)?);
    Ok(files)
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) fn blueprint_url(row: &Row) -> String {
    format!("{RAW_BASE}/{}", blueprint_path(row).display())
}

pub(crate) fn aether_link(row: &Row) -> String {
    format!("aether://apply?external_theme={}", percent_encode(&blueprint_url(row)))
}

pub(crate) fn theme_blueprint_url(theme: &str) -> String {
    format!("{RAW_BASE}/{}", theme_blueprint_path(theme).display())
}

pub(crate) fn theme_aether_link(theme: &str) -> String {
    format!("aether://apply?external_theme={}", percent_encode(&theme_blueprint_url(theme)))
}

pub(crate) fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn replace_block(text: &str, name: &str, body: &str) -> Result<String> {
    let start = format!("<!-- {name}:start -->");
    let end = format!("<!-- {name}:end -->");
    let (Some(a), Some(b)) = (text.find(&start), text.find(&end)) else {
        bail!("README.md is missing the {start} … {end} markers");
    };
    Ok(format!("{}{start}\n{body}{}", &text[..a], &text[b..]))
}

fn readme_with_gallery(readme: &str, inputs: &Inputs) -> Result<String> {
    let groups = manifest::by_theme(&inputs.rows);
    let custom: Vec<(&str, usize)> = groups.iter().filter(|(t, _)| inputs.themes[**t].custom).map(|(t, rows)| (*t, rows.len())).collect();
    let mut stats = format!(
        "**{} wallpapers for {} Omarchy themes**, each with an Aether palette.",
        inputs.rows.len(),
        groups.len()
    );
    if !custom.is_empty() {
        write!(stats, " {} of the themes are bundled custom themes you can install too.", custom.len()).unwrap();
    }
    stats.push('\n');
    let mut gallery = String::from("<table>\n");
    let entries: Vec<_> = groups.iter().collect();
    for pair in entries.chunks(2) {
        gallery.push_str("<tr>\n");
        for (theme, rows) in pair {
            let title = &inputs.themes[**theme].title;
            writeln!(
                gallery,
                "<td width=\"50%\" valign=\"top\"><a href=\"themes/{theme}.md\"><img src=\"docs/mosaics/{theme}.jpg\" alt=\"{} {title} wallpapers\"></a><br><a href=\"themes/{theme}.md\"><b>{title}</b></a> · {}</td>",
                rows.len(),
                plural(rows.len(), "wallpaper")
            )
            .unwrap();
        }
        gallery.push_str("</tr>\n");
    }
    gallery.push_str("</table>\n");
    let mut bundled = String::new();
    for (theme, count) in &custom {
        let title = &inputs.themes[*theme].title;
        write!(
            bundled,
            "\n### {title}\n\n\
             <a href=\"themes/{theme}.md\"><img src=\"{preview}\" alt=\"{title} on the desktop\"></a>\n\n\
             {count_text} included. [Aether theme blueprint]({blueprint}).\n\n\
             ```sh\n{INSTALL} -s -- {theme}\n```\n",
            preview = theme_preview_path(theme).display(),
            count_text = plural(*count, "wallpaper"),
            blueprint = theme_blueprint_path(theme).display(),
        )
        .unwrap();
    }
    if !custom.is_empty() {
        write!(bundled, "\nInstall all {} themes with their wallpapers:\n\n```sh\n{INSTALL} -s -- --themes\n```\n", custom.len()).unwrap();
    }
    let text = replace_block(readme, "stats", &stats)?;
    let text = replace_block(&text, "custom-themes", &bundled)?;
    replace_block(&text, "gallery", &gallery)
}

fn theme_page(theme: &Theme, name: &str, rows: &[&Row]) -> String {
    let title = &theme.title;
    let intro = if theme.custom {
        format!(
            "<a href=\"{SITE}/t/{name}/\"><img src=\"../{preview}\" alt=\"{title} on the desktop\"></a>\n\n\
             {title} is a custom Omarchy theme bundled here. The installer puts the theme and its wallpapers on your desktop in one step: \
             `{INSTALL} -s -- {name}` installs both the theme and its {count_text}. \
             Its [Aether theme blueprint](../{blueprint}) applies the theme's full palette.\n\n",
            preview = theme_preview_path(name).display(),
            blueprint = theme_blueprint_path(name).display(),
            count_text = plural(rows.len(), "wallpaper"),
        )
    } else {
        String::new()
    };
    let (picked, install_lead) = if theme.custom {
        (
            format!("{} of original grayscale mathematical dithering, drawn for the bundled themes.", plural(rows.len(), "wallpaper")),
            "Install the theme and its wallpapers:",
        )
    } else {
        (
            format!("{} picked for {title} by how closely Aether's palette for each image matches the theme's colours.", plural(rows.len(), "wallpaper")),
            "Install just this set:",
        )
    };
    let mut page = format!(
        "<!-- Generated by `gallery render` from wallpapers.tsv. Do not edit. -->\n\n\
         # {title}\n\n\
         {intro}\
         <a href=\"{SITE}/t/{name}/\"><img src=\"../docs/mosaics/{name}.jpg\" alt=\"All {count} {title} wallpapers\"></a>\n\n\
         {picked}\n\n\
         {install_lead}\n\n\
         ```sh\n{INSTALL} -s -- {name}\n```\n\n\
         Then press <kbd>Super</kbd> <kbd>Ctrl</kbd> <kbd>Space</kbd> to pick one. \
         To build a whole new theme from a wallpaper instead, import its Aether blueprint:\n\n\
         ```sh\naether --import-blueprint {RAW_BASE}/blueprints/{name}/<name>.json --auto-apply\n```\n\n\
         <table>\n",
        count = rows.len(),
    );
    for pair in rows.chunks(2) {
        page.push_str("<tr>\n");
        for row in pair {
            let credit = row.credit();
            writeln!(
                page,
                "<td width=\"50%\" valign=\"top\"><a href=\"{url}\"><img src=\"../{preview}\" alt=\"{alt}\"></a><br><b>{alt}</b><br><sub><a href=\"{credit_url}\">{credit}</a> · <a href=\"../{blueprint}\">Aether blueprint</a></sub></td>",
                url = escape(&row.url()),
                preview = preview_path(row).display(),
                alt = escape(&row.title()),
                credit_url = escape(&credit.url),
                credit = escape(&credit.label),
                blueprint = blueprint_path(row).display(),
            )
            .unwrap();
        }
        page.push_str("</tr>\n");
    }
    page.push_str("</table>\n\n[All themes](../README.md#the-collection)\n");
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aether_links_encode_the_blueprint_url() {
        let row = Row { theme: "gruvbox".into(), sha256: "a".repeat(64), file: "curated-x y.jpg".into(), source: "images/x.jpg".into(), origin: None };
        assert_eq!(
            aether_link(&row),
            "aether://apply?external_theme=https%3A%2F%2Fraw.githubusercontent.com%2Fjustcarlson%2Fomarchy-wallpapers%2Fmain%2Fblueprints%2Fgruvbox%2Fx%20y.json"
        );
    }

    #[test]
    fn readme_blocks_are_replaced_in_place() {
        let text = "a\n<!-- x:start -->\nold\n<!-- x:end -->\nb\n";
        assert_eq!(replace_block(text, "x", "new\n").unwrap(), "a\n<!-- x:start -->\nnew\n<!-- x:end -->\nb\n");
        assert!(replace_block("none", "x", "").is_err());
    }
}
