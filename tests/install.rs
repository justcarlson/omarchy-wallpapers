//! End-to-end tests for install.sh against a fake home directory.
//! The fixture serves images from a local folder, both as a checkout and
//! through `curl | bash` with a file:// base URL.

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Fixture {
    dir: PathBuf,
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("omarchy-wallpapers-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/images")).unwrap();
        fs::create_dir_all(dir.join("home/.config/omarchy/themes/gruvbox")).unwrap();
        fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh"), dir.join("repo/install.sh")).unwrap();
        let fixture = Fixture { dir };
        fixture.manifest(&[("gruvbox", "a"), ("gruvbox", "b"), ("nord", "c"), ("nord", "a")]);
        fixture
    }

    /// Rows of (theme, image); each image's bytes are its name.
    fn manifest(&self, rows: &[(&str, &str)]) {
        let mut text = String::from("# theme\tsha256\tfile\tsource\n");
        for (theme, image) in rows {
            fs::write(self.dir.join(format!("repo/images/{image}.jpg")), image).unwrap();
            text.push_str(&format!("{theme}\t{}\tcurated-{image}.jpg\timages/{image}.jpg", sha(image.as_bytes())));
            // Images stored here may name their origin in a fifth column.
            if *image == "c" {
                text.push_str("\thttps://example.com/c.jpg");
            }
            text.push('\n');
        }
        fs::write(self.dir.join("repo/wallpapers.tsv"), text).unwrap();
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn command(&self) -> Command {
        let mut command = Command::new("bash");
        command
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.home())
            .env("OMARCHY_PATH", self.dir.join("no-system-themes"));
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().arg(self.dir.join("repo/install.sh")).args(args).output().unwrap()
    }

    /// The way users run it: the script arrives on stdin, so it fetches the manifest.
    fn run_piped(&self, args: &[&str]) -> Output {
        let mut child = self
            .command()
            .env("OMARCHY_WALLPAPERS_URL", format!("file://{}", self.dir.join("repo").display()))
            .args(["-s", "--"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let script = fs::read(self.dir.join("repo/install.sh")).unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), &script).unwrap();
        drop(child.stdin.take());
        child.wait_with_output().unwrap()
    }

    /// Bundle a custom theme named `ember`, with its wallpapers `a` and `d`.
    fn bundle_ember(&self, colors: &str) {
        self.manifest(&[("gruvbox", "a"), ("gruvbox", "b"), ("nord", "c"), ("nord", "a"), ("ember", "a"), ("ember", "d")]);
        let dir = self.dir.join("repo/custom-themes/ember");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("colors.toml"), colors).unwrap();
        fs::write(dir.join("preview.png"), "png").unwrap();
        let mut text = String::from("# theme\tsha256\tfile\tsource\n");
        for (file, bytes) in [("colors.toml", colors), ("preview.png", "png")] {
            text.push_str(&format!("ember\t{}\t{file}\tcustom-themes/ember/{file}\n", sha(bytes.as_bytes())));
        }
        fs::write(self.dir.join("repo/custom-themes.tsv"), text).unwrap();
    }

    fn theme_file(&self, name: &str) -> PathBuf {
        self.home().join(".config/omarchy/themes/ember").join(name)
    }

    fn installed(&self, theme: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.home().join(".config/omarchy/backgrounds").join(theme))
            .map(|d| d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn ok(output: &Output) -> String {
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "install.sh failed:\n{text}");
    text
}

#[test]
fn installs_only_the_themes_you_have_and_is_idempotent() {
    let f = Fixture::new("default");
    let text = ok(&f.run(&[]));
    assert!(text.contains("2 wallpapers ready across 1 theme"), "{text}");
    assert_eq!(f.installed("gruvbox"), ["curated-a.jpg", "curated-b.jpg"]);
    assert!(f.installed("nord").is_empty());
    ok(&f.run(&["--check"]));
    let again = ok(&f.run(&[]));
    assert!(again.contains("(0 new)"), "{again}");
}

