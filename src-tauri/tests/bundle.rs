//! The Linux bundles' desktop metadata: the AppStream metainfo file and the
//! desktop entry template in `src-tauri/linux/`, checked against the bundle
//! settings in `tauri.conf.json`, the workspace's version and the changelog.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const METAINFO: &str = include_str!("../linux/io.github.javidahmed64592.samml.metainfo.xml");
const DESKTOP: &str = include_str!("../linux/samml.desktop");
const CONFIG: &str = include_str!("../tauri.conf.json");

fn config() -> Value {
    serde_json::from_str(CONFIG).unwrap()
}

/// The text between the first `<tag ...>` (or `<tag>`) and its `</tag>`.
fn element<'a>(xml: &'a str, tag: &str) -> &'a str {
    let open = xml
        .find(&format!("<{tag}>"))
        .or_else(|| xml.find(&format!("<{tag} ")))
        .unwrap_or_else(|| panic!("no <{tag}>"));
    let start = open + xml[open..].find('>').unwrap() + 1;
    let end = start + xml[start..].find(&format!("</{tag}>")).unwrap();
    &xml[start..end]
}

/// The value of `name="..."` in the first `<tag ...>`.
fn attribute<'a>(xml: &'a str, tag: &str, name: &str) -> &'a str {
    let open = xml.find(&format!("<{tag} ")).unwrap();
    let tag_text = &xml[open..open + xml[open..].find('>').unwrap()];
    let start = tag_text.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
    &tag_text[start..start + tag_text[start..].find('"').unwrap()]
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn the_newest_release_is_this_version() {
    let releases = element(METAINFO, "releases");
    assert_eq!(
        attribute(releases, "release", "version"),
        env!("CARGO_PKG_VERSION")
    );
}

#[test]
fn the_metainfo_names_this_app_and_its_desktop_entry() {
    let config = config();
    assert_eq!(element(METAINFO, "id"), config["identifier"]);
    assert_eq!(
        element(METAINFO, "launchable"),
        format!("{}.desktop", config["productName"].as_str().unwrap())
    );
    assert_eq!(element(METAINFO, "binary"), env!("CARGO_PKG_NAME"));
}

#[test]
fn every_bundle_installs_the_metainfo() {
    let config = config();
    let linux = &config["bundle"]["linux"];
    let installed = format!(
        "/usr/share/metainfo/{}.metainfo.xml",
        config["identifier"].as_str().unwrap()
    );
    for bundle in ["deb", "rpm", "appimage"] {
        let source = linux[bundle]["files"][&installed]
            .as_str()
            .unwrap_or_else(|| panic!("{bundle} doesn't install {installed}"));
        assert_eq!(
            fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(source)).unwrap(),
            METAINFO,
            "{bundle}"
        );
    }
}

#[test]
fn the_desktop_entries_have_keywords() {
    // The AppImage takes its desktop entry from the .deb's settings.
    let config = config();
    for bundle in ["deb", "rpm"] {
        assert_eq!(
            config["bundle"]["linux"][bundle]["desktopTemplate"], "linux/samml.desktop",
            "{bundle}"
        );
    }
    let keywords = DESKTOP
        .lines()
        .find_map(|line| line.strip_prefix("Keywords="))
        .unwrap();
    for keyword in ["mod", "GTA", "San Andreas"] {
        assert!(keywords.split(';').any(|k| k == keyword), "{keyword}");
    }
}

#[test]
fn the_screenshots_are_in_the_repository() {
    let prefix = "https://raw.githubusercontent.com/javidahmed64592/samml/main/";
    let screenshots = element(METAINFO, "screenshots");
    let images: Vec<&str> = screenshots
        .split("<image>")
        .skip(1)
        .map(|rest| &rest[..rest.find("</image>").unwrap()])
        .collect();
    assert!(!images.is_empty());
    for image in images {
        let path = image
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("{image}"));
        assert!(repository_root().join(path).is_file(), "{path}");
    }
}

#[test]
fn the_changelog_starts_with_this_version_on_the_metainfos_date() {
    // The release workflow takes the release notes from this section.
    let changelog = fs::read_to_string(repository_root().join("CHANGELOG.md")).unwrap();
    let newest = changelog
        .lines()
        .find_map(|line| line.strip_prefix("## "))
        .expect("no version in CHANGELOG.md");
    let releases = element(METAINFO, "releases");
    assert_eq!(
        newest,
        format!(
            "{} ({})",
            env!("CARGO_PKG_VERSION"),
            attribute(releases, "release", "date")
        )
    );
}
