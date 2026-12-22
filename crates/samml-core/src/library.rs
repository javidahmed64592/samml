//! The mod library: the mods in `STAGING_DIR`.
//!
//! Every folder directly inside STAGING_DIR is a mod, and the folder name is
//! the mod's name (also its `modloader/<name>` folder, so it is what shows
//! in game). Dropping a folder into staging makes it available.
//!
//! Each mod has a stable id, which is what profiles refer to, so renaming a
//! mod only ever changes this library. Ids, names and deploy rules live in
//! one file, `STAGING_DIR/.samml_library.json`, so zipping the staging
//! directory backs up the mods and their rules together. Folders dropped in
//! by hand get an id the next time the library is listed (`list_mods`).
//! Such a folder's name may break the naming rules (it is then listed with
//! the problem); it can still be renamed to a valid name, or deleted.
//!
//! A copy into a mod's folder runs without the app's lock, so the app can
//! be closed in the middle of one. The mod's entry says so while it runs
//! (`unfinished`): `add_mod` writes a new mod already marked, and the
//! caller clears the mark once the files are in (`clear_unfinished`). A
//! mark left by a copy that never finished makes a new mod a problem (it
//! may be missing files, so it can't be deployed) and an existing one a
//! warning (some added files may be missing).
//!
//! A folder renamed outside the app becomes a new mod, and the old entry's
//! folder is missing. Relinking (`relink_mod`) gives the old entry the new
//! folder and drops the new entry, so the old id, and with it every profile
//! and rule, carries on.
//!
//! This module only knows about staging. Which profiles use a mod is
//! `usage`'s concern; adding a mod to a profile is `profile_mods`.

use crate::{paths, rules, slug};
use anyhow::{Context, Result, anyhow, bail};
use samml_manifest::{FileRule, Library, LibraryMod, ModSettings, UnfinishedCopy};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// The library file's name, inside STAGING_DIR.
pub const LIBRARY_FILE: &str = ".samml_library.json";

// --- The library file ----------------------------------------------------

fn library_path(staging_dir: &Path) -> PathBuf {
    staging_dir.join(LIBRARY_FILE)
}

/// A missing file is an empty library.
pub fn load_library(staging_dir: &Path) -> Result<Library> {
    let path = library_path(staging_dir);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("parsing library file {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Library::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Atomic (temp file, then rename), so a crash never leaves a half-written
/// library.
fn save_library(staging_dir: &Path, library: &Library) -> Result<()> {
    fs::create_dir_all(staging_dir)
        .with_context(|| format!("creating {}", staging_dir.display()))?;
    let path = library_path(staging_dir);
    let tmp = staging_dir.join(format!("{LIBRARY_FILE}.tmp"));
    fs::write(&tmp, serde_json::to_string_pretty(library)?)
        .with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("saving {}", path.display()))
}

// --- Ids and names -------------------------------------------------------

/// A new id for a mod called `name`: a slug of the name plus a short random
/// suffix (`widescreen_fix-3fa9`), not used by any mod in the library. It
/// never changes, even if the mod is renamed.
fn new_id(library: &Library, name: &str) -> String {
    let base = slug::slugify_or(name, "mod");
    loop {
        let candidate = format!("{base}-{}", slug::random_suffix());
        if !library.mods.contains_key(&candidate) {
            return candidate;
        }
    }
}

/// Names of the visible folders in staging (hidden ones, with a leading
/// `.`, are never mods).
fn folder_names(staging_dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    if !staging_dir.is_dir() {
        return Ok(names);
    }
    for entry in fs::read_dir(staging_dir)
        .with_context(|| format!("reading staging directory {}", staging_dir.display()))?
    {
        let entry = entry?;
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    Ok(names)
}

/// The mod's folder in staging. Errors if `name` could point anywhere other
/// than a direct child of `staging_dir`.
pub fn mod_dir(staging_dir: &Path, name: &str) -> Result<PathBuf> {
    paths::validate_component(name)
        .map_err(|reason| anyhow!("“{name}” isn't a valid mod name: {reason}"))?;
    Ok(staging_dir.join(name))
}

/// The folder of a mod already in the library. Its name may break the
/// naming rules (a folder dropped in by hand, such as one ending in a
/// space), so that the player can still rename or delete it; anything that
/// is not a single folder directly inside `staging_dir` is still refused.
fn existing_mod_dir(staging_dir: &Path, name: &str) -> Result<PathBuf> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) if !name.contains(['/', '\0']) => {
            Ok(staging_dir.join(name))
        }
        _ => bail!("“{name}” isn't a folder inside the library"),
    }
}