#[test]
fn piped_install_fetches_the_manifest_and_images() {
    let f = Fixture::new("piped");
    let text = ok(&f.run_piped(&["--all"]));
    assert!(text.contains("4 wallpapers ready across 2 themes"), "{text}");
    assert_eq!(f.installed("nord"), ["curated-a.jpg", "curated-c.jpg"]);
    ok(&f.run_piped(&["--check", "--all"]));
}

#[test]
fn named_sets_install_without_the_theme() {
    let f = Fixture::new("named");
    ok(&f.run(&["nord"]));
    assert_eq!(f.installed("nord"), ["curated-a.jpg", "curated-c.jpg"]);
    assert!(f.installed("gruvbox").is_empty());
    let unknown = f.run(&["solarized"]);
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no set named 'solarized'"));
}

#[test]
fn shared_images_are_stored_once() {
    let f = Fixture::new("links");
    ok(&f.run(&["--all"]));
    let backgrounds = f.home().join(".config/omarchy/backgrounds");
    use std::os::unix::fs::MetadataExt;
    let a = fs::metadata(backgrounds.join("gruvbox/curated-a.jpg")).unwrap();
    let b = fs::metadata(backgrounds.join("nord/curated-a.jpg")).unwrap();
    assert_eq!(a.ino(), b.ino());
}

#[test]
fn updates_remove_dropped_picks_but_keep_your_files() {
    let f = Fixture::new("update");
    ok(&f.run(&["--all"]));
    let mine = f.home().join(".config/omarchy/backgrounds/gruvbox/my-photo.jpg");
    fs::write(&mine, "mine").unwrap();
    f.manifest(&[("gruvbox", "a"), ("nord", "c")]);
    let check = f.run(&["--all", "--check"]);
    assert!(!check.status.success(), "check should report the dropped picks");
    ok(&f.run(&["--all"]));
    assert_eq!(f.installed("gruvbox"), ["curated-a.jpg", "my-photo.jpg"]);
    assert_eq!(f.installed("nord"), ["curated-c.jpg"]);
}

#[test]
fn installing_one_set_leaves_other_sets_alone() {
    let f = Fixture::new("partial");
    ok(&f.run(&["--all"]));
    ok(&f.run(&["gruvbox"]));
    assert_eq!(f.installed("nord"), ["curated-a.jpg", "curated-c.jpg"]);
    ok(&f.run(&["--all", "--check"]));
}

#[test]
fn a_bad_checksum_stops_the_file_from_installing() {
    let f = Fixture::new("checksum");
    fs::write(f.dir.join("repo/images/b.jpg"), "tampered").unwrap();
    let output = f.run(&["gruvbox"]);
    assert!(!output.status.success());
    assert_eq!(f.installed("gruvbox"), ["curated-a.jpg"]);
}

#[test]
fn remove_deletes_only_what_it_installed() {
    let f = Fixture::new("remove");
    ok(&f.run(&["--all"]));
    let mine = f.home().join(".config/omarchy/backgrounds/gruvbox/my-photo.jpg");
    fs::write(&mine, "mine").unwrap();
    let text = ok(&f.run(&["--remove"]));
    assert!(text.contains("Removed 4 wallpapers"), "{text}");
    assert_eq!(f.installed("gruvbox"), ["my-photo.jpg"]);
    assert!(f.installed("nord").is_empty());
    assert!(!f.home().join(".cache/omarchy-wallpapers").exists());
}

