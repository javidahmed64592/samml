//! Working out which symlinks a mod needs in the game directory, without
//! creating any.
//!
//! Owns the rules for turning a mod (its name and optional file rules) into
//! `(link path, target)` pairs, including the rsync-style trailing-slash
//! convention, and expanding folders into real folders holding one link
//! per file (see `expand`), each path spelled as the game folder spells it,
//! ignoring case (`spelling`). `deploy` creates the links; `plan` shows them
//! to the player first. Both use this module, so what is shown is what gets
//! deployed.

use crate::paths;
use crate::receipt::Receipt;
use crate::rules::validate_rules;
use crate::spelling::{self, Spelling};
use anyhow::{Context, Result, anyhow, bail};
use samml_manifest::DeployMod;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The game folder modloader reads mods from.
pub const MODLOADER_DIR: &str = "modloader";

/// A symlink to create: `link` (in the game directory) pointing at
/// `target` (in staging).
pub type LinkPair = (PathBuf, PathBuf);

/// Why a mod without file rules cannot be deployed before `modloader/`
/// exists, said of the mod (the caller names it if it isn't shown already).
pub const MODLOADER_MISSING: &str = "needs Modloader: put Modloader above it in this profile";

/// Resolve one FileRule into concrete (link_path, target_real_path) pairs,
/// applying the rsync-style trailing-slash convention.
fn resolve_rule(
    mod_root: &Path,
    game_dir: &Path,
    source: &str,
    target: &str,
) -> Result<Vec<LinkPair>> {
    let merge_contents = source.ends_with('/');
    let place_inside = target.ends_with('/');

    let source_path = paths::join_normalized(mod_root, source);
    let target_path = paths::join_normalized(game_dir, target);

    let mut out = Vec::new();

    if merge_contents {
        let mut entries: Vec<_> = fs::read_dir(&source_path)
            .with_context(|| format!("reading {}", source_path.display()))?
            .collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let link_path = target_path.join(entry.file_name());
            out.push((link_path, entry.path()));
        }
    } else if place_inside {
        let name = source_path
            .file_name()
            .context("source path has no file name")?;
        out.push((target_path.join(name), source_path));
    } else {
        out.push((target_path, source_path));
    }

    Ok(out)
}

/// Every symlink the mod needs, in the order they should be created: its
/// file rules resolved, or (when it has none) the whole mod folder as a
/// unit at `modloader/<name>`.
///
/// The name, rules and sources are validated first: a hand-edited profile
/// or library gets the same checks as one edited through the app.
pub fn mod_links(m: &DeployMod, staging_dir: &Path, game_dir: &Path) -> Result<Vec<LinkPair>> {
    paths::validate_component(&m.name)
        .with_context(|| format!("“{}” can't be used as a mod name", m.name))?;
    let mod_root = staging_dir.join(&m.name);
    if !mod_root.is_dir() {
        bail!("{} has no folder at {}", m.name, mod_root.display());
    }

    match &m.files {
        Some(rules) => {
            validate_rules(rules).with_context(|| format!("{}: invalid file rules", m.name))?;
            let mut links = Vec::new();
            for rule in rules {
                for (link_path, target) in
                    resolve_rule(&mod_root, game_dir, &rule.source, &rule.target)?
                {
                    if !target.exists() {
                        bail!("source doesn't exist: {}", target.display());
                    }
                    links.push((link_path, target));
                }
            }
            Ok(links)
        }
        None => Ok(vec![(game_dir.join(MODLOADER_DIR).join(&m.name), mod_root)]),
    }
}

/// True if `link` (a path in `game_dir`) is `modloader/` or inside it,
/// spelled in any case.
pub fn touches_modloader(game_dir: &Path, link: &Path) -> bool {
    link.strip_prefix(game_dir)
        .ok()
        .and_then(|rel| rel.components().next())
        .is_some_and(|c| spelling::same_name(c.as_os_str(), MODLOADER_DIR))
}

/// Whether the game folder has a `modloader/` (spelled in any case) of its
/// own before a deploy: one that isn't something the deploy in it now
/// (`receipt`) made, which tearing it down would take out.
pub fn modloader_in_game(game_dir: &Path, receipt: Option<&Receipt>) -> bool {
    let Ok(entries) = fs::read_dir(game_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        spelling::same_name(&name, MODLOADER_DIR)
            && entry.path().is_dir()
            && receipt.is_none_or(|r| r.was_there_before(&name.to_string_lossy()))
    })
}

