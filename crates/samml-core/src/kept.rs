//! The files a profile keeps from playing: whatever the game, a mod or the
//! player made in GAME_DIR while the profile was deployed (logs, mod saves,
//! settings a mod writes), and library files the game changed through a
//! link. They live in the profile's folder,
//! `PROFILES_DIR/<slug>/game/<path in GAME_DIR>`, and go back into the game
//! the next time the profile is deployed, so each profile has its own.
//!
//! Owns that folder's contents and the steps around a deploy:
//! - `snapshot`: what GAME_DIR holds before a deploy changes it, which the
//!   receipt records. Anything else there at teardown was made while the
//!   profile was in.
//! - `placement`: where the kept files can go back, given the mods' links.
//!   A kept file where a mod links one replaces that link (the game changed
//!   the mod's file, so the profile has its own copy). One that cannot go
//!   back stays kept. It goes back spelled as the game folder and the mods
//!   spell it, ignoring case (`spelling`), and `save` compares paths
//!   ignoring case too, so a kept item that went back in under another
//!   spelling is kept once, as it is now. `plan` and `deploy` both use it,
//!   so what the plan shows is what deploy does.
//! - `place`: putting them in, setting aside a stock file in the way as a
//!   link does (`backups`).
//! - `save` then `remove`, before teardown: the profile's folder becomes
//!   exactly what was made while it was in (a kept file the game deleted is
//!   no longer kept), then those files leave the game.
//!
//! Saving builds the new folder beside the old one and swaps it in, and the
//! receipt says how far deploy and teardown got (`placed_done`,
//! `kept_saved`), so stopping at any point loses nothing: running teardown
//! again finishes the job. Files are copied, never moved, because the
//! profiles folder and the game can be on different filesystems.
//!
//! Stock game files are never kept, even if the game changed them. A
//! receipt from an older version has no snapshot, so nothing is kept from
//! it. `repair` doesn't trust the receipt, so it leaves kept files in the
//! game. Depends on `receipt`, `backups`, `spelling` and `links` (the
//! mods' files).

use crate::backups;
use crate::links::ModFiles;
use crate::receipt::{Receipt, Stamp};
use crate::spelling::{self, Spelling};
use anyhow::{Context, Result};
use samml_manifest::KeptProblem;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The folder inside a profile's folder that mirrors GAME_DIR.
const GAME: &str = "game";
/// Where a new set of kept files is built before it is swapped in.
const GAME_NEW: &str = "game.new";
/// Where the old set goes while the new one is swapped in.
const GAME_OLD: &str = "game.old";
/// The end of the name of a kept file still being copied into the game.
const PART_SUFFIX: &str = ".samml-part";

/// What a profile keeps: folders (each listed before what is in it) and
/// files, relative to GAME_DIR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    /// Kept folders, also empty ones.
    pub folders: Vec<PathBuf>,
    /// Kept files.
    pub files: Vec<PathBuf>,
}

/// Where the kept files can go back into the game. Paths are relative to
/// GAME_DIR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    /// Kept folders to create, shallowest first: those neither the game nor
    /// a mod has.
    pub folders: Vec<PathBuf>,
    /// Kept files to put in.
    pub files: Vec<PathBuf>,
    /// Where a kept file is kept, by where it goes in, for each one that
    /// goes in spelled differently (see `spelling`).
    pub kept_as: HashMap<PathBuf, PathBuf>,
    /// Mod links a kept file goes in place of, so they are not made.
    pub replaced_links: HashSet<PathBuf>,
    /// Kept files and folders that cannot go back, and why. Only the
    /// outermost is listed: what is inside it stays kept with it.
    pub cannot: Vec<KeptProblem>,
}

/// What saving kept for the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    /// The files and folders made while the profile was in, relative to
    /// GAME_DIR. A new folder is one entry, however much it holds.
    pub kept: Vec<String>,
    /// Library files the game changed through a link, by their path in
    /// GAME_DIR. The profile keeps its own copy of each from now on.
    pub changed_in_library: Vec<String>,
}

/// The folder of a profile's kept files, inside its folder `profile_dir`
/// (see `profiles::kept_dir`).
fn game_dir_of(profile_dir: &Path) -> PathBuf {
    profile_dir.join(GAME)
}