/// The library entry for `id`.
pub fn entry<'a>(library: &'a Library, id: &str) -> Result<&'a ModSettings> {
    library
        .mods
        .get(id)
        .with_context(|| format!("there is no mod with id “{id}” in the library"))
}

/// `name` must be a valid folder name and must not clash (ignoring case)
/// with another mod's folder or name. `except` is the mod being renamed,
/// which may keep or re-case its own name.
fn validate_new_name(
    staging_dir: &Path,
    library: &Library,
    name: &str,
    except: Option<&str>,
) -> Result<()> {
    paths::validate_component(name)
        .map_err(|reason| anyhow!("“{name}” isn't a valid mod name: {reason}"))?;
    let own = except.and_then(|id| library.mods.get(id)).map(|m| &m.name);
    let taken: HashSet<String> = folder_names(staging_dir)?
        .into_iter()
        .chain(library.mods.values().map(|m| m.name.clone()))
        .filter(|existing| Some(existing) != own)
        .map(|existing| existing.to_lowercase())
        .collect();
    if taken.contains(&name.to_lowercase()) {
        bail!("there's already a mod called “{name}”: choose another name");
    }
    Ok(())
}

/// Why each of `names`, for mods about to be added together, can't be
/// used, or `None` for a name that can: each must be valid, not taken by a
/// mod already there, and not used by another of `names` (ignoring case).
pub fn check_new_names(staging_dir: &Path, names: &[String]) -> Result<Vec<Option<String>>> {
    let library = load_library(staging_dir)?;
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    for name in names {
        if !seen.insert(name.to_lowercase()) {
            repeated.insert(name.to_lowercase());
        }
    }
    names
        .iter()
        .map(|name| {
            if let Err(err) = validate_new_name(staging_dir, &library, name, None) {
                return Ok(Some(format!("{err:#}")));
            }
            Ok(repeated
                .contains(&name.to_lowercase())
                .then(|| format!("more than one of the new mods is called “{name}”")))
        })
        .collect()
}

// --- Reading -------------------------------------------------------------

/// The problem of a profile's entry whose mod was deleted from the library.
pub const DELETED: &str = "it's no longer in the library: remove it from this profile";

/// The problem of a mod whose folder is gone, worded to follow its name.
pub const FOLDER_GONE: &str =
    "its folder is gone from the library: choose its folder in the Library to find it again";

/// The problem of a mod whose adding didn't finish, worded to follow its name.
pub const NOT_FINISHED: &str =
    "adding it didn't finish, so some of its files may be missing: delete it and add it again";

/// The problem of a mod whose files are being copied in right now.
pub const STILL_COPYING: &str = "its files are still being copied in";

/// The warning for a mod that files were being added to when the copy
/// stopped, worded to follow its name.
pub const FILES_NOT_FINISHED: &str = "adding files to it didn't finish, so some of them may be \
     missing: add them again, or dismiss this if the mod works";

/// Why a mod can't be used because a copy into it didn't finish, or `None`.
pub fn unfinished_problem(settings: &ModSettings) -> Option<String> {
    (settings.unfinished == Some(UnfinishedCopy::NewMod)).then(|| NOT_FINISHED.to_string())
}

/// What the player should know about a copy into the mod that didn't finish
/// but doesn't stop it being used, or `None`.
pub fn unfinished_warning(settings: &ModSettings) -> Option<String> {
    (settings.unfinished == Some(UnfinishedCopy::AddedFiles))
        .then(|| FILES_NOT_FINISHED.to_string())
}

/// Gives an id to every visible folder that has none, saving the library
/// only if something was added. Returns the up-to-date library.
pub fn sync_library(staging_dir: &Path) -> Result<Library> {
    let mut library = load_library(staging_dir)?;
    let known: HashSet<String> = library.mods.values().map(|m| m.name.clone()).collect();
    let mut changed = false;
    for folder in folder_names(staging_dir)? {
        if !known.contains(&folder) {
            let id = new_id(&library, &folder);
            library.mods.insert(
                id,
                ModSettings {
                    name: folder,
                    files: None,
                    unfinished: None,
                },
            );
            changed = true;
        }
    }
    if changed {
        save_library(staging_dir, &library)?;
    }
    Ok(library)
}

