//! Looking inside a mod's folder, one level at a time, for the rule picker
//! (choosing a `source` for a deploy rule). Also looking inside the files
//! and folders chosen for a new mod, laid out as the mod will hold them
//! once imported (see `Placement`), so its rules can be chosen before
//! anything is copied.
//!
//! Read-only. The folder being listed is always inside the mod's own
//! folder, or inside one of the chosen sources: `..`, absolute paths and
//! symlinks that lead elsewhere are refused.

use crate::{library, paths};
use anyhow::{Context, Result, bail};
use samml_manifest::{FileEntry, Placement};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// The items directly inside `relative` (a folder path inside the mod;
/// empty or `.` for the mod's root), folders first, then by name.
pub fn list_mod_files(staging_dir: &Path, id: &str, relative: &str) -> Result<Vec<FileEntry>> {
    let library = library::load_library(staging_dir)?;
    let name = &library::entry(&library, id)?.name;
    let root = library::mod_dir(staging_dir, name)?;
    if !root.is_dir() {
        bail!(
            "the folder '{name}' is missing from {}",
            staging_dir.display()
        );
    }

    let dir = if relative.is_empty() {
        root.clone()
    } else {
        paths::validate_relative(relative)
            .with_context(|| format!("invalid folder '{relative}'"))?;
        paths::join_normalized(&root, relative)
    };
    list_folder(&root, &dir, relative, "this mod")
}

/// The items directly inside `dir`, which must be a folder inside `root`.
/// `relative` and `whose` ("this mod") are for messages.
fn list_folder(root: &Path, dir: &Path, relative: &str, whose: &str) -> Result<Vec<FileEntry>> {
    let resolved = dir
        .canonicalize()
        .with_context(|| format!("'{relative}' is not a folder in {whose}"))?;
    if !resolved.starts_with(root.canonicalize()?) {
        bail!("'{relative}' leads outside {whose}");
    }
    if !resolved.is_dir() {
        bail!("'{relative}' is not a folder in {whose}");
    }

    let mut entries = Vec::new();
    for entry in
        fs::read_dir(&resolved).with_context(|| format!("reading {}", resolved.display()))?
    {
        let entry = entry?;
        entries.push(file_entry(
            &entry.path(),
            entry.file_name().to_string_lossy(),
        )?);
    }
    sort_entries(&mut entries);
    Ok(entries)
}

fn file_entry(path: &Path, name: impl Into<String>) -> Result<FileEntry> {
    let meta = fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(FileEntry {
        name: name.into(),
        is_dir: meta.is_dir(),
        size: (!meta.is_dir()).then_some(meta.len()),
    })
}

/// Folders first, then by name.
fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
}

// --- The files chosen for a new mod -----------------------------------------

/// Where `relative`, a path inside the mod as it will be once `sources` are
/// imported with `placement`, is on disk now, with the source it is in.
/// `None` if no source holds it. An empty `relative` with
/// `Placement::Items` has no single place: the mod's root is made of the
/// sources themselves.
fn source_path<'a>(
    sources: &'a [PathBuf],
    placement: Placement,
    relative: &str,
) -> Result<Option<(&'a Path, PathBuf)>> {
    let parts: Vec<&std::ffi::OsStr> = if relative.is_empty() {
        Vec::new()
    } else {
        paths::validate_relative(relative).with_context(|| format!("invalid path '{relative}'"))?;
        Path::new(relative)
            .components()
            .filter_map(|c| match c {
                Component::Normal(part) => Some(part),
                _ => None,
            })
            .collect()
    };
    Ok(match placement {
        Placement::Contents => {
            let [source] = sources else {
                bail!("choose exactly one folder to use as the mod");
            };
            Some((
                source.as_path(),
                parts.iter().fold(source.clone(), |p, c| p.join(c)),
            ))
        }
        Placement::Items => {
            let Some((first, rest)) = parts.split_first() else {
                return Ok(None);
            };
            sources
                .iter()
                .find(|s| s.file_name() == Some(first))
                .map(|s| (s.as_path(), rest.iter().fold(s.clone(), |p, c| p.join(c))))
        }
    })
}