/// What one mod puts in the game directory once its folders are expanded:
/// the folders its files go in, and one link per file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModFiles {
    /// Every folder the mod deploys, including ones it ships empty, each
    /// listed before anything inside it.
    pub folders: Vec<PathBuf>,
    /// One link per file, in the order they should be created.
    pub links: Vec<LinkPair>,
}

/// Adds `link -> target` to `out`: one link if `target` is a file, or the
/// folder `link` holding `target`'s items, expanded the same way, if it is
/// a folder.
fn expand_link(link: PathBuf, target: PathBuf, out: &mut ModFiles) -> Result<()> {
    let meta =
        fs::symlink_metadata(&target).with_context(|| format!("reading {}", target.display()))?;
    if !meta.is_dir() {
        out.links.push((link, target));
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(&target)
        .and_then(|dir| dir.collect::<std::io::Result<Vec<_>>>())
        .with_context(|| format!("reading {}", target.display()))?;
    entries.sort_by_key(|e| e.file_name());
    out.folders.push(link.clone());
    for entry in entries {
        expand_link(link.join(entry.file_name()), entry.path(), out)?;
    }
    Ok(())
}

/// `files` with every path spelled by `spelling`, without the folders and
/// links that are then there twice (the later link stays).
fn spelled(spelling: &mut Spelling, files: ModFiles) -> ModFiles {
    let mut folders: Vec<PathBuf> = Vec::with_capacity(files.folders.len());
    for folder in files.folders {
        let folder = spelling.spell(&folder);
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let links: Vec<LinkPair> = files
        .links
        .into_iter()
        .map(|(link, target)| (spelling.spell(&link), target))
        .collect();
    let links = links
        .iter()
        .enumerate()
        .filter(|(i, (link, _))| !links[i + 1..].iter().any(|(later, _)| later == link))
        .map(|(_, pair)| pair.clone())
        .collect();
    ModFiles { folders, links }
}

/// Why mod `i`'s folders or links (`mine`) cannot be placed, given which
/// mod links each file (`files`): the index of the mod to blame and the
/// reason. A file link where another mod deploys a folder is found from
/// the folder's side, and the later of the two mods is blamed.
fn find_clash(
    game_dir: &Path,
    i: usize,
    mine: &ModFiles,
    files: &HashMap<&Path, usize>,
) -> Option<(usize, anyhow::Error)> {
    let rel = |path: &Path| {
        path.strip_prefix(game_dir)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    for folder in &mine.folders {
        if let Some(&j) = files.get(folder.as_path()) {
            let reason = if j > i {
                anyhow!(
                    "{} is a folder another mod puts files into, so it can't be replaced \
                     with a file",
                    rel(folder)
                )
            } else {
                anyhow!(
                    "{} is a file another mod links, so files can't go inside it",
                    rel(folder)
                )
            };
            return Some((i.max(j), reason));
        }
        let is_file = fs::symlink_metadata(folder)
            .is_ok_and(|meta| !meta.is_dir() && !meta.file_type().is_symlink());
        if is_file {
            return Some((
                i,
                anyhow!(
                    "{} is a file in the game folder, so this mod can't put a folder there",
                    rel(folder)
                ),
            ));
        }
    }
    let paths = mine
        .folders
        .iter()
        .chain(mine.links.iter().map(|(link, _)| link));
    for path in paths {
        if let Some(file) = path.ancestors().skip(1).find(|a| files.contains_key(a)) {
            return Some((
                i,
                anyhow!(
                    "{} would go inside {}, which another mod links as a file",
                    rel(path),
                    rel(file)
                ),
            ));
        }
    }
    None
}

/// Expands every mod's links (`mods[i]` for mod i, in deploy order) into
/// folders and one link per file, so that no folder in the game directory
/// is ever a link.
///
/// A folder link would let the game write into the mod library: files it
/// creates while playing (logs, saves) would land in the mod's folder in
/// staging and be shared by every profile. With real folders they land in
/// the game directory. It also lets mods put files into the same folders:
/// a folder another mod deploys into merges with it, and where two mods
/// link the same file the later one wins.
///
/// Every folder and link is spelled as the game folder (as it is without
/// what `receipt`'s deploy put in) or an earlier mod spells it, ignoring
/// case, since that is how the game sees it (see `spelling`). Two of a
/// mod's links that are then the same path are one, the later.
///
/// Fails with the index of the mod that cannot be placed and why: a link
/// or folder inside a file another mod links, a file where another mod
/// deploys a folder, a folder where the game has a file, or a folder that
/// could not be read.
pub fn expand(
    game_dir: &Path,
    receipt: Option<&Receipt>,
    mods: Vec<Vec<LinkPair>>,
) -> Result<Vec<ModFiles>, (usize, anyhow::Error)> {
    let mut spelling = Spelling::new(game_dir, receipt);
    let mut expanded = Vec::with_capacity(mods.len());
    for (i, pairs) in mods.into_iter().enumerate() {
        let mut files = ModFiles::default();
        for (link, target) in pairs {
            expand_link(link, target, &mut files).map_err(|err| (i, err))?;
        }
        expanded.push(spelled(&mut spelling, files));
    }

    let mut files: HashMap<&Path, usize> = HashMap::new();
    for (i, m) in expanded.iter().enumerate() {
        for (link, _) in &m.links {
            files.insert(link, i);
        }
    }
    let clash = expanded
        .iter()
        .enumerate()
        .find_map(|(i, m)| find_clash(game_dir, i, m, &files));
    match clash {
        Some(clash) => Err(clash),
        None => Ok(expanded),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_manifest::FileRule;
    use tempfile::TempDir;

    fn rule(source: &str, target: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: target.into(),
        }
    }

    fn staged(files: &[&str]) -> (TempDir, PathBuf, PathBuf) {
        let root = TempDir::new().unwrap();
        let staging = root.path().join("staging");
        let game = root.path().join("game");
        fs::create_dir_all(&game).unwrap();
        for f in files {
            let path = staging.join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        (root, staging, game)
    }

    #[test]
    fn resolves_rsync_style_rules() {
        let (_root, staging, game) = staged(&["m/dir/a.txt"]);
        let root = staging.join("m");

        // trailing slash on source: contents merged into target
        let r = resolve_rule(&root, &game, "dir/", "merged/").unwrap();
        assert_eq!(r, vec![(game.join("merged/a.txt"), root.join("dir/a.txt"))]);
        // no slashes: item placed at the exact path (rename)
        let r = resolve_rule(&root, &game, "dir", "renamed").unwrap();
        assert_eq!(r, vec![(game.join("renamed"), root.join("dir"))]);
        // trailing slash on target: item placed inside, keeping its name
        let r = resolve_rule(&root, &game, "dir", "container/").unwrap();
        assert_eq!(r, vec![(game.join("container/dir"), root.join("dir"))]);
        // `./` places the item directly in the game folder
        let r = resolve_rule(&root, &game, "dir", "./").unwrap();
        assert_eq!(r, vec![(game.join("dir"), root.join("dir"))]);
    }

    #[test]
    fn the_whole_mod_can_go_into_the_game_folder() {
        let (_root, staging, game) = staged(&["CLEO/cleo/a.cs", "CLEO/CLEO.asi"]);
        let m = DeployMod {
            name: "CLEO".into(),
            files: Some(vec![rule("./", "./")]),
        };

        let links = mod_links(&m, &staging, &game).unwrap();

        let root = staging.join("CLEO");
        assert_eq!(
            links,
            vec![
                (game.join("CLEO.asi"), root.join("CLEO.asi")),
                (game.join("cleo"), root.join("cleo")),
            ]
        );
    }

    #[test]
    fn merged_contents_come_out_in_name_order() {
        let (_root, staging, game) = staged(&["m/d/c", "m/d/a", "m/d/b"]);
        let r = resolve_rule(&staging.join("m"), &game, "d/", "out/").unwrap();
        let names: Vec<_> = r
            .iter()
            .map(|(link, _)| link.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a", "b", "c"]);
    }

    #[test]
    fn a_mod_without_rules_is_one_link_into_modloader() {
        let (_root, staging, game) = staged(&["Cool Cars/file.txt"]);
        let m = DeployMod {
            name: "Cool Cars".into(),
            files: None,
        };

        let links = mod_links(&m, &staging, &game).unwrap();

        assert_eq!(
            links,
            vec![(game.join("modloader/Cool Cars"), staging.join("Cool Cars"))]
        );
    }

    #[test]
    fn a_mod_with_rules_gets_its_rules_in_order() {
        let (_root, staging, game) = staged(&["M/a.txt", "M/b.txt"]);
        let m = DeployMod {
            name: "M".into(),
            files: Some(vec![rule("b.txt", "b.txt"), rule("a.txt", "sub/")]),
        };

        let links = mod_links(&m, &staging, &game).unwrap();

        assert_eq!(
            links,
            vec![
                (game.join("b.txt"), staging.join("M/b.txt")),
                (game.join("sub/a.txt"), staging.join("M/a.txt")),
            ]
        );
    }

    #[test]
    fn bad_mods_are_reported_with_the_reason() {
        let (_root, staging, game) = staged(&["M/a.txt"]);
        let err = |m: DeployMod| format!("{:#}", mod_links(&m, &staging, &game).unwrap_err());
        let with = |name: &str, files| DeployMod {
            name: name.into(),
            files,
        };

        assert!(err(with("../escape", None)).contains("can't be used as a mod name"));
        assert!(err(with("Ghost", None)).contains("has no folder"));
        assert!(
            err(with("M", Some(vec![rule("a.txt", "../../evil")]))).contains("invalid file rules")
        );
        assert!(err(with("M", Some(vec![rule("nope.txt", "x")]))).contains("source doesn't exist"));
        assert!(err(with("M", Some(vec![rule("nodir/", "x/")]))).contains("reading"));
    }

    #[test]
    fn a_folder_becomes_real_folders_holding_one_link_per_file() {
        let (_root, staging, game) = staged(&["ML/modloader/.data/x", "ML/modloader/b.ini"]);
        fs::create_dir_all(staging.join("ML/modloader/.profiles")).unwrap();
        let mods = vec![vec![(game.join("modloader"), staging.join("ML/modloader"))]];

        let out = expand(&game, None, mods).unwrap();

        let ml = staging.join("ML/modloader");
        assert_eq!(
            out,
            [ModFiles {
                folders: vec![
                    game.join("modloader"),
                    game.join("modloader/.data"),
                    game.join("modloader/.profiles"),
                ],
                links: vec![
                    (game.join("modloader/.data/x"), ml.join(".data/x")),
                    (game.join("modloader/b.ini"), ml.join("b.ini")),
                ],
            }],
            "an empty folder is kept, and every folder comes before what is inside it"
        );
    }

    #[test]
    fn files_are_linked_as_they_are_and_mods_share_folders() {
        let (_root, staging, game) = staged(&["A/d/a", "B/d/b", "B/top"]);
        let mods = vec![
            vec![(game.join("d"), staging.join("A/d"))],
            vec![
                (game.join("d"), staging.join("B/d")),
                (game.join("top"), staging.join("B/top")),
            ],
        ];

        let out = expand(&game, None, mods).unwrap();

        assert_eq!(out[0].links, [(game.join("d/a"), staging.join("A/d/a"))]);
        assert_eq!(
            out[1].links,
            [
                (game.join("d/b"), staging.join("B/d/b")),
                (game.join("top"), staging.join("B/top")),
            ]
        );
        assert_eq!(out[1].folders, [game.join("d")]);
    }

    #[test]
    fn something_inside_a_linked_file_is_refused_naming_the_inner_mod() {
        let (_root, staging, game) = staged(&["A/file", "B/dir/x"]);
        let mods = vec![
            vec![(game.join("thing/inner"), staging.join("A/file"))],
            vec![(game.join("thing"), staging.join("A/file"))],
        ];

        let (index, err) = expand(&game, None, mods).unwrap_err();

        assert_eq!(index, 0);
        assert!(
            err.to_string()
                .contains("thing/inner would go inside thing, which another mod links as a file"),
            "{err}"
        );
    }

    #[test]
    fn a_file_where_another_mod_deploys_a_folder_blames_the_later_mod() {
        let (_root, staging, game) = staged(&["A/file", "B/dir/x"]);
        let file = vec![(game.join("dir"), staging.join("A/file"))];
        let folder = vec![(game.join("dir"), staging.join("B/dir"))];

        let (index, err) = expand(&game, None, vec![folder.clone(), file.clone()]).unwrap_err();
        assert_eq!(index, 1);
        assert!(
            err.to_string().contains("can't be replaced with a file"),
            "{err}"
        );

        let (index, err) = expand(&game, None, vec![file, folder]).unwrap_err();
        assert_eq!(index, 1);
        assert!(
            err.to_string()
                .contains("dir is a file another mod links, so files can't go inside it"),
            "{err}"
        );
    }

    #[test]
    fn a_folder_where_the_game_has_a_file_is_refused() {
        let (_root, staging, game) = staged(&["A/data/x"]);
        fs::write(game.join("data"), "stock").unwrap();

        let (index, err) = expand(
            &game,
            None,
            vec![vec![(game.join("data"), staging.join("A/data"))]],
        )
        .unwrap_err();

        assert_eq!(index, 0);
        assert!(
            err.to_string()
                .contains("data is a file in the game folder"),
            "{err}"
        );
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_reported() {
        let (_root, staging, game) = staged(&[]);
        let (index, err) = expand(
            &game,
            None,
            vec![vec![(game.join("x"), staging.join("missing"))]],
        )
        .unwrap_err();
        assert_eq!(index, 0);
        assert!(format!("{err:#}").contains("reading"), "{err:#}");
    }
}
