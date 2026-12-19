//! Which of a mod's files none of its deploy rules places in the game, so
//! the player can see what a mod with custom rules leaves behind (readmes,
//! or a file added after the rules were written).
//!
//! A rule's source covers itself and everything under it; a folder that a
//! source lies inside is looked into, and anything else is left out. A
//! folder left out as a whole is reported as one item, with how many files
//! it holds; empty folders aren't reported. A mod without rules deploys its
//! whole folder, and a `./` source covers the whole mod, so neither leaves
//! anything out. This is information, not a problem: it never stops a
//! deploy.
//!
//! Works on a mod in the library or on the files chosen for a new one, laid
//! out as the mod will hold them (see `Placement`). Read-only; symlinks are
//! not followed.

use crate::{library, paths};
use anyhow::{Context, Result, bail};
use samml_manifest::{FileRule, LeftOutItem, Placement};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// What in the folder of the mod `name` the rules `files` leave out.
pub fn of_mod(
    staging_dir: &Path,
    name: &str,
    files: Option<&[FileRule]>,
) -> Result<Vec<LeftOutItem>> {
    let root = library::mod_dir(staging_dir, name)?;
    let Some(sources) = covered(files) else {
        return Ok(Vec::new());
    };
    left_out(children(&root)?, &sources)
}

/// What the rules `files` would leave out of a mod made by importing
/// `sources` with `placement`.
pub fn of_sources(
    sources: &[PathBuf],
    placement: Placement,
    files: Option<&[FileRule]>,
) -> Result<Vec<LeftOutItem>> {
    let Some(covered) = covered(files) else {
        return Ok(Vec::new());
    };
    let root = match placement {
        Placement::Contents => {
            let [source] = sources else {
                bail!("choose exactly one folder to use as the mod");
            };
            children(source)?
        }
        Placement::Items => sources
            .iter()
            .map(|source| {
                let name = source
                    .file_name()
                    .with_context(|| format!("{} has no name", source.display()))?;
                Ok((name.to_os_string(), source.clone()))
            })
            .collect::<Result<_>>()?,
    };
    left_out(root, &covered)
}

/// The items of `after` that aren't in `before`: what a change to a mod's
/// files left out that wasn't left out already. A left-out folder that
/// gained files counts as new.
pub fn added(before: &[LeftOutItem], after: Vec<LeftOutItem>) -> Vec<LeftOutItem> {
    after
        .into_iter()
        .filter(|item| !before.contains(item))
        .collect()
}

/// The paths the rules' sources cover, as components, or `None` if the
/// rules leave nothing out (no rules, or one covering the whole mod).
/// A source that isn't a valid relative path covers nothing.
fn covered(files: Option<&[FileRule]>) -> Option<Vec<Vec<OsString>>> {
    let rules = files.filter(|rules| !rules.is_empty())?;
    let mut sources = Vec::new();
    for rule in rules {
        if paths::validate_relative(&rule.source).is_err() {
            continue;
        }
        let parts: Vec<OsString> = Path::new(&rule.source)
            .components()
            .filter_map(|c| match c {
                Component::Normal(part) => Some(part.to_os_string()),
                _ => None,
            })
            .collect();
        if parts.is_empty() {
            return None;
        }
        sources.push(parts);
    }
    Some(sources)
}

/// The items directly inside `dir`, by name.
fn children(dir: &Path) -> Result<Vec<(OsString, PathBuf)>> {
    fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .map(|entry| {
            let entry = entry?;
            Ok((entry.file_name(), entry.path()))
        })
        .collect()
}

/// Everything under `root` (the mod's top-level items) that no source in
/// `covered` reaches, folders first, then by name.
fn left_out(root: Vec<(OsString, PathBuf)>, covered: &[Vec<OsString>]) -> Result<Vec<LeftOutItem>> {
    let mut out = Vec::new();
    walk(root, &[], covered, &mut out)?;
    Ok(out)
}