/// The set of kept files to read: `game`, or `game.old` if a swap was
/// stopped between taking the old set away and putting the new one in.
fn current(profile_dir: &Path) -> Option<PathBuf> {
    [GAME, GAME_OLD]
        .into_iter()
        .map(|name| profile_dir.join(name))
        .find(|dir| dir.is_dir())
}

fn rel_string(rel: &Path) -> String {
    rel.to_string_lossy().into_owned()
}

/// Entries of `dir`, sorted by name.
fn sorted_entries(dir: &Path) -> Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(dir)
        .and_then(|d| d.collect::<std::io::Result<Vec<_>>>())
        .with_context(|| format!("reading {}", dir.display()))?;
    entries.sort_by_key(|e| e.file_name());
    Ok(entries)
}

fn read_into(dir: &Path, rel: &Path, out: &mut Kept) -> Result<()> {
    for entry in sorted_entries(dir)? {
        let rel = rel.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            out.folders.push(rel.clone());
            read_into(&entry.path(), &rel, out)?;
        } else if kind.is_file() {
            out.files.push(rel);
        }
    }
    Ok(())
}

/// What the profile whose folder is `profile_dir` keeps. Nothing if it has
/// no folder yet.
pub fn read(profile_dir: &Path) -> Result<Kept> {
    let mut kept = Kept::default();
    if let Some(dir) = current(profile_dir) {
        read_into(&dir, Path::new(""), &mut kept)?;
    }
    Ok(kept)
}

/// True if `name`, directly in GAME_DIR, is SAMML's own (the receipt,
/// backups and the like).
fn is_samml_own(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with(".samml")
}

fn snapshot_into(dir: &Path, rel: &Path, out: &mut BTreeSet<String>) -> Result<()> {
    for entry in sorted_entries(dir)? {
        if rel.as_os_str().is_empty() && is_samml_own(&entry.file_name()) {
            continue;
        }
        let rel = rel.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        out.insert(rel_string(&rel));
        if kind.is_dir() {
            snapshot_into(&entry.path(), &rel, out)?;
        }
    }
    Ok(())
}

/// Every real file and folder in GAME_DIR (not links, and not SAMML's own),
/// relative to it.
pub fn snapshot(game_dir: &Path) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    snapshot_into(game_dir, Path::new(""), &mut out)?;
    Ok(out)
}

/// What is at `rel` in the game, as far as putting kept files back goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameItem {
    File,
    Folder,
}

/// The game's own item at `rel`, ignoring what the current deploy
/// (`receipt`) put there or what was made while it was in, since tearing
/// it down removes those first.
fn game_item(game_dir: &Path, rel: &Path, receipt: Option<&Receipt>) -> Option<GameItem> {
    let meta = fs::symlink_metadata(game_dir.join(rel)).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    if receipt.is_some_and(|receipt| !receipt.was_there_before(&rel_string(rel))) {
        return None;
    }
    Some(if meta.is_dir() {
        GameItem::Folder
    } else {
        GameItem::File
    })
}