/// Every mod in the library, sorted by name, with its deploy rules and any
/// problem that stops it being used. Registers new folders first (see
/// `sync_library`), so this is the call the UI makes when it opens.
pub fn list_mods(staging_dir: &Path) -> Result<Vec<LibraryMod>> {
    let library = sync_library(staging_dir)?;
    let folders: HashSet<String> = folder_names(staging_dir)?.into_iter().collect();
    let mut mods: Vec<LibraryMod> = library
        .mods
        .into_iter()
        .map(|(id, settings)| {
            let folder_missing = !folders.contains(&settings.name);
            let problem = if folder_missing {
                Some(FOLDER_GONE.to_string())
            } else {
                paths::validate_component(&settings.name)
                    .err()
                    .map(|reason| {
                        format!("“{}” can't be used as a mod name: {reason}", settings.name)
                    })
                    .or_else(|| unfinished_problem(&settings))
            };
            let warning = unfinished_warning(&settings);
            LibraryMod {
                id,
                name: settings.name,
                files: settings.files,
                problem,
                folder_missing,
                warning,
                unfinished: settings.unfinished,
                left_out: Vec::new(),
            }
        })
        .collect();
    mods.sort_by_cached_key(|m| (m.name.to_lowercase(), m.id.clone()));
    Ok(mods)
}

// --- Editing -------------------------------------------------------------

/// Creates an empty mod folder named `name`, ready for files to be copied
/// in, and returns the new mod's id and folder. `files` are its deploy rules
/// (`None` or empty deploys it to `modloader/<name>`). The mod is marked as
/// a new mod whose copy hasn't finished, in the same write that adds it;
/// clear the mark with `clear_unfinished` once its files are in.
pub fn add_mod(
    staging_dir: &Path,
    name: &str,
    files: Option<Vec<FileRule>>,
) -> Result<(String, PathBuf)> {
    let mut library = load_library(staging_dir)?;
    validate_new_name(staging_dir, &library, name, None)?;
    let files = rules::normalize_rules(files)?;
    let dir = mod_dir(staging_dir, name)?;
    fs::create_dir_all(staging_dir)
        .with_context(|| format!("creating {}", staging_dir.display()))?;
    fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;

    let id = new_id(&library, name);
    library.mods.insert(
        id.clone(),
        ModSettings {
            name: name.to_string(),
            files,
            unfinished: Some(UnfinishedCopy::NewMod),
        },
    );
    if let Err(err) = save_library(staging_dir, &library) {
        let _ = fs::remove_dir(&dir);
        return Err(err);
    }
    Ok((id, dir))
}

/// Renames the mod: its folder in staging and its name in the library. Its
/// id does not change, so no profile needs updating; the game folder
/// follows on the next deploy.
pub fn rename_mod(staging_dir: &Path, id: &str, new_name: &str) -> Result<()> {
    let mut library = load_library(staging_dir)?;
    let old_name = entry(&library, id)?.name.clone();
    let old_dir = existing_mod_dir(staging_dir, &old_name)?;
    if !old_dir.is_dir() {
        bail!(
            "the folder “{old_name}” is missing from {}",
            staging_dir.display()
        );
    }
    validate_new_name(staging_dir, &library, new_name, Some(id))?;
    let new_dir = mod_dir(staging_dir, new_name)?;

    fs::rename(&old_dir, &new_dir)
        .with_context(|| format!("renaming {} to {}", old_dir.display(), new_dir.display()))?;

    if let Some(settings) = library.mods.get_mut(id) {
        settings.name = new_name.to_string();
    }
    if let Err(err) = save_library(staging_dir, &library) {
        let _ = fs::rename(&new_dir, &old_dir);
        return Err(err);
    }
    Ok(())
}

/// Sets where the mod's files are deployed. `None` (or an empty list)
/// deploys the whole mod folder to `modloader/<name>`.
pub fn set_mod_files(staging_dir: &Path, id: &str, files: Option<Vec<FileRule>>) -> Result<()> {
    let mut library = load_library(staging_dir)?;
    entry(&library, id)?;
    let files = rules::normalize_rules(files)?;
    if let Some(settings) = library.mods.get_mut(id) {
        settings.files = files;
    }
    save_library(staging_dir, &library)
}