fn walk(
    mut items: Vec<(OsString, PathBuf)>,
    parent: &[OsString],
    covered: &[Vec<OsString>],
    out: &mut Vec<LeftOutItem>,
) -> Result<()> {
    let is_dir = |path: &Path| fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
    items.sort_by_cached_key(|(name, path)| {
        let name = name.to_string_lossy();
        (!is_dir(path), name.to_lowercase(), name.into_owned())
    });
    for (name, path) in items {
        let mut relative = parent.to_vec();
        relative.push(name);
        if covered.iter().any(|source| relative.starts_with(source)) {
            continue;
        }
        let dir = is_dir(&path);
        if dir && covered.iter().any(|source| source.starts_with(&relative)) {
            walk(children(&path)?, &relative, covered, out)?;
            continue;
        }
        let files = if dir { count_files(&path)? } else { 1 };
        if files > 0 {
            out.push(LeftOutItem {
                path: relative
                    .iter()
                    .map(|part| part.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/"),
                is_dir: dir,
                files,
            });
        }
    }
    Ok(())
}

/// How many files are inside `dir`, at any depth.
fn count_files(dir: &Path) -> Result<usize> {
    let mut count = 0;
    for (_, path) in children(dir)? {
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            count += count_files(&path)?;
        } else {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn rule(source: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: "./".into(),
        }
    }

    fn write(root: &Path, relative: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }

    /// A staging folder holding the mod "Mod" with a typical layout.
    fn staging() -> TempDir {
        let staging = TempDir::new().unwrap();
        let root = staging.path().join("Mod");
        for file in [
            "Mod.asi",
            "readme.txt",
            "cleo/a.cs",
            "cleo/b.cs",
            "docs/manual.txt",
            "docs/images/1.png",
            "data/x.dat",
            "data/y.dat",
        ] {
            write(&root, file);
        }
        fs::create_dir(root.join("empty")).unwrap();
        staging
    }

    fn shown(items: &[LeftOutItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| format!("{}{} {}", i.path, if i.is_dir { "/" } else { "" }, i.files))
            .collect()
    }

    #[test]
    fn a_mod_without_rules_or_with_a_whole_mod_rule_leaves_nothing_out() {
        let staging = staging();
        for files in [
            None,
            Some(vec![]),
            Some(vec![rule("./")]),
            Some(vec![rule(".")]),
        ] {
            assert!(
                of_mod(staging.path(), "Mod", files.as_deref())
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn whatever_no_source_reaches_is_left_out_folders_first() {
        let staging = staging();
        let files = [rule("Mod.asi"), rule("cleo/"), rule("data/x.dat")];
        let left = of_mod(staging.path(), "Mod", Some(&files)).unwrap();
        assert_eq!(shown(&left), ["data/y.dat 1", "docs/ 2", "readme.txt 1"]);
    }

    #[test]
    fn a_folder_rule_covers_everything_inside_it() {
        let staging = staging();
        let files = [rule("cleo"), rule("docs/images/"), rule("data")];
        let left = of_mod(staging.path(), "Mod", Some(&files)).unwrap();
        assert_eq!(
            shown(&left),
            ["docs/manual.txt 1", "Mod.asi 1", "readme.txt 1"]
        );
    }

    #[test]
    fn sources_that_are_missing_or_invalid_cover_nothing() {
        let staging = staging();
        let files = [
            rule("gone.asi"),
            rule("../Mod"),
            rule(""),
            rule("Mod.asi"),
            rule("cleo"),
            rule("data"),
            rule("docs"),
        ];
        let left = of_mod(staging.path(), "Mod", Some(&files)).unwrap();
        assert_eq!(shown(&left), ["readme.txt 1"]);
    }

    #[test]
    fn chosen_files_are_checked_as_the_mod_will_hold_them() {
        let staging = staging();
        let folder = staging.path().join("Mod");
        let files = [rule("Mod.asi"), rule("cleo/"), rule("data"), rule("docs")];

        let as_mod = of_sources(
            std::slice::from_ref(&folder),
            Placement::Contents,
            Some(&files),
        )
        .unwrap();
        assert_eq!(shown(&as_mod), ["readme.txt 1"]);

        // Placed as an item, the folder is the mod's only top-level item.
        let inside = of_sources(
            std::slice::from_ref(&folder),
            Placement::Items,
            Some(&files),
        )
        .unwrap();
        assert_eq!(shown(&inside), ["Mod/ 8"]);
        let inside = of_sources(&[folder], Placement::Items, Some(&[rule("Mod/cleo")])).unwrap();
        assert_eq!(
            shown(&inside),
            [
                "Mod/data/ 2",
                "Mod/docs/ 2",
                "Mod/Mod.asi 1",
                "Mod/readme.txt 1"
            ]
        );
    }

    #[test]
    fn only_what_is_newly_left_out_counts_as_added() {
        let item = |path: &str, files| LeftOutItem {
            path: path.into(),
            is_dir: files > 1,
            files,
        };
        let before = [item("docs", 2), item("readme.txt", 1)];
        let after = vec![item("docs", 3), item("new.asi", 1), item("readme.txt", 1)];
        assert_eq!(added(&before, after), [item("docs", 3), item("new.asi", 1)]);
    }
}