/// Where the profile's kept files (`kept`) can go back, given the mods'
/// folders and links (`mods`, absolute paths in `game_dir`). `receipt` is
/// what is deployed now, whose own items don't count (see `game_item`);
/// deploy passes `None`, having torn it down already.
///
/// Each kept item goes back spelled as the game folder or the mods spell
/// it, ignoring case (see `spelling`), so that it joins the folder the game
/// sees rather than making another beside it.
pub fn placement(
    game_dir: &Path,
    kept: &Kept,
    mods: &[ModFiles],
    receipt: Option<&Receipt>,
) -> Placement {
    let rel = |path: &Path| path.strip_prefix(game_dir).unwrap_or(path).to_path_buf();
    let mut spelling = Spelling::new(game_dir, receipt);
    for m in mods {
        for path in m.folders.iter().chain(m.links.iter().map(|(link, _)| link)) {
            spelling.spell(path);
        }
    }
    let mut kept_as = HashMap::new();
    let mut spell = |path: &PathBuf| {
        let spelled = spelling.spell_relative(path);
        if &spelled != path {
            kept_as.insert(spelled.clone(), path.clone());
        }
        spelled
    };
    let kept = Kept {
        folders: kept.folders.iter().map(&mut spell).collect(),
        files: kept.files.iter().map(&mut spell).collect(),
    };
    let links: HashSet<PathBuf> = mods
        .iter()
        .flat_map(|m| m.links.iter().map(|(link, _)| rel(link)))
        .collect();
    // Every folder the mods' files need, which deploy makes if it is not
    // there.
    let mut mod_folders: HashSet<PathBuf> = HashSet::new();
    for m in mods {
        let paths = m.folders.iter().cloned().chain(
            m.links
                .iter()
                .filter_map(|(link, _)| link.parent().map(Path::to_path_buf)),
        );
        for path in paths {
            for ancestor in rel(&path).ancestors() {
                if !ancestor.as_os_str().is_empty() {
                    mod_folders.insert(ancestor.to_path_buf());
                }
            }
        }
    }

    let mut out = Placement::default();
    let refuse = |out: &mut Placement, path: &Path, reason: String| {
        out.cannot.push(KeptProblem {
            path: rel_string(path),
            reason,
        });
    };
    // Inside something that cannot go back, so it stays kept with that.
    let blocked = |out: &Placement, path: &Path| {
        out.cannot
            .iter()
            .any(|c| path.starts_with(Path::new(&c.path)))
    };
    // Why `path` can't be inside its folders, if it can't: one of them is a
    // file a mod links, or a file in the game.
    let inside_a_file = |path: &Path| {
        path.ancestors()
            .skip(1)
            .filter(|a| !a.as_os_str().is_empty())
            .find_map(|a| {
                if links.contains(a) {
                    Some(format!("{} is a file a mod puts there", a.display()))
                } else if game_item(game_dir, a, receipt) == Some(GameItem::File) {
                    Some(format!("{} is a file in the game", a.display()))
                } else {
                    None
                }
            })
    };

    for folder in &kept.folders {
        if blocked(&out, folder) {
            continue;
        }
        if let Some(reason) = inside_a_file(folder) {
            refuse(&mut out, folder, reason);
        } else if links.contains(folder) {
            refuse(&mut out, folder, "a mod puts a file there".into());
        } else {
            match game_item(game_dir, folder, receipt) {
                Some(GameItem::File) => {
                    refuse(&mut out, folder, "the game has a file there".into());
                }
                Some(GameItem::Folder) => {}
                None if mod_folders.contains(folder) => {}
                None => out.folders.push(folder.clone()),
            }
        }
    }
    for file in &kept.files {
        if blocked(&out, file) {
            continue;
        }
        if let Some(reason) = inside_a_file(file) {
            refuse(&mut out, file, reason);
        } else if mod_folders.contains(file) {
            refuse(&mut out, file, "a mod puts a folder there".into());
        } else if game_item(game_dir, file, receipt) == Some(GameItem::Folder) {
            refuse(&mut out, file, "the game has a folder there".into());
        } else {
            if links.contains(file) {
                out.replaced_links.insert(file.clone());
            }
            out.files.push(file.clone());
        }
    }
    kept_as.retain(|to, _| out.files.contains(to));
    out.kept_as = kept_as;
    out
}

/// Copies `from` to `to` through a temporary file next to `to`, so `to` is
/// either whole or not there.
fn copy_whole(from: &Path, to: &Path) -> Result<()> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let part = to.with_file_name(format!(".{name}{PART_SUFFIX}"));
    fs::copy(from, &part)
        .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    fs::rename(&part, to).with_context(|| format!("putting {} in place", to.display()))
}

/// Puts the profile's kept files back into the game, as `placement` says,
/// after the mods are linked. A stock file where one goes is set aside
/// first, as for a link.
pub fn place(game_dir: &Path, profile_dir: &Path, placement: &Placement) -> Result<()> {
    let Some(store) = current(profile_dir) else {
        return Ok(());
    };
    for folder in &placement.folders {
        let path = game_dir.join(folder);
        fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
    }
    for file in &placement.files {
        let path = game_dir.join(file);
        backups::move_aside(game_dir, &path)?;
        let kept_as = placement.kept_as.get(file).unwrap_or(file);
        copy_whole(&store.join(kept_as), &path)?;
    }
    Ok(())
}