/// Marks the mod as having files added to it, before they are copied, so a
/// copy that never finishes is known. Says whether it set the mark: an
/// existing one stays as it is (a new mod's stays, as it is still a mod
/// that was never complete).
pub fn mark_adding_files(staging_dir: &Path, id: &str) -> Result<bool> {
    let mut library = load_library(staging_dir)?;
    entry(&library, id)?;
    match library.mods.get_mut(id) {
        Some(settings) if settings.unfinished.is_none() => {
            settings.unfinished = Some(UnfinishedCopy::AddedFiles);
            save_library(staging_dir, &library)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Clears the mod's mark if it is `which`, once that copy has ended (or the
/// player has dismissed the warning it left). Any other mark stays.
pub fn clear_unfinished(staging_dir: &Path, id: &str, which: UnfinishedCopy) -> Result<()> {
    let mut library = load_library(staging_dir)?;
    entry(&library, id)?;
    if let Some(settings) = library.mods.get_mut(id)
        && settings.unfinished == Some(which)
    {
        settings.unfinished = None;
        save_library(staging_dir, &library)?;
    }
    Ok(())
}

/// Deletes the mod's folder (if it still exists) and its library entry.
/// Profiles that use the mod are not touched here; see
/// `usage::delete_mod_everywhere`.
pub fn delete_mod(staging_dir: &Path, id: &str) -> Result<()> {
    let mut library = load_library(staging_dir)?;
    let name = entry(&library, id)?.name.clone();
    let dir = existing_mod_dir(staging_dir, &name)?;
    if dir.is_dir() {
        fs::remove_dir_all(&dir).with_context(|| format!("deleting {}", dir.display()))?;
    }
    library.mods.remove(id);
    save_library(staging_dir, &library)
}

/// Checks that the mod `id`, whose folder is missing, can be relinked to
/// the folder of the mod `folder_id` (see `relink_mod`), and returns that
/// folder's name. Changes nothing.
pub fn check_relink(staging_dir: &Path, id: &str, folder_id: &str) -> Result<String> {
    let library = load_library(staging_dir)?;
    check_relink_in(staging_dir, &library, id, folder_id)
}

fn check_relink_in(
    staging_dir: &Path,
    library: &Library,
    id: &str,
    folder_id: &str,
) -> Result<String> {
    let old = entry(library, id)?;
    let chosen = entry(library, folder_id)?;
    if id == folder_id {
        bail!("a mod can't be given its own folder");
    }
    let folders: HashSet<String> = folder_names(staging_dir)?.into_iter().collect();
    if folders.contains(&old.name) {
        bail!(
            "the folder “{}” of this mod isn't missing, so it can't be given another",
            old.name
        );
    }
    if !folders.contains(&chosen.name) {
        bail!(
            "the folder “{}” is missing from {}",
            chosen.name,
            staging_dir.display()
        );
    }
    if chosen.unfinished.is_some() {
        bail!(
            "files were being copied into “{}” and that didn't finish, so it can't be used",
            chosen.name
        );
    }
    Ok(chosen.name.clone())
}

/// Relinks the mod `id`, whose folder is missing, to the folder of the mod
/// `folder_id`, which was most likely made when the player renamed the
/// folder by hand. The mod takes that folder's name and keeps its id, rules
/// and any mark of a copy that didn't finish; the entry `folder_id` is
/// removed, in the same write. No folder is touched. Profiles that use
/// `folder_id` must be switched to `id` first; see
/// `usage::relink_mod_everywhere`.
pub fn relink_mod(staging_dir: &Path, id: &str, folder_id: &str) -> Result<()> {
    let mut library = load_library(staging_dir)?;
    let name = check_relink_in(staging_dir, &library, id, folder_id)?;
    library.mods.remove(folder_id);
    if let Some(settings) = library.mods.get_mut(id) {
        settings.name = name;
    }
    save_library(staging_dir, &library)
}

/// Adds a mod as `add_mod` does, with its copy already finished: a mod to
/// test with.
#[cfg(test)]
pub(crate) fn add_finished_mod(
    staging_dir: &Path,
    name: &str,
    files: Option<Vec<FileRule>>,
) -> Result<(String, PathBuf)> {
    let (id, dir) = add_mod(staging_dir, name, files)?;
    clear_unfinished(staging_dir, &id, UnfinishedCopy::NewMod)?;
    Ok((id, dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn rule(source: &str, target: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: target.into(),
        }
    }

    fn names(staging: &Path) -> Vec<String> {
        list_mods(staging)
            .unwrap()
            .into_iter()
            .map(|m| m.name)
            .collect()
    }

    fn repo_fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/library")
    }

    // --- ids ---

    #[test]
    fn ids_are_a_slug_of_the_name_plus_a_suffix() {
        let library = Library::default();
        let id = new_id(&library, "Widescreen Fix");
        let (slug_part, suffix) = id.rsplit_once('-').unwrap();
        assert_eq!(slug_part, "widescreen_fix");
        assert_eq!(suffix.len(), 4);
        assert!(new_id(&library, "!!!").starts_with("mod_"));
    }

    #[test]
    fn ids_never_collide_with_existing_ones() {
        let mut library = Library::default();
        for _ in 0..200 {
            let id = new_id(&library, "Same Name");
            assert!(!library.mods.contains_key(&id));
            library.mods.insert(
                id,
                ModSettings {
                    name: "x".into(),
                    files: None,
                    unfinished: None,
                },
            );
        }
    }

    // --- reading ---

    #[test]
    fn loads_the_fixture_library() {
        let library = load_library(&repo_fixture()).unwrap();
        assert_eq!(library.mods.len(), 4);
        assert_eq!(
            library.mods["modloader-91c3"].files.as_ref().unwrap().len(),
            2
        );
    }

    #[test]
    fn a_missing_library_file_is_an_empty_library() {
        let dir = TempDir::new().unwrap();
        assert!(load_library(dir.path()).unwrap().mods.is_empty());
        assert!(
            load_library(&dir.path().join("nope"))
                .unwrap()
                .mods
                .is_empty()
        );
    }

    #[test]
    fn a_broken_library_file_is_a_clear_error() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join(LIBRARY_FILE), "{ not json").unwrap();
        let err = load_library(dir.path()).unwrap_err();
        assert!(err.to_string().contains("parsing library file"));
    }

    #[test]
    fn listing_registers_dropped_in_folders_and_keeps_their_ids() {
        let dir = TempDir::new().unwrap();
        for n in ["zebra", "Apple", ".hidden"] {
            fs::create_dir(dir.path().join(n)).unwrap();
        }
        fs::write(dir.path().join("loose_file.txt"), "x").unwrap();

        let first = list_mods(dir.path()).unwrap();
        let second = list_mods(dir.path()).unwrap();

        let listed: Vec<_> = first.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(
            listed,
            ["Apple", "zebra"],
            "sorted, hidden and files skipped"
        );
        assert_eq!(first, second, "ids are stable once assigned");
        assert!(first[0].id.starts_with("apple-"));
    }

    #[test]
    fn listing_a_missing_staging_dir_is_empty_and_creates_nothing() {
        let dir = TempDir::new().unwrap();
        let staging = dir.path().join("nope");
        assert!(list_mods(&staging).unwrap().is_empty());
        assert!(!staging.exists());
    }

    #[test]
    fn listing_joins_entries_with_their_rules() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("Plain")).unwrap();
        add_mod(dir.path(), "Ruled", Some(vec![rule("a", "b")])).unwrap();

        let mods = list_mods(dir.path()).unwrap();

        assert_eq!(mods[0].name, "Plain");
        assert!(mods[0].files.is_none() && mods[0].problem.is_none());
        assert_eq!(mods[1].name, "Ruled");
        assert_eq!(mods[1].files.as_ref().unwrap()[0].target, "b");
    }

    #[test]
    fn folders_with_unusable_names_are_listed_with_the_reason() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("trailing ")).unwrap();

        let mods = list_mods(dir.path()).unwrap();

        let problem = mods[0].problem.as_ref().unwrap();
        assert!(problem.contains("start or end with a space"), "{problem}");
    }

    #[test]
    fn entries_whose_folder_is_gone_are_listed_as_problems() {
        let dir = TempDir::new().unwrap();
        let (id, path) = add_mod(dir.path(), "Gone", None).unwrap();
        fs::remove_dir(path).unwrap();

        let mods = list_mods(dir.path()).unwrap();

        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].id, id);
        assert!(mods[0].problem.as_ref().unwrap().contains("is gone"));
    }

    #[test]
    fn a_folder_renamed_outside_the_app_becomes_a_new_mod() {
        let dir = TempDir::new().unwrap();
        let (old_id, path) = add_mod(dir.path(), "Old", None).unwrap();
        fs::rename(path, dir.path().join("Renamed By Hand")).unwrap();

        let mods = list_mods(dir.path()).unwrap();

        let by_name = |n: &str| mods.iter().find(|m| m.name == n).unwrap();
        assert_eq!(by_name("Old").id, old_id);
        assert!(by_name("Old").problem.is_some(), "old entry is orphaned");
        assert!(by_name("Renamed By Hand").problem.is_none());
        assert_ne!(by_name("Renamed By Hand").id, old_id);
    }

    // --- relink ---

    /// A mod with rules whose folder was renamed by hand to "Renamed", and
    /// the library listed since, so the folder has an entry of its own.
    fn renamed_by_hand(staging: &Path) -> (String, String) {
        let (old, path) = add_finished_mod(staging, "Old", Some(vec![rule("a", "b")])).unwrap();
        fs::rename(path, staging.join("Renamed")).unwrap();
        let mods = list_mods(staging).unwrap();
        let new = mods
            .iter()
            .find(|m| m.name == "Renamed")
            .unwrap()
            .id
            .clone();
        assert!(mods.iter().find(|m| m.id == old).unwrap().folder_missing);
        (old, new)
    }

    #[test]
    fn relinking_gives_the_old_entry_the_folder_and_drops_the_new_one() {
        let dir = TempDir::new().unwrap();
        let (old, new) = renamed_by_hand(dir.path());

        relink_mod(dir.path(), &old, &new).unwrap();

        let mods = list_mods(dir.path()).unwrap();
        assert_eq!(mods.len(), 1);
        let relinked = &mods[0];
        assert_eq!(
            (relinked.id.as_str(), relinked.name.as_str()),
            (old.as_str(), "Renamed")
        );
        assert_eq!(
            relinked.files,
            Some(vec![rule("a", "b")]),
            "the old rules stay"
        );
        assert_eq!(relinked.problem, None);
        assert!(!relinked.folder_missing);
        assert!(dir.path().join("Renamed").is_dir(), "no folder is touched");
    }

    #[test]
    fn relinking_keeps_the_mark_of_a_copy_that_didnt_finish() {
        let dir = TempDir::new().unwrap();
        let (old, new) = renamed_by_hand(dir.path());
        mark_adding_files(dir.path(), &old).unwrap();

        relink_mod(dir.path(), &old, &new).unwrap();

        assert_eq!(
            unfinished(dir.path(), &old),
            Some(UnfinishedCopy::AddedFiles)
        );
    }

    #[test]
    fn relinking_is_refused_unless_the_folder_is_missing_and_the_other_is_there() {
        let dir = TempDir::new().unwrap();
        let (old, new) = renamed_by_hand(dir.path());
        let (fine, _) = add_finished_mod(dir.path(), "Fine", None).unwrap();
        let (gone, path) = add_finished_mod(dir.path(), "Gone", None).unwrap();
        fs::remove_dir(path).unwrap();
        let (copying, _) = add_mod(dir.path(), "Copying", None).unwrap();
        let before = fs::read_to_string(dir.path().join(LIBRARY_FILE)).unwrap();

        let cases = [
            (&old, &old, "its own folder"),
            (&fine, &new, "isn't missing"),
            (&old, &gone, "“Gone” is missing"),
            (&old, &copying, "didn't finish"),
            (&old, &"ghost-0000".to_string(), "no mod with id"),
            (&"ghost-0000".to_string(), &new, "no mod with id"),
        ];
        for (id, folder_id, reason) in cases {
            let err = relink_mod(dir.path(), id, folder_id).unwrap_err();
            assert!(
                err.to_string().contains(reason),
                "{id} -> {folder_id}: {err}"
            );
        }
        let after = fs::read_to_string(dir.path().join(LIBRARY_FILE)).unwrap();
        assert_eq!(before, after, "nothing changed");
    }

    // --- add ---

    #[test]
    fn add_mod_creates_the_folder_and_records_rules() {
        let dir = TempDir::new().unwrap();
        let staging = dir.path().join("staging");

        let (id, path) = add_mod(&staging, "Cool Cars", Some(vec![rule("x/", "y/")])).unwrap();

        assert_eq!(path, staging.join("Cool Cars"));
        assert!(path.is_dir());
        let library = load_library(&staging).unwrap();
        assert_eq!(library.mods[&id].name, "Cool Cars");
        assert_eq!(library.mods[&id].files.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn add_mod_treats_empty_rules_as_the_default() {
        let dir = TempDir::new().unwrap();
        let (id, _) = add_mod(dir.path(), "Plain", Some(vec![])).unwrap();
        assert!(load_library(dir.path()).unwrap().mods[&id].files.is_none());
    }

    #[test]
    fn add_mod_rejects_invalid_names_with_the_reason() {
        let dir = TempDir::new().unwrap();
        let cases = [
            ("", "can't be empty"),
            (" Mod", "start or end with a space"),
            ("a/b", "can't contain “/”"),
            ("a\\b", "can't contain “\\”"),
            (".hidden", "start with a “.”"),
            ("bad\tname", "control characters"),
        ];
        for (name, reason) in cases {
            let msg = add_mod(dir.path(), name, None).unwrap_err().to_string();
            assert!(msg.contains("isn't a valid mod name"), "{name:?}: {msg}");
            assert!(msg.contains(reason), "{name:?}: {msg}");
        }
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn add_mod_rejects_existing_names_ignoring_case() {
        let dir = TempDir::new().unwrap();
        add_mod(dir.path(), "Mod", None).unwrap();
        fs::create_dir(dir.path().join("Unregistered")).unwrap();

        for name in ["MOD", "unregistered"] {
            let err = add_mod(dir.path(), name, None).unwrap_err();
            assert!(err.to_string().contains("already a mod called"), "{name}");
        }
        assert_eq!(names(dir.path()), ["Mod", "Unregistered"]);
    }

    #[test]
    fn add_mod_rejects_bad_rules_without_creating_anything() {
        let dir = TempDir::new().unwrap();
        assert!(add_mod(dir.path(), "Bad", Some(vec![rule("../x", "y")])).is_err());
        assert!(names(dir.path()).is_empty());
    }

    // --- rename ---

    #[test]
    fn rename_moves_the_folder_but_keeps_the_id_and_rules() {
        let dir = TempDir::new().unwrap();
        let (id, path) = add_mod(dir.path(), "Old", Some(vec![rule("a", "b")])).unwrap();
        fs::write(path.join("file.txt"), "keep").unwrap();

        rename_mod(dir.path(), &id, "New Name").unwrap();

        let mods = list_mods(dir.path()).unwrap();
        assert_eq!(mods.len(), 1);
        assert_eq!(
            (mods[0].id.as_str(), mods[0].name.as_str()),
            (id.as_str(), "New Name")
        );
        assert!(mods[0].files.is_some());
        assert_eq!(
            fs::read_to_string(dir.path().join("New Name/file.txt")).unwrap(),
            "keep"
        );
        assert!(!dir.path().join("Old").exists());
    }

    #[test]
    fn names_for_new_mods_are_checked_together_before_anything_is_added() {
        let dir = TempDir::new().unwrap();
        add_mod(dir.path(), "Ragdoll", None).unwrap();
        let new = ["SilentPatch", "ragdoll", "a/b", "Fix", "FIX"].map(String::from);
        let problems = check_new_names(dir.path(), &new).unwrap();
        assert_eq!(problems[0], None);
        assert!(
            problems[1]
                .as_deref()
                .unwrap()
                .contains("already a mod called")
        );
        assert!(
            problems[2]
                .as_deref()
                .unwrap()
                .contains("can't contain “/”")
        );
        for repeated in &problems[3..] {
            assert!(repeated.as_deref().unwrap().contains("more than one"));
        }
        assert_eq!(names(dir.path()), ["Ragdoll"], "nothing was added");
    }

    #[test]
    fn rename_validates_the_new_name_and_changes_nothing_on_error() {
        let dir = TempDir::new().unwrap();
        let (id, _) = add_mod(dir.path(), "Old", None).unwrap();
        add_mod(dir.path(), "Other", None).unwrap();

        let err = rename_mod(dir.path(), &id, "a/b").unwrap_err();
        assert!(err.to_string().contains("can't contain “/”"));
        assert!(rename_mod(dir.path(), &id, "other").is_err(), "name taken");
        assert!(
            rename_mod(dir.path(), "ghost-0000", "Fine").is_err(),
            "unknown id"
        );
        assert_eq!(names(dir.path()), ["Old", "Other"]);
    }

    #[test]
    fn rename_may_change_only_the_case() {
        let dir = TempDir::new().unwrap();
        let (id, _) = add_mod(dir.path(), "old", None).unwrap();
        rename_mod(dir.path(), &id, "OLD").unwrap();
        assert_eq!(names(dir.path()), ["OLD"]);
    }

    #[test]
    fn rename_needs_the_folder_to_exist() {
        let dir = TempDir::new().unwrap();
        let (id, path) = add_mod(dir.path(), "Gone", None).unwrap();
        fs::remove_dir(path).unwrap();
        assert!(rename_mod(dir.path(), &id, "New").is_err());
    }

    // --- rules / delete ---

    #[test]
    fn set_mod_files_replaces_and_clears_rules() {
        let dir = TempDir::new().unwrap();
        let (id, _) = add_mod(dir.path(), "M", None).unwrap();
        let files = |dir: &Path| list_mods(dir).unwrap()[0].files.clone();

        set_mod_files(dir.path(), &id, Some(vec![rule("a.txt", "b/")])).unwrap();
        assert_eq!(files(dir.path()).unwrap().len(), 1);

        assert!(set_mod_files(dir.path(), &id, Some(vec![rule("..", "x")])).is_err());
        assert!(files(dir.path()).is_some(), "unchanged");

        set_mod_files(dir.path(), &id, None).unwrap();
        assert!(files(dir.path()).is_none());
        assert!(set_mod_files(dir.path(), "ghost-0000", None).is_err());
    }

    #[test]
    fn delete_removes_the_folder_and_entry_only() {
        let dir = TempDir::new().unwrap();
        let (gone, path) = add_mod(dir.path(), "Gone", Some(vec![rule("a", "b")])).unwrap();
        fs::write(path.join("file.txt"), "x").unwrap();
        add_mod(dir.path(), "Stays", None).unwrap();

        delete_mod(dir.path(), &gone).unwrap();

        assert_eq!(names(dir.path()), ["Stays"]);
        assert!(!dir.path().join("Gone").exists());
        assert!(delete_mod(dir.path(), &gone).is_err());
    }

    #[test]
    fn delete_can_forget_an_entry_whose_folder_is_already_gone() {
        let dir = TempDir::new().unwrap();
        let (id, path) = add_mod(dir.path(), "Gone", None).unwrap();
        fs::remove_dir(path).unwrap();

        delete_mod(dir.path(), &id).unwrap();

        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn a_folder_whose_name_breaks_the_rules_can_be_renamed_or_deleted() {
        let dir = TempDir::new().unwrap();
        for name in ["Trailing ", ".hidden"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        fs::write(
            dir.path().join(LIBRARY_FILE),
            r#"{ "mods": {
                "trailing-0000": { "name": "Trailing " },
                "hidden-0000": { "name": ".hidden" }
            } }"#,
        )
        .unwrap();

        rename_mod(dir.path(), "trailing-0000", "Trailing").unwrap();
        delete_mod(dir.path(), "hidden-0000").unwrap();

        assert!(dir.path().join("Trailing").is_dir());
        assert!(!dir.path().join("Trailing ").exists());
        assert!(!dir.path().join(".hidden").exists());
        let library = load_library(dir.path()).unwrap();
        assert_eq!(library.mods["trailing-0000"].name, "Trailing");
        assert!(!library.mods.contains_key("hidden-0000"));
    }

    #[test]
    fn hand_edited_names_that_could_escape_staging_are_refused() {
        let dir = TempDir::new().unwrap();
        let staging = dir.path().join("staging");
        fs::create_dir_all(&staging).unwrap();
        fs::create_dir(dir.path().join("victim")).unwrap();
        fs::write(
            staging.join(LIBRARY_FILE),
            r#"{ "mods": { "evil-0000": { "name": "../victim" } } }"#,
        )
        .unwrap();

        assert!(delete_mod(&staging, "evil-0000").is_err());
        assert!(rename_mod(&staging, "evil-0000", "x").is_err());
        for name in ["..", ".", "", "a/b", "victim/"] {
            assert!(existing_mod_dir(&staging, name).is_err(), "{name:?}");
        }
        assert!(mod_dir(&staging, "../victim").is_err());
        assert!(dir.path().join("victim").is_dir());
    }

    // --- copies that didn't finish ---

    fn unfinished(staging: &Path, id: &str) -> Option<UnfinishedCopy> {
        load_library(staging).unwrap().mods[id].unfinished
    }

    #[test]
    fn a_new_mod_is_unfinished_until_its_copy_is_done() {
        let dir = TempDir::new().unwrap();
        let (id, _) = add_mod(dir.path(), "New", None).unwrap();
        assert_eq!(unfinished(dir.path(), &id), Some(UnfinishedCopy::NewMod));
        let listed = &list_mods(dir.path()).unwrap()[0];
        assert_eq!(listed.problem.as_deref(), Some(NOT_FINISHED));
        assert_eq!(listed.warning, None);
        assert_eq!(listed.unfinished, Some(UnfinishedCopy::NewMod));

        // Only the mark it names is cleared, and adding files keeps it.
        clear_unfinished(dir.path(), &id, UnfinishedCopy::AddedFiles).unwrap();
        assert!(!mark_adding_files(dir.path(), &id).unwrap());
        assert_eq!(unfinished(dir.path(), &id), Some(UnfinishedCopy::NewMod));

        clear_unfinished(dir.path(), &id, UnfinishedCopy::NewMod).unwrap();
        assert_eq!(unfinished(dir.path(), &id), None);
        assert_eq!(list_mods(dir.path()).unwrap()[0].problem, None);
        let text = fs::read_to_string(dir.path().join(LIBRARY_FILE)).unwrap();
        assert!(!text.contains("unfinished"), "{text}");
    }

    #[test]
    fn files_being_added_are_a_warning_not_a_problem() {
        let dir = TempDir::new().unwrap();
        let (id, _) = add_finished_mod(dir.path(), "Done", None).unwrap();

        assert!(mark_adding_files(dir.path(), &id).unwrap());
        assert!(
            !mark_adding_files(dir.path(), &id).unwrap(),
            "already marked"
        );

        let text = fs::read_to_string(dir.path().join(LIBRARY_FILE)).unwrap();
        assert!(text.contains(r#""unfinished": "added_files""#), "{text}");
        let listed = &list_mods(dir.path()).unwrap()[0];
        assert_eq!(listed.problem, None);
        assert_eq!(listed.warning.as_deref(), Some(FILES_NOT_FINISHED));
        assert_eq!(listed.unfinished, Some(UnfinishedCopy::AddedFiles));
        clear_unfinished(dir.path(), &id, UnfinishedCopy::AddedFiles).unwrap();
        let listed = &list_mods(dir.path()).unwrap()[0];
        assert_eq!((&listed.warning, listed.unfinished), (&None, None));
    }
}
