//! The game's saves, one set per profile. The game keeps them in its
//! Proton prefix, in `Documents/GTA San Andreas User Files` (the saves
//! folder), as `GTASAsf1.b` to `GTASAsf8.b`. A profile's own are in its
//! folder, `PROFILES_DIR/<slug>/saves/`, and are copied in at deploy and
//! back at teardown, so each profile has its own, like the CLEO saves its
//! kept files hold (see `kept`). Everything else in the saves folder (the
//! settings in `gta_sa.set`, the gallery, user tracks) is shared.
//!
//! - `folder`: where the saves folder is, worked out from GAME_DIR
//!   (`<library>/steamapps/common/<game>`) and the Steam app id, or why it
//!   can't be found. Then saves are not swapped, and nothing else changes.
//! - `prepare` and `swap_in`, at deploy: saves already in the folder (from
//!   playing without a profile, or before SAMML) are moved aside into
//!   `.samml_saves_aside` inside it, so they are never mixed with a
//!   profile's, then the profile's saves are copied in.
//! - `save`, `remove` and `restore`, at teardown: the saves in the folder
//!   are copied into the profile's folder, replacing its copies, then
//!   taken out, and the saves set aside go back.
//!
//! A save is never deleted until it is copied, and a profile never loses a
//! save: one the game no longer has stays kept. Which saves in the folder
//! are the profile's is worked out from the receipt and the aside folder,
//! not from flags, so a deploy or teardown stopped at any point is put
//! right by running teardown again: a save the receipt lists to set aside
//! is still the one from before until it is in the aside folder. Files
//! are copied through a temporary file, never moved, because the profiles
//! folder and the game can be on different filesystems; setting aside
//! stays inside the saves folder, so it is a rename.
//!
//! `of_profile` lists a profile's saves by slot for the UI: while it is
//! deployed, the ones in the game count, as teardown will keep them.
//!
//! Without a receipt that lists them, saves in the aside folder need
//! `repair` (`unrecorded`, `put_back_all`). Depends on `receipt`,
//! `platform` and `profiles` (where a profile's folder is).

use crate::platform::GTA_SA_STEAM_APP_ID;
use crate::profiles;
use crate::receipt::{Receipt, SavesRecord};
use anyhow::{Context, Result, bail};
use samml_manifest::{AppConfig, ProfileSaves, SaveSlot};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The saves folder's name, in the prefix's `Documents`.
pub const USER_FILES: &str = "GTA San Andreas User Files";
/// The folder inside a profile's folder that holds its saves.
const PROFILE_SAVES: &str = "saves";
/// Where saves from before a deploy wait, inside the saves folder.
pub const ASIDE_DIR: &str = ".samml_saves_aside";
/// Where `repair` moves set-aside saves that can't go back, inside the
/// saves folder.
pub const UNRESTORED_DIR: &str = ".samml_unrestored";
/// The end of the name of a save still being copied.
const PART_SUFFIX: &str = ".samml-part";

/// `steamapps` above `game_dir`, if it is `<library>/steamapps/common/<game>`.
fn steamapps_of(game_dir: &Path) -> Option<PathBuf> {
    let check = |dir: &Path| {
        let common = dir.parent()?;
        let steamapps = common.parent()?;
        (common.file_name()? == "common" && steamapps.file_name()? == "steamapps")
            .then(|| steamapps.to_path_buf())
    };
    check(game_dir).or_else(|| check(&game_dir.canonicalize().ok()?))
}

/// The game's saves folder, which may not exist yet, or why it can't be
/// found, in words for the player.
pub fn folder(app: &AppConfig) -> std::result::Result<PathBuf, String> {
    let steamapps = steamapps_of(&app.game_dir).ok_or_else(|| {
        "the game folder isn't in a Steam library (steamapps/common), so the game's saves \
         folder can't be found"
            .to_string()
    })?;
    let app_id = app.steam_app_id.unwrap_or(GTA_SA_STEAM_APP_ID);
    let user = steamapps
        .join("compatdata")
        .join(app_id.to_string())
        .join("pfx/drive_c/users/steamuser");
    if !user.is_dir() {
        return Err(
            "the game hasn't been started through Steam yet, so it has no saves folder".into(),
        );
    }
    Ok(user.join("Documents").join(USER_FILES))
}