/// What `find_made` found: files and folders made while the profile was
/// in (relative to GAME_DIR, folders before what is in them), the
/// outermost of them for reports, and half-copied kept files to clear up.
#[derive(Debug, Default)]
struct Made {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    outermost: Vec<PathBuf>,
    parts: Vec<PathBuf>,
}

/// The receipt's paths, as sets for walking the game folder.
struct Recorded<'a> {
    game_files: &'a BTreeSet<String>,
    created_dirs: HashSet<&'a str>,
    /// Links and kept files deploy put in: a real file there now is the
    /// game's, even where a stock file was before.
    put_in: HashSet<&'a str>,
}

fn find_made_in(
    dir: &Path,
    rel: &Path,
    inside_made: bool,
    recorded: &Recorded,
    out: &mut Made,
) -> Result<()> {
    for entry in sorted_entries(dir)? {
        let name = entry.file_name();
        if rel.as_os_str().is_empty() && is_samml_own(&name) {
            continue;
        }
        let rel = rel.join(&name);
        if name.to_string_lossy().ends_with(PART_SUFFIX) {
            out.parts.push(rel);
            continue;
        }
        let kind = entry.file_type()?;
        let rel_str = rel_string(&rel);
        if kind.is_symlink() {
            continue;
        } else if kind.is_dir() {
            let known = recorded.game_files.contains(&rel_str)
                || recorded.created_dirs.contains(rel_str.as_str());
            let made = inside_made || !known;
            if made {
                if !inside_made {
                    out.outermost.push(rel.clone());
                }
                out.folders.push(rel.clone());
            }
            find_made_in(&entry.path(), &rel, made, recorded, out)?;
        } else {
            let made = inside_made
                || recorded.put_in.contains(rel_str.as_str())
                || !recorded.game_files.contains(&rel_str);
            if made {
                if !inside_made {
                    out.outermost.push(rel.clone());
                }
                out.files.push(rel);
            }
        }
    }
    Ok(())
}

/// What was made in the game folder while the receipt's profile was in, or
/// `None` if the receipt is from a version that kept nothing.
fn find_made(game_dir: &Path, receipt: &Receipt) -> Result<Option<Made>> {
    let Some(game_files) = &receipt.game_files else {
        return Ok(None);
    };
    let recorded = Recorded {
        game_files,
        created_dirs: receipt.created_dirs.iter().map(String::as_str).collect(),
        put_in: receipt
            .links
            .iter()
            .chain(&receipt.placed_files)
            .map(String::as_str)
            .collect(),
    };
    let mut made = Made::default();
    find_made_in(game_dir, Path::new(""), false, &recorded, &mut made)?;
    Ok(Some(made))
}

/// One item of a new set of kept files: a folder, or a file and where to
/// copy it from.
enum Item {
    Folder,
    File(PathBuf),
}

/// Builds the new set of kept files in `profile_dir/game.new` and swaps it
/// in for `game`.
fn write_set(profile_dir: &Path, items: &[(PathBuf, Item)]) -> Result<()> {
    let new = profile_dir.join(GAME_NEW);
    if fs::symlink_metadata(&new).is_ok() {
        fs::remove_dir_all(&new).with_context(|| format!("removing {}", new.display()))?;
    }
    fs::create_dir_all(&new).with_context(|| format!("creating {}", new.display()))?;
    for (rel, item) in items {
        let dest = new.join(rel);
        match item {
            Item::Folder => {
                fs::create_dir_all(&dest).with_context(|| format!("creating {}", dest.display()))?
            }
            Item::File(source) => {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .with_context(|| format!("creating {}", parent.display()))?;
                }
                fs::copy(source, &dest).with_context(|| {
                    format!("copying {} to {}", source.display(), dest.display())
                })?;
            }
        }
    }

    let game = game_dir_of(profile_dir);
    let old = profile_dir.join(GAME_OLD);
    if game.is_dir() {
        if fs::symlink_metadata(&old).is_ok() {
            fs::remove_dir_all(&old).with_context(|| format!("removing {}", old.display()))?;
        }
        fs::rename(&game, &old).with_context(|| format!("moving {} aside", game.display()))?;
    }
    fs::rename(&new, &game).with_context(|| format!("saving {}", game.display()))?;
    if fs::symlink_metadata(&old).is_ok() {
        fs::remove_dir_all(&old).with_context(|| format!("removing {}", old.display()))?;
    }
    Ok(())
}