#[test]
fn themes_flag_installs_bundled_themes_with_their_wallpapers() {
    let f = Fixture::new("themes");
    f.bundle_ember("accent = \"#dc143c\"\n");
    let text = ok(&f.run(&["--themes"]));
    assert!(text.contains("2 wallpapers ready across 1 theme"), "{text}");
    assert!(text.contains("1 custom theme ready (2 new files)"), "{text}");
    assert_eq!(fs::read_to_string(f.theme_file("colors.toml")).unwrap(), "accent = \"#dc143c\"\n");
    assert_eq!(f.installed("ember"), ["curated-a.jpg", "curated-d.jpg"]);
    assert!(f.installed("gruvbox").is_empty());
    let state = fs::read_to_string(f.home().join(".local/state/omarchy-wallpapers/installed-themes")).unwrap();
    assert_eq!(state, "ember/colors.toml\nember/preview.png\n");
    assert!(ok(&f.run(&["--themes"])).contains("(0 new files)"));
    ok(&f.run(&["--themes", "--check"]));
    let list = ok(&f.run(&["--list"]));
    assert!(list.contains("ember") && list.contains("bundled theme"), "{list}");
    assert!(!list.lines().any(|l| l.starts_with("nord") && l.contains("bundled")), "{list}");
}

#[test]
fn naming_a_bundled_theme_installs_it_piped_and_checks_it() {
    let f = Fixture::new("themes-piped");
    f.bundle_ember("accent = \"#dc143c\"\n");
    ok(&f.run_piped(&["nord"]));
    assert!(!f.theme_file("colors.toml").exists(), "a plain set installs no theme");
    ok(&f.run_piped(&["ember"]));
    assert!(f.theme_file("preview.png").exists());
    assert_eq!(f.installed("ember"), ["curated-a.jpg", "curated-d.jpg"]);
    ok(&f.run_piped(&["ember", "--check"]));
    fs::write(f.theme_file("colors.toml"), "edited").unwrap();
    let check = f.run_piped(&["ember", "--check"]);
    assert!(!check.status.success() && String::from_utf8_lossy(&check.stdout).contains("Missing or changed"));
    ok(&f.run_piped(&["--all"]));
    assert_eq!(fs::read_to_string(f.theme_file("colors.toml")).unwrap(), "accent = \"#dc143c\"\n");
}

#[test]
fn a_plain_run_updates_present_themes_and_keeps_your_own_files() {
    let f = Fixture::new("themes-update");
    f.bundle_ember("one\n");
    ok(&f.run(&[]));
    assert!(!f.theme_file("colors.toml").exists(), "a plain run does not add a theme you lack");
    ok(&f.run(&["ember"]));
    f.bundle_ember("two\n");
    ok(&f.run(&[]));
    assert_eq!(fs::read_to_string(f.theme_file("colors.toml")).unwrap(), "two\n");
    // A file the script never installed stays put.
    fs::remove_dir_all(f.home().join(".local/state")).unwrap();
    fs::write(f.theme_file("colors.toml"), "mine").unwrap();
    let text = ok(&f.run(&[]));
    assert!(text.contains("Kept your own"), "{text}");
    assert_eq!(fs::read_to_string(f.theme_file("colors.toml")).unwrap(), "mine");
    ok(&f.run(&["--check"]));
}

#[test]
fn a_bad_theme_checksum_stops_the_file_from_installing() {
    let f = Fixture::new("themes-checksum");
    f.bundle_ember("good\n");
    fs::write(f.dir.join("repo/custom-themes/ember/colors.toml"), "tampered").unwrap();
    let output = f.run(&["ember"]);
    assert!(!output.status.success());
    assert!(!f.theme_file("colors.toml").exists());
    assert!(f.theme_file("preview.png").exists());
}

#[test]
fn remove_takes_theme_files_but_not_yours() {
    let f = Fixture::new("themes-remove");
    f.bundle_ember("one\n");
    ok(&f.run(&["--themes"]));
    fs::write(f.theme_file("mine.txt"), "mine").unwrap();
    let text = ok(&f.run(&["--remove"]));
    assert!(text.contains("Removed 2 wallpapers, 2 theme files"), "{text}");
    assert!(!f.theme_file("colors.toml").exists() && f.theme_file("mine.txt").exists());
    fs::remove_file(f.theme_file("mine.txt")).unwrap();
    ok(&f.run(&["--themes"]));
    ok(&f.run(&["--remove"]));
    assert!(!f.home().join(".config/omarchy/themes/ember").exists(), "the empty theme folder goes too");
    assert!(!f.home().join(".local/state/omarchy-wallpapers/installed-themes").exists());
}