/// The items directly inside `relative` (empty for the mod's root) of a mod
/// that doesn't exist yet: what importing `sources` with `placement` would
/// put there. Folders first, then by name.
pub fn list_source_files(
    sources: &[PathBuf],
    placement: Placement,
    relative: &str,
) -> Result<Vec<FileEntry>> {
    let whose = "the chosen files";
    if !relative.is_empty() {
        paths::validate_relative(relative)
            .with_context(|| format!("invalid folder '{relative}'"))?;
    }
    if placement == Placement::Items
        && paths::join_normalized(Path::new(""), relative)
            .as_os_str()
            .is_empty()
    {
        let mut entries = sources
            .iter()
            .map(|source| {
                let name = source
                    .file_name()
                    .with_context(|| format!("{} has no name", source.display()))?;
                file_entry(source, name.to_string_lossy())
            })
            .collect::<Result<Vec<_>>>()?;
        sort_entries(&mut entries);
        return Ok(entries);
    }
    match source_path(sources, placement, relative)? {
        Some((root, dir)) => list_folder(root, &dir, relative, whose),
        None => bail!("'{relative}' is not a folder in {whose}"),
    }
}

/// Which of `items` (paths inside the new mod, as rules name them) the mod
/// would not hold once `sources` are imported with `placement`.
pub fn missing_from_sources(
    sources: &[PathBuf],
    placement: Placement,
    items: &[String],
) -> Result<Vec<String>> {
    let mut missing = Vec::new();
    for item in items {
        let found = match source_path(sources, placement, item)? {
            Some((root, path)) => path
                .canonicalize()
                .ok()
                .zip(root.canonicalize().ok())
                .is_some_and(|(path, root)| path.starts_with(root)),
            None => false,
        };
        if !found {
            missing.push(item.clone());
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Env {
        _root: TempDir,
        staging: std::path::PathBuf,
        id: String,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let staging = root.path().join("staging");
            let (id, dir) = library::add_finished_mod(&staging, "Mod", None).unwrap();
            fs::create_dir_all(dir.join("data/models")).unwrap();
            fs::create_dir_all(dir.join(".hidden_dir")).unwrap();
            fs::write(dir.join("b.asi"), "bb").unwrap();
            fs::write(dir.join("A.cfg"), "a").unwrap();
            fs::write(dir.join("data/file.dat"), "12345").unwrap();
            Env {
                _root: root,
                staging,
                id,
            }
        }

        fn list(&self, rel: &str) -> Result<Vec<FileEntry>> {
            list_mod_files(&self.staging, &self.id, rel)
        }

        fn names(&self, rel: &str) -> Vec<String> {
            self.list(rel)
                .unwrap()
                .into_iter()
                .map(|e| e.name)
                .collect()
        }
    }

    #[test]
    fn lists_the_root_with_folders_first_then_by_name() {
        let env = Env::new();
        assert_eq!(env.names(""), [".hidden_dir", "data", "A.cfg", "b.asi"]);
        assert_eq!(env.names("."), env.names(""));
        assert_eq!(env.names("./"), env.names(""));
    }

    #[test]
    fn lists_a_subfolder_with_sizes() {
        let env = Env::new();

        let entries = env.list("data").unwrap();

        assert_eq!(
            entries,
            [
                FileEntry {
                    name: "models".into(),
                    is_dir: true,
                    size: None
                },
                FileEntry {
                    name: "file.dat".into(),
                    is_dir: false,
                    size: Some(5)
                },
            ]
        );
        assert_eq!(env.names("data/"), env.names("data"));
    }

    #[test]
    fn refuses_to_look_outside_the_mod() {
        let env = Env::new();
        let outside = env.staging.join("Mod/../Elsewhere");
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, env.staging.join("Mod/escape")).unwrap();

        for bad in ["..", "../", "data/../..", "/etc"] {
            assert!(env.list(bad).is_err(), "{bad}");
        }
        let err = env.list("escape").unwrap_err();
        assert!(err.to_string().contains("outside this mod"));
    }

    // --- the files chosen for a new mod ---

    /// A downloaded mod folder `pack` and a loose file `loose.asi`.
    fn downloads() -> (TempDir, PathBuf, PathBuf) {
        let root = TempDir::new().unwrap();
        let pack = root.path().join("pack");
        fs::create_dir_all(pack.join("data/models")).unwrap();
        fs::write(pack.join("data/file.dat"), "12345").unwrap();
        fs::write(pack.join("mod.asi"), "a").unwrap();
        let loose = root.path().join("loose.asi");
        fs::write(&loose, "bb").unwrap();
        (root, pack, loose)
    }

    fn names(entries: Vec<FileEntry>) -> Vec<String> {
        entries.into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn a_folder_used_as_the_mod_is_listed_from_inside() {
        let (_root, pack, _) = downloads();
        let sources = [pack];

        let root = list_source_files(&sources, Placement::Contents, "").unwrap();
        assert_eq!(names(root), ["data", "mod.asi"]);
        let data = list_source_files(&sources, Placement::Contents, "data/").unwrap();
        assert_eq!(
            data,
            [
                FileEntry {
                    name: "models".into(),
                    is_dir: true,
                    size: None
                },
                FileEntry {
                    name: "file.dat".into(),
                    is_dir: false,
                    size: Some(5)
                },
            ]
        );
    }

    #[test]
    fn items_are_listed_under_their_own_names() {
        let (_root, pack, loose) = downloads();
        let sources = [loose, pack];

        let root = list_source_files(&sources, Placement::Items, "").unwrap();
        assert_eq!(
            root,
            [
                FileEntry {
                    name: "pack".into(),
                    is_dir: true,
                    size: None
                },
                FileEntry {
                    name: "loose.asi".into(),
                    is_dir: false,
                    size: Some(2)
                },
            ]
        );
        assert_eq!(
            names(list_source_files(&sources, Placement::Items, ".").unwrap()),
            ["pack", "loose.asi"]
        );
        assert_eq!(
            names(list_source_files(&sources, Placement::Items, "pack/data").unwrap()),
            ["models", "file.dat"]
        );
        assert!(list_source_files(&sources, Placement::Items, "nope").is_err());
        assert!(list_source_files(&sources, Placement::Items, "loose.asi").is_err());
    }

    #[test]
    fn listing_chosen_files_stays_inside_them() {
        let (root, pack, _) = downloads();
        symlink(root.path(), pack.join("escape")).unwrap();
        let sources = [pack];

        for bad in ["..", "data/../..", "/etc"] {
            assert!(
                list_source_files(&sources, Placement::Contents, bad).is_err(),
                "{bad}"
            );
        }
        for bad in ["..", "./..", "/"] {
            assert!(
                list_source_files(&sources, Placement::Items, bad).is_err(),
                "{bad}"
            );
        }
        let err = list_source_files(&sources, Placement::Contents, "escape").unwrap_err();
        assert!(err.to_string().contains("outside the chosen files"));
    }

    #[test]
    fn rule_items_not_in_the_chosen_files_are_named() {
        let (_root, pack, loose) = downloads();
        let items: Vec<String> = [
            "data",
            "data/file.dat",
            "mod.asi",
            "gone.asi",
            "pack/mod.asi",
        ]
        .map(String::from)
        .to_vec();

        let as_mod = missing_from_sources(std::slice::from_ref(&pack), Placement::Contents, &items);
        assert_eq!(as_mod.unwrap(), ["gone.asi", "pack/mod.asi"]);

        let inside = missing_from_sources(&[pack, loose], Placement::Items, &items);
        assert_eq!(
            inside.unwrap(),
            ["data", "data/file.dat", "mod.asi", "gone.asi"]
        );
    }

    #[test]
    fn missing_folders_files_and_mods_are_errors() {
        let env = Env::new();

        assert!(env.list("nope").is_err());
        let err = env.list("b.asi").unwrap_err();
        assert!(err.to_string().contains("not a folder"));
        assert!(list_mod_files(&env.staging, "ghost-0000", "").is_err());
    }
}