/// Saves what was made in the game folder while the receipt's profile was
/// in into its folder `profile_dir`, replacing what it kept before, and
/// says what was kept. Changes nothing in the game folder; `remove` does
/// that once the receipt says this is done. Nothing is saved from a
/// receipt of an older version.
///
/// The new set is what was made in the game, the library files the game
/// changed through a link, and the kept items deploy could not put back
/// (all of them if deploy was stopped before it had put them all in).
pub fn save(game_dir: &Path, profile_dir: &Path, receipt: &Receipt) -> Result<Saved> {
    let Some(made) = find_made(game_dir, receipt)? else {
        return Ok(Saved::default());
    };
    let mut items: Vec<(PathBuf, Item)> = Vec::new();
    for folder in &made.folders {
        items.push((folder.clone(), Item::Folder));
    }
    for file in &made.files {
        items.push((file.clone(), Item::File(game_dir.join(file))));
    }

    let mut saved = Saved {
        kept: made.outermost.iter().map(|p| rel_string(p)).collect(),
        changed_in_library: Vec::new(),
    };
    let made_files: HashSet<&PathBuf> = made.files.iter().collect();
    for (rel, stamp) in &receipt.library_stamps {
        let link = game_dir.join(rel);
        let Ok(target) = fs::read_link(&link) else {
            continue;
        };
        let target = link.parent().unwrap_or(game_dir).join(target);
        let rel = PathBuf::from(rel);
        if target.is_file() && Stamp::of(&target) != Some(*stamp) && !made_files.contains(&rel) {
            saved.changed_in_library.push(rel_string(&rel));
            items.push((rel, Item::File(target)));
        }
    }

    if let Some(store) = current(profile_dir) {
        let old = read(profile_dir)?;
        // Paths compare ignoring case, as the game sees them: a kept item
        // may have gone back in spelled as the game folder spells it.
        let placed: HashSet<String> = receipt
            .placed_files
            .iter()
            .chain(&receipt.placed_folders)
            .map(|rel| spelling::fold(Path::new(rel)))
            .collect();
        let taken: HashMap<String, bool> = items
            .iter()
            .map(|(rel, item)| (spelling::fold(rel), matches!(item, Item::File(_))))
            .collect();
        // Whether an old item can still go into the new set: nothing new
        // is at its path, and none of its folders is a new file.
        let free = |rel: &Path| {
            !taken.contains_key(&spelling::fold(rel))
                && !rel
                    .ancestors()
                    .skip(1)
                    .any(|a| taken.get(&spelling::fold(a)).copied().unwrap_or(false))
        };
        let carried = |rel: &Path| !receipt.placed_done || !placed.contains(&spelling::fold(rel));
        // A folder something new is in comes with it, spelled as it is now.
        let holds_new = |folder: &Path| {
            let folder = spelling::fold(folder);
            taken.keys().any(|rel| {
                Path::new(rel)
                    .ancestors()
                    .skip(1)
                    .any(|a| a.as_os_str() == folder.as_str())
            })
        };
        for folder in &old.folders {
            if carried(folder) && free(folder) && !holds_new(folder) {
                items.push((folder.clone(), Item::Folder));
            }
        }
        for file in &old.files {
            if carried(file) && free(file) {
                items.push((file.clone(), Item::File(store.join(file))));
            }
        }
    }

    write_set(profile_dir, &items)?;
    Ok(saved)
}

/// Takes what was made while the receipt's profile was in out of the game
/// folder, once `save` has kept it: its files, then its folders deepest
/// first, and any half-copied kept file. Leaves a folder that still holds
/// something else (a link the game put there, say).
pub fn remove(game_dir: &Path, receipt: &Receipt) -> Result<()> {
    let Some(made) = find_made(game_dir, receipt)? else {
        return Ok(());
    };
    for file in made.files.iter().chain(&made.parts) {
        let path = game_dir.join(file);
        fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    }
    for folder in made.folders.iter().rev() {
        let path = game_dir.join(folder);
        match fs::remove_dir(&path) {
            Ok(()) => {}
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => {}
            Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }
    Ok(())
}