/// True if `name` is one of the game's save files (`GTASAsf<n>.b`, any
/// case).
pub fn is_save(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .strip_prefix("gtasasf")
        .and_then(|rest| rest.strip_suffix(".b"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The save files directly in `dir`, sorted. None if it doesn't exist.
fn list(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_save(&name) && entry.file_type()?.is_file() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// The folder of a profile's saves, inside its folder `profile_dir` (see
/// `profiles::kept_dir`).
fn store_of(profile_dir: &Path) -> PathBuf {
    profile_dir.join(PROFILE_SAVES)
}

/// The saves the profile whose folder is `profile_dir` has.
pub fn stored(profile_dir: &Path) -> Result<Vec<String>> {
    list(&store_of(profile_dir))
}

/// The slot of the save file `name` (`GTASAsf3.b` is slot 3), if it is
/// one.
fn slot_of(name: &str) -> Option<u32> {
    if !is_save(name) {
        return None;
    }
    name.get(7..name.len() - 2)?.parse().ok()
}

/// The saves of the profile whose folder is `profile_dir` by slot, with
/// when each was last saved. `deployed` is the saves folder and the receipt's record while
/// the profile is deployed: then its saves in the folder replace its
/// stored copies, as teardown will, and its stored ones the game no longer
/// has stay. Changes nothing.
fn slots(profile_dir: &Path, deployed: Option<(&Path, &SavesRecord)>) -> Result<Vec<SaveSlot>> {
    let mut slots = BTreeMap::new();
    let mut add = |dir: &Path, names: Vec<String>| -> Result<()> {
        for name in names {
            let Some(slot) = slot_of(&name) else {
                continue;
            };
            let path = dir.join(&name);
            let meta = match fs::metadata(&path) {
                Ok(meta) => meta,
                // Taken out since it was listed.
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
            };
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .and_then(|since| u64::try_from(since.as_millis()).ok());
            slots.insert(slot, SaveSlot { slot, modified_ms });
        }
        Ok(())
    };
    let store = store_of(profile_dir);
    add(&store, list(&store)?)?;
    if let Some((folder, record)) = deployed {
        add(folder, profiles_saves(folder, record)?)?;
    }
    Ok(slots.into_values().collect())
}

/// The saves of the profile `slug`, for showing: while `receipt` says it
/// is deployed with its saves swapped in, with those in the game. A
/// receipt `repair` doesn't trust should not be passed.
pub fn of_profile(app: &AppConfig, slug: &str, receipt: Option<&Receipt>) -> Result<ProfileSaves> {
    let profile_dir = profiles::kept_dir(&app.profiles_dir(), slug)?;
    let folder = folder(app).ok();
    let deployed = receipt
        .filter(|r| r.profile.as_deref() == Some(slug))
        .and_then(|r| r.saves.as_ref())
        .zip(folder.as_deref())
        .map(|(record, folder)| (folder, record));
    Ok(ProfileSaves {
        slots: slots(&profile_dir, deployed)?,
        in_game: deployed.is_some(),
    })
}

/// Copies `from` to `to` through a temporary file next to `to`, so `to` is
/// either whole or as it was. The copy keeps the time `from` was last
/// changed, which is when the game saved it.
fn copy_whole(from: &Path, to: &Path) -> Result<()> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let part = to.with_file_name(format!(".{name}{PART_SUFFIX}"));
    let copying = || format!("copying {} to {}", from.display(), to.display());
    fs::copy(from, &part).with_context(copying)?;
    let saved = fs::metadata(from).and_then(|meta| meta.modified());
    if let Ok(saved) = saved {
        fs::File::options()
            .write(true)
            .open(&part)
            .and_then(|file| file.set_modified(saved))
            .with_context(copying)?;
    }
    fs::rename(&part, to).with_context(|| format!("putting {} in place", to.display()))
}

/// True if something, even a broken link, is at `path`.
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// What deploying the profile whose folder is `profile_dir` does with the
/// saves in `folder`: set aside those there now, and put the profile's in.
/// Changes nothing. Refuses if a save to set aside already has one waiting
/// in the aside folder, which only `repair` can sort out.
pub fn prepare(folder: &Path, profile_dir: &Path) -> Result<SavesRecord> {
    let set_aside = list(folder)?;
    for name in &set_aside {
        if exists(&folder.join(ASIDE_DIR).join(name)) {
            bail!(
                "a save set aside by an earlier game ({name}) is still waiting to go back; \
                 repair the game folder to put it back"
            );
        }
    }
    Ok(SavesRecord {
        set_aside,
        placed: stored(profile_dir)?,
    })
}

/// Sets aside the saves in `folder` and copies the profile's in, as
/// `record` (from `prepare`, already in the receipt) says.
pub fn swap_in(folder: &Path, profile_dir: &Path, record: &SavesRecord) -> Result<()> {
    if !record.set_aside.is_empty() {
        let aside = folder.join(ASIDE_DIR);
        fs::create_dir_all(&aside).with_context(|| format!("creating {}", aside.display()))?;
        for name in &record.set_aside {
            let path = folder.join(name);
            if exists(&path) {
                fs::rename(&path, aside.join(name))
                    .with_context(|| format!("setting aside the save {}", path.display()))?;
            }
        }
    }
    if !record.placed.is_empty() {
        fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
        let store = store_of(profile_dir);
        for name in &record.placed {
            copy_whole(&store.join(name), &folder.join(name))?;
        }
    }
    Ok(())
}

/// The saves in `folder` that are the deployed profile's: all of them,
/// except those `record` sets aside that are not in the aside folder yet
/// (or are back from it).
fn profiles_saves(folder: &Path, record: &SavesRecord) -> Result<Vec<String>> {
    let aside = folder.join(ASIDE_DIR);
    Ok(list(folder)?
        .into_iter()
        .filter(|name| !record.set_aside.contains(name) || exists(&aside.join(name)))
        .collect())
}

/// Copies the deployed profile's saves from `folder` into its folder
/// `profile_dir`, replacing its copies of them, and says which. Its other
/// saves stay. Changes nothing in `folder`.
pub fn save(folder: &Path, profile_dir: &Path, record: &SavesRecord) -> Result<Vec<String>> {
    let names = profiles_saves(folder, record)?;
    if names.is_empty() {
        return Ok(names);
    }
    let store = store_of(profile_dir);
    fs::create_dir_all(&store).with_context(|| format!("creating {}", store.display()))?;
    for name in &names {
        copy_whole(&folder.join(name), &store.join(name))?;
    }
    Ok(names)
}

/// Takes the deployed profile's saves out of `folder`, once `save` has
/// copied them, and any save half-copied in.
pub fn remove(folder: &Path, record: &SavesRecord) -> Result<()> {
    for name in profiles_saves(folder, record)? {
        let path = folder.join(name);
        fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    }
    for name in &record.placed {
        let part = folder.join(format!(".{name}{PART_SUFFIX}"));
        match fs::remove_file(&part) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("removing {}", part.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Removes the aside folder if nothing is left in it.
fn tidy(folder: &Path) -> Result<()> {
    let aside = folder.join(ASIDE_DIR);
    match fs::remove_dir(&aside) {
        Ok(()) => Ok(()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", aside.display())),
    }
}

/// Puts the saves `record` set aside back into `folder`, once `remove` has
/// taken the profile's out, and says how many went back.
pub fn restore(folder: &Path, record: &SavesRecord) -> Result<usize> {
    let aside = folder.join(ASIDE_DIR);
    let mut count = 0;
    for name in &record.set_aside {
        let from = aside.join(name);
        if !exists(&from) {
            continue;
        }
        let to = folder.join(name);
        if exists(&to) {
            bail!(
                "cannot put back the save {name}: {} is in its place",
                to.display()
            );
        }
        fs::rename(&from, &to).with_context(|| format!("putting back the save {name}"))?;
        count += 1;
    }
    tidy(folder)?;
    Ok(count)
}

/// Saves waiting in the aside folder that `receipt` doesn't list, which
/// only `repair` can put back.
pub fn unrecorded(folder: &Path, receipt: Option<&Receipt>) -> Result<Vec<String>> {
    let listed = receipt.and_then(|r| r.saves.as_ref());
    Ok(list(&folder.join(ASIDE_DIR))?
        .into_iter()
        .filter(|name| !listed.is_some_and(|r| r.set_aside.contains(name)))
        .collect())
}

/// What `put_back_all` did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PutBack {
    /// Saves that went back into the saves folder.
    pub restored: Vec<String>,
    /// Saves whose place was taken, moved to `UNRESTORED_DIR` instead.
    pub unrestored: Vec<String>,
}

/// For `repair`: puts every save in the aside folder back where nothing
/// is in its place, and moves the others to `UNRESTORED_DIR`, never
/// overwriting a save.
pub fn put_back_all(folder: &Path) -> Result<PutBack> {
    let aside = folder.join(ASIDE_DIR);
    let mut out = PutBack::default();
    for name in list(&aside)? {
        let from = aside.join(&name);
        let to = folder.join(&name);
        if !exists(&to) {
            fs::rename(&from, &to).with_context(|| format!("putting back the save {name}"))?;
            out.restored.push(name);
            continue;
        }
        let dest = folder.join(UNRESTORED_DIR).join(&name);
        if exists(&dest) {
            bail!(
                "cannot set aside the save {name}: {} already exists; move it somewhere else \
                 and repair again",
                dest.display()
            );
        }
        fs::create_dir_all(folder.join(UNRESTORED_DIR))
            .with_context(|| format!("creating {}", folder.join(UNRESTORED_DIR).display()))?;
        fs::rename(&from, &dest).with_context(|| format!("setting aside the save {name}"))?;
        out.unrestored.push(name);
    }
    tidy(folder)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A Steam library holding the game, with the game's Proton prefix.
    struct Env {
        _root: TempDir,
        app: AppConfig,
        folder: PathBuf,
        profile: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let steamapps = root.path().join("library/steamapps");
            let game_dir = steamapps.join("common/Grand Theft Auto San Andreas");
            fs::create_dir_all(&game_dir).unwrap();
            let user = steamapps.join("compatdata/12120/pfx/drive_c/users/steamuser");
            fs::create_dir_all(&user).unwrap();
            let app = AppConfig {
                game_dir,
                samml_dir: root.path().join("samml"),
                steam_app_id: None,
            };
            let profile = app.profiles_dir().join("p");
            Env {
                folder: user.join("Documents").join(USER_FILES),
                _root: root,
                app,
                profile,
            }
        }

        fn write(&self, dir: &Path, name: &str, contents: &str) {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), contents).unwrap();
        }

        fn read(&self, dir: &Path, name: &str) -> Option<String> {
            fs::read_to_string(dir.join(name)).ok()
        }
    }

    #[test]
    fn the_saves_folder_is_in_the_games_proton_prefix() {
        let env = Env::new();
        assert_eq!(folder(&env.app), Ok(env.folder.clone()));

        let other_id = AppConfig {
            steam_app_id: Some(1),
            ..env.app.clone()
        };
        assert!(
            folder(&other_id)
                .unwrap_err()
                .contains("hasn't been started")
        );

        let elsewhere = AppConfig {
            game_dir: env.app.samml_dir.join("game"),
            ..env.app.clone()
        };
        assert!(folder(&elsewhere).unwrap_err().contains("Steam library"));
    }

    #[test]
    fn the_game_dir_may_be_reached_through_a_link() {
        let env = Env::new();
        let link = env.app.samml_dir.join("gta");
        fs::create_dir_all(&env.app.samml_dir).unwrap();
        std::os::unix::fs::symlink(&env.app.game_dir, &link).unwrap();
        let through_link = AppConfig {
            game_dir: link,
            ..env.app.clone()
        };
        let found = folder(&through_link).unwrap();
        assert_eq!(found.canonicalize().ok(), env.folder.canonicalize().ok());
    }

    /// Sets the modification time of `dir/name` to `secs` after the epoch.
    fn touch(dir: &Path, name: &str, secs: u64) {
        let time = UNIX_EPOCH + std::time::Duration::from_secs(secs);
        fs::File::options()
            .write(true)
            .open(dir.join(name))
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    fn slot(slot: u32, secs: u64) -> SaveSlot {
        SaveSlot {
            slot,
            modified_ms: Some(secs * 1000),
        }
    }

    #[test]
    fn slots_are_the_stored_saves_by_slot_with_when_each_was_saved() {
        let env = Env::new();
        let store = store_of(&env.profile);
        env.write(&store, "GTASAsf3.b", "3");
        env.write(&store, "gtasasf1.B", "1");
        env.write(&store, "gta_sa.set", "settings");
        touch(&store, "GTASAsf3.b", 300);
        touch(&store, "gtasasf1.B", 100);

        assert_eq!(
            slots(&env.profile, None).unwrap(),
            [slot(1, 100), slot(3, 300)]
        );
        assert!(
            slots(&env.app.samml_dir.join("none"), None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn while_deployed_the_saves_in_the_game_count_and_stored_ones_stay() {
        let env = Env::new();
        let store = store_of(&env.profile);
        env.write(&store, "GTASAsf1.b", "old 1");
        env.write(&store, "GTASAsf2.b", "2, gone from the game");
        touch(&store, "GTASAsf1.b", 100);
        touch(&store, "GTASAsf2.b", 200);
        // Slot 1 saved again in the game, slot 4 new. Slot 5 is from
        // before the deploy and not set aside yet, so not the profile's.
        env.write(&env.folder, "GTASAsf1.b", "new 1");
        env.write(&env.folder, "GTASAsf4.b", "4");
        env.write(&env.folder, "GTASAsf5.b", "before");
        touch(&env.folder, "GTASAsf1.b", 1000);
        touch(&env.folder, "GTASAsf4.b", 400);
        let record = SavesRecord {
            set_aside: vec!["GTASAsf5.b".into()],
            placed: vec!["GTASAsf1.b".into(), "GTASAsf2.b".into()],
        };

        assert_eq!(
            slots(&env.profile, Some((&env.folder, &record))).unwrap(),
            [slot(1, 1000), slot(2, 200), slot(4, 400)]
        );
        assert_eq!(
            env.read(&store, "GTASAsf1.b").unwrap(),
            "old 1",
            "changes nothing"
        );
    }

    #[test]
    fn a_profiles_saves_are_those_in_the_game_only_while_it_is_deployed() {
        let env = Env::new();
        env.write(&store_of(&env.profile), "GTASAsf2.b", "p's 2");
        env.write(&env.folder, "GTASAsf5.b", "saved while playing");
        let receipt = Receipt {
            profile: Some("p".into()),
            saves: Some(SavesRecord::default()),
            ..Receipt::default()
        };
        let shown = |slug: &str, receipt: Option<&Receipt>| {
            let saves = of_profile(&env.app, slug, receipt).unwrap();
            let slots: Vec<u32> = saves.slots.iter().map(|s| s.slot).collect();
            (slots, saves.in_game)
        };

        assert_eq!(shown("p", Some(&receipt)), (vec![2, 5], true));
        assert_eq!(shown("p", None), (vec![2], false));
        assert_eq!(
            shown("q", Some(&receipt)),
            (vec![], false),
            "another profile's"
        );
        let unswapped = Receipt {
            saves: None,
            ..Receipt::default()
        };
        assert_eq!(
            shown(
                "p",
                Some(&Receipt {
                    profile: Some("p".into()),
                    ..unswapped
                })
            ),
            (vec![2], false)
        );
        assert!(of_profile(&env.app, "../p", None).is_err());
    }

    #[test]
    fn saves_keep_when_they_were_saved_going_in_and_out() {
        let env = Env::new();
        let store = store_of(&env.profile);
        env.write(&store, "GTASAsf1.b", "1");
        touch(&store, "GTASAsf1.b", 100);
        let record = prepare(&env.folder, &env.profile).unwrap();
        swap_in(&env.folder, &env.profile, &record).unwrap();
        let in_game = slots(
            &env.app.samml_dir.join("none"),
            Some((&env.folder, &record)),
        );
        assert_eq!(in_game.unwrap(), [slot(1, 100)]);

        env.write(&env.folder, "GTASAsf1.b", "1 again");
        touch(&env.folder, "GTASAsf1.b", 200);
        save(&env.folder, &env.profile, &record).unwrap();
        assert_eq!(slots(&env.profile, None).unwrap(), [slot(1, 200)]);
    }

    #[test]
    fn only_save_files_are_saves() {
        for name in ["GTASAsf1.b", "GTASAsf8.b", "gtasasf3.B"] {
            assert!(is_save(name), "{name}");
        }
        for name in [
            "gta_sa.set",
            "GTASAsf.b",
            "GTASAsf1.b.bak",
            "GTASAsfx.b",
            "Gallery",
        ] {
            assert!(!is_save(name), "{name}");
        }
    }

    #[test]
    fn saves_from_before_are_set_aside_while_the_profile_has_its_own() {
        let env = Env::new();
        env.write(&env.folder, "GTASAsf1.b", "before 1");
        env.write(&env.folder, "GTASAsf2.b", "before 2");
        env.write(&env.folder, "gta_sa.set", "settings");
        env.write(&store_of(&env.profile), "GTASAsf2.b", "profile 2");

        let record = prepare(&env.folder, &env.profile).unwrap();
        assert_eq!(record.set_aside, ["GTASAsf1.b", "GTASAsf2.b"]);
        assert_eq!(record.placed, ["GTASAsf2.b"]);
        swap_in(&env.folder, &env.profile, &record).unwrap();

        assert_eq!(env.read(&env.folder, "GTASAsf1.b"), None);
        assert_eq!(env.read(&env.folder, "GTASAsf2.b").unwrap(), "profile 2");
        // Playing: a new save, and one written over.
        env.write(&env.folder, "GTASAsf2.b", "played 2");
        env.write(&env.folder, "GTASAsf5.b", "played 5");

        let saved = save(&env.folder, &env.profile, &record).unwrap();
        assert_eq!(saved, ["GTASAsf2.b", "GTASAsf5.b"]);
        remove(&env.folder, &record).unwrap();
        assert_eq!(restore(&env.folder, &record).unwrap(), 2);

        assert_eq!(list(&env.folder).unwrap(), ["GTASAsf1.b", "GTASAsf2.b"]);
        assert_eq!(env.read(&env.folder, "GTASAsf1.b").unwrap(), "before 1");
        assert_eq!(env.read(&env.folder, "GTASAsf2.b").unwrap(), "before 2");
        assert_eq!(env.read(&env.folder, "gta_sa.set").unwrap(), "settings");
        assert!(!env.folder.join(ASIDE_DIR).exists());
        let store = store_of(&env.profile);
        assert_eq!(env.read(&store, "GTASAsf2.b").unwrap(), "played 2");
        assert_eq!(env.read(&store, "GTASAsf5.b").unwrap(), "played 5");
    }

    #[test]
    fn a_save_the_game_no_longer_has_stays_kept() {
        let env = Env::new();
        env.write(&store_of(&env.profile), "GTASAsf3.b", "mine");
        let record = prepare(&env.folder, &env.profile).unwrap();
        swap_in(&env.folder, &env.profile, &record).unwrap();
        fs::remove_file(env.folder.join("GTASAsf3.b")).unwrap();

        save(&env.folder, &env.profile, &record).unwrap();
        remove(&env.folder, &record).unwrap();

        assert_eq!(
            env.read(&store_of(&env.profile), "GTASAsf3.b").unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_swap_stopped_before_setting_aside_never_takes_the_old_saves() {
        let env = Env::new();
        env.write(&env.folder, "GTASAsf1.b", "before 1");
        env.write(&env.folder, "GTASAsf2.b", "before 2");
        let record = prepare(&env.folder, &env.profile).unwrap();
        // Stopped after setting aside the first save only.
        fs::create_dir_all(env.folder.join(ASIDE_DIR)).unwrap();
        fs::rename(
            env.folder.join("GTASAsf1.b"),
            env.folder.join(ASIDE_DIR).join("GTASAsf1.b"),
        )
        .unwrap();

        assert!(save(&env.folder, &env.profile, &record).unwrap().is_empty());
        remove(&env.folder, &record).unwrap();
        // Teardown run again, as after a second stop.
        restore(&env.folder, &record).unwrap();
        assert!(save(&env.folder, &env.profile, &record).unwrap().is_empty());
        remove(&env.folder, &record).unwrap();
        restore(&env.folder, &record).unwrap();

        assert_eq!(env.read(&env.folder, "GTASAsf1.b").unwrap(), "before 1");
        assert_eq!(env.read(&env.folder, "GTASAsf2.b").unwrap(), "before 2");
        assert!(stored(&env.profile).unwrap().is_empty());
    }

    #[test]
    fn a_half_copied_save_is_cleared_away() {
        let env = Env::new();
        env.write(&store_of(&env.profile), "GTASAsf1.b", "mine");
        let record = prepare(&env.folder, &env.profile).unwrap();
        env.write(&env.folder, ".GTASAsf1.b.samml-part", "mi");

        save(&env.folder, &env.profile, &record).unwrap();
        remove(&env.folder, &record).unwrap();

        assert!(fs::read_dir(&env.folder).unwrap().next().is_none());
        assert_eq!(
            env.read(&store_of(&env.profile), "GTASAsf1.b").unwrap(),
            "mine"
        );
    }

    #[test]
    fn saves_waiting_aside_without_a_receipt_need_repair_which_never_overwrites() {
        let env = Env::new();
        env.write(&env.folder.join(ASIDE_DIR), "GTASAsf1.b", "old 1");
        env.write(&env.folder.join(ASIDE_DIR), "GTASAsf2.b", "old 2");
        env.write(&env.folder, "GTASAsf2.b", "newer 2");

        assert_eq!(
            unrecorded(&env.folder, None).unwrap(),
            ["GTASAsf1.b", "GTASAsf2.b"]
        );
        assert!(prepare(&env.folder, &env.profile).is_err());

        let done = put_back_all(&env.folder).unwrap();
        assert_eq!(done.restored, ["GTASAsf1.b"]);
        assert_eq!(done.unrestored, ["GTASAsf2.b"]);
        assert_eq!(env.read(&env.folder, "GTASAsf1.b").unwrap(), "old 1");
        assert_eq!(env.read(&env.folder, "GTASAsf2.b").unwrap(), "newer 2");
        assert_eq!(
            env.read(&env.folder.join(UNRESTORED_DIR), "GTASAsf2.b")
                .unwrap(),
            "old 2"
        );
        assert!(unrecorded(&env.folder, None).unwrap().is_empty());
    }
}
