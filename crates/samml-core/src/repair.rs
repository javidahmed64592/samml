//! Putting the game folder back when the record of the last deploy cannot
//! be used: the receipt is unreadable, or backed-up game files exist that it
//! does not mention (e.g. the receipt was deleted by hand, or an older
//! version was stopped mid-deploy).
//!
//! `repair` does not trust the receipt. It removes every symlink in GAME_DIR
//! that leads into STAGING_DIR (only SAMML makes those), puts each backup
//! back where nothing now stands, sets aside backups that cannot go back,
//! removes folders the removed links leave empty (or holding nothing but
//! empty folders, which a mod can ship), and deletes the receipt. Nothing
//! else in the game folder is touched: files a profile kept from playing
//! that deploy put back can't be told from the game's own without the
//! receipt, so they stay. The same goes for game saves: those a deploy set
//! aside go back where no save is in their place, and are moved to
//! `.samml_unrestored` in the saves folder where one is, but a profile's
//! saves deploy put in stay. `needs_repair` says whether this is needed.
//! Depends on `backups`, `receipt` and `saves`.

use crate::backups::{self, BACKUP_DIR};
use crate::receipt;
use crate::saves;
use anyhow::{Context, Result, bail};
use samml_manifest::{AppConfig, RepairReport};
use std::cmp::Reverse;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where backups that cannot go back are moved, inside GAME_DIR.
pub const UNRESTORED_DIR: &str = ".samml_unrestored";

/// Why the game folder needs `repair` before it can be deployed to or
/// cleaned, or `None` if the receipt can be trusted.
pub fn needs_repair(app: &AppConfig) -> Option<String> {
    let game_dir = &app.game_dir;
    let receipt = match receipt::read(game_dir) {
        Ok(receipt) => receipt,
        Err(err) => {
            return Some(format!(
                "the record of what was deployed cannot be read: {err:#}"
            ));
        }
    };
    let files = match backups::files(game_dir) {
        Ok(files) => files,
        Err(err) => return Some(format!("{err:#}")),
    };
    let recorded = |file: &String| {
        receipt.as_ref().is_some_and(|r| {
            Path::new(file).ancestors().any(|a| {
                r.links
                    .iter()
                    .chain(&r.placed_files)
                    .any(|l| Path::new(l) == a)
            })
        })
    };
    let unrecorded = files.iter().filter(|f| !recorded(f)).count();
    if unrecorded > 0 {
        return Some(format!(
            "{unrecorded} backed-up game file(s) were found that no record of a deploy mentions"
        ));
    }
    let folder = saves::folder(app).ok()?;
    match saves::unrecorded(&folder, receipt.as_ref()) {
        Ok(saves) if saves.is_empty() => None,
        Ok(saves) => Some(format!(
            "{} game save(s) set aside by a deploy were found that no record of a deploy mentions",
            saves.len()
        )),
        Err(err) => Some(format!("{err:#}")),
    }
}

/// The mod library, as the paths a link into it can start with.
struct Library {
    configured: PathBuf,
    real: Option<PathBuf>,
}

impl Library {
    fn new(staging_dir: &Path) -> Self {
        Library {
            configured: staging_dir.to_path_buf(),
            real: staging_dir.canonicalize().ok(),
        }
    }

    /// True if `target` (a link's target) is in the library, whether or not
    /// it still exists.
    fn contains(&self, target: &Path) -> bool {
        target.starts_with(&self.configured)
            || self.real.as_ref().is_some_and(|real| {
                target.starts_with(real) || target.canonicalize().is_ok_and(|t| t.starts_with(real))
            })
    }
}

fn relative(game_dir: &Path, path: &Path) -> String {
    path.strip_prefix(game_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Removes every symlink under `dir` that leads into the library, without
/// following symlinks. Records each removed link, and the folder it was in.
fn remove_library_links(
    game_dir: &Path,
    dir: &Path,
    library: &Library,
    report: &mut RepairReport,
    emptied: &mut Vec<PathBuf>,
) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let path = entry.path();
        if dir == game_dir
            && [BACKUP_DIR, UNRESTORED_DIR]
                .map(Into::into)
                .contains(&entry.file_name())
        {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let target =
                fs::read_link(&path).with_context(|| format!("reading link {}", path.display()))?;
            if library.contains(&dir.join(target)) {
                fs::remove_file(&path)
                    .with_context(|| format!("removing link {}", path.display()))?;
                report.removed_links.push(relative(game_dir, &path));
                emptied.push(dir.to_path_buf());
            }
        } else if kind.is_dir() {
            remove_library_links(game_dir, &path, library, report, emptied)?;
        }
    }
    Ok(())
}

/// Moves a backup that cannot go back to `UNRESTORED_DIR`, keeping its
/// path.
fn set_aside(game_dir: &Path, backup: &Path, rel: &Path) -> Result<()> {
    let dest = game_dir.join(UNRESTORED_DIR).join(rel);
    if fs::symlink_metadata(&dest).is_ok() {
        bail!(
            "cannot set aside the backup of {}: {} already exists; move it somewhere else and \
             repair again",
            rel.display(),
            dest.display()
        );
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::rename(backup, &dest)
        .with_context(|| format!("moving {} to {}", backup.display(), dest.display()))
}

/// Puts back every item in `backup_dir` (the backup of the game folder at
/// `rel`) wherever nothing stands in its place. A folder that is still in
/// the game gets its backed-up contents put back one by one.
fn restore(
    game_dir: &Path,
    backup_dir: &Path,
    rel: &Path,
    report: &mut RepairReport,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(backup_dir)
        .and_then(|dir| dir.collect::<std::io::Result<Vec<_>>>())
        .with_context(|| format!("reading {}", backup_dir.display()))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let rel = rel.join(entry.file_name());
        let original = game_dir.join(&rel);
        match fs::symlink_metadata(&original) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if let Some(parent) = original.parent() {
                    fs::create_dir_all(parent)
                        .with_context(|| format!("creating {}", parent.display()))?;
                }
                fs::rename(entry.path(), &original).with_context(|| {
                    format!(
                        "restoring {} to {}",
                        entry.path().display(),
                        original.display()
                    )
                })?;
                report.restored.push(rel.to_string_lossy().into_owned());
            }
            Err(e) => {
                return Err(e).with_context(|| format!("reading {}", original.display()));
            }
            Ok(meta) if meta.is_dir() && entry.file_type()?.is_dir() => {
                restore(game_dir, &entry.path(), &rel, report)?;
            }
            Ok(_) => {
                set_aside(game_dir, &entry.path(), &rel)?;
                report.set_aside.push(rel.to_string_lossy().into_owned());
            }
        }
    }
    Ok(())
}

/// True if `dir` holds nothing but folders that are empty or hold nothing
/// but such folders, without following symlinks.
fn holds_only_folders(dir: &Path) -> Result<bool> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        if !entry.file_type()?.is_dir() || !holds_only_folders(&entry.path())? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Removes `dir` if it holds nothing but empty folders (a mod's own empty
/// folders, which deploy made), and says whether it did.
fn remove_if_hollow(dir: &Path) -> Result<bool> {
    match holds_only_folders(dir) {
        Ok(true) => {}
        Ok(false) => return Ok(false),
        Err(_) if fs::symlink_metadata(dir).is_err() => return Ok(false),
        Err(e) => return Err(e),
    }
    fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
    Ok(true)
}

/// Removes the folders that held removed links if they now hold nothing
/// but empty folders, and their parents up to the game folder while those
/// do too.
fn remove_emptied_folders(game_dir: &Path, mut emptied: Vec<PathBuf>) -> Result<()> {
    emptied.sort_by_key(|d| Reverse(d.components().count()));
    emptied.dedup();
    for dir in emptied {
        let mut current = dir.as_path();
        while current != game_dir && current.starts_with(game_dir) {
            if !remove_if_hollow(current)? {
                break;
            }
            let Some(parent) = current.parent() else {
                break;
            };
            current = parent;
        }
    }
    Ok(())
}

/// Puts the game folder back without relying on the receipt (see the
/// module docs), and reports what it did. Safe to run at any time: on a
/// game folder with a good receipt it does what `clean` does.
pub fn repair(app: &AppConfig) -> Result<RepairReport> {
    let game_dir = &app.game_dir;
    let library = Library::new(&app.staging_dir());
    let mut report = RepairReport::default();
    let mut emptied = Vec::new();

    remove_library_links(game_dir, game_dir, &library, &mut report, &mut emptied)?;
    report.removed_links.sort();

    let root = backups::root(game_dir);
    if root.is_dir() && !root.is_symlink() {
        restore(game_dir, &root, Path::new(""), &mut report)?;
        backups::tidy(game_dir)?;
    }
    remove_emptied_folders(game_dir, emptied)?;
    if let Ok(folder) = saves::folder(app) {
        let saves = saves::put_back_all(&folder)?;
        report.saves_restored = saves.restored;
        report.saves_unrestored = saves.unrestored;
    }
    receipt::remove(game_dir)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy;
    use crate::receipt::RECEIPT_FILE;
    use samml_manifest::{DeployMod, FileRule};
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Env {
        _root: TempDir,
        app: AppConfig,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let app = AppConfig {
                game_dir: root.path().join("game"),
                samml_dir: root.path().join("samml"),
                steam_app_id: None,
            };
            fs::create_dir_all(&app.game_dir).unwrap();
            fs::create_dir_all(app.staging_dir()).unwrap();
            Env { _root: root, app }
        }

        fn game(&self, rel: &str) -> PathBuf {
            self.app.game_dir.join(rel)
        }

        fn stage(&self, rel: &str, contents: &str) {
            let path = self.app.staging_dir().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }

        fn write_game(&self, rel: &str, contents: &str) {
            let path = self.game(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }

        /// Every path in the game folder with its contents (`None` for
        /// folders, the target for links), to compare before and after.
        fn snapshot(&self) -> Vec<(String, Option<String>)> {
            fn walk(game: &Path, dir: &Path, out: &mut Vec<(String, Option<String>)>) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    let rel = relative(game, &path);
                    if path.is_symlink() {
                        let target = fs::read_link(&path).unwrap();
                        out.push((rel, Some(format!("-> {}", target.display()))));
                    } else if path.is_dir() {
                        out.push((rel, None));
                        walk(game, &path, out);
                    } else {
                        out.push((rel, Some(fs::read_to_string(&path).unwrap())));
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.app.game_dir, &self.app.game_dir, &mut out);
            out.sort();
            out
        }

        /// A deploy that deploys whole folders (real folders, one with an
        /// empty folder of its own), creates folders and replaces a stock
        /// file.
        fn deploy_a_bit_of_everything(&self) {
            self.stage("Modloader/modloader/modloader.asi", "loader");
            self.stage("Cars/car.dff", "car");
            fs::create_dir_all(self.app.staging_dir().join("Cars/empty")).unwrap();
            self.stage("Tweak/stock.dat", "modded");
            let rules = |rules: &[(&str, &str)]| {
                Some(
                    rules
                        .iter()
                        .map(|(s, t)| FileRule {
                            source: s.to_string(),
                            target: t.to_string(),
                        })
                        .collect(),
                )
            };
            let mods = [
                DeployMod {
                    name: "Modloader".into(),
                    files: rules(&[("modloader", "modloader")]),
                },
                DeployMod {
                    name: "Cars".into(),
                    files: None,
                },
                DeployMod {
                    name: "Tweak".into(),
                    files: rules(&[("stock.dat", "data/stock.dat")]),
                },
            ];
            deploy::deploy(&self.app, "p", &mods).unwrap();
        }
    }

    #[test]
    fn a_good_receipt_needs_no_repair() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        assert_eq!(needs_repair(&env.app), None);

        env.deploy_a_bit_of_everything();

        assert_eq!(needs_repair(&env.app), None);
    }

    #[test]
    fn an_unreadable_receipt_is_put_right_without_it() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.write_game("gta-sa.exe", "game");
        let vanilla = env.snapshot();
        env.deploy_a_bit_of_everything();
        fs::write(env.game(RECEIPT_FILE), "{ not json").unwrap();
        let reason = needs_repair(&env.app).unwrap();
        assert!(reason.contains("cannot be read"), "{reason}");

        let report = repair(&env.app).unwrap();

        assert_eq!(env.snapshot(), vanilla);
        assert_eq!(
            report.removed_links,
            [
                "data/stock.dat",
                "modloader/Cars/car.dff",
                "modloader/modloader.asi"
            ]
        );
        assert_eq!(report.restored, ["data/stock.dat"]);
        assert!(report.set_aside.is_empty());
        assert_eq!(needs_repair(&env.app), None);
        assert!(env.app.staging_dir().join("Cars/car.dff").is_file());
    }

    #[test]
    fn backups_without_a_receipt_are_put_back() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.deploy_a_bit_of_everything();
        fs::remove_file(env.game(RECEIPT_FILE)).unwrap();
        assert!(needs_repair(&env.app).is_some());

        repair(&env.app).unwrap();

        assert_eq!(
            fs::read_to_string(env.game("data/stock.dat")).unwrap(),
            "original"
        );
        assert!(!env.game(".samml_backups").exists());
        assert!(!env.game("modloader").exists());
    }

    #[test]
    fn backups_the_receipt_does_not_mention_need_repair() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.deploy_a_bit_of_everything();
        env.write_game(".samml_backups/data/other.dat", "stray");

        let reason = needs_repair(&env.app).unwrap();

        assert!(reason.starts_with("1 backed-up"), "{reason}");
    }

    #[test]
    fn a_backup_whose_place_is_taken_is_set_aside_not_lost() {
        let env = Env::new();
        env.write_game(".samml_backups/data/stock.dat", "original");
        // e.g. Steam put a fresh copy back
        env.write_game("data/stock.dat", "from steam");

        let report = repair(&env.app).unwrap();

        assert_eq!(report.set_aside, ["data/stock.dat"]);
        assert_eq!(
            fs::read_to_string(env.game("data/stock.dat")).unwrap(),
            "from steam"
        );
        assert_eq!(
            fs::read_to_string(env.game(".samml_unrestored/data/stock.dat")).unwrap(),
            "original"
        );
        assert_eq!(needs_repair(&env.app), None);
    }

    #[test]
    fn a_backed_up_folder_goes_back_whole() {
        let env = Env::new();
        env.write_game(".samml_backups/cleo/stock.cs", "stock");
        env.stage("Cleo/cleo/new.cs", "new");
        symlink(env.app.staging_dir().join("Cleo/cleo"), env.game("cleo")).unwrap();

        let report = repair(&env.app).unwrap();

        assert_eq!(report.removed_links, ["cleo"]);
        assert_eq!(report.restored, ["cleo"]);
        assert!(env.game("cleo/stock.cs").is_file() && !env.game("cleo").is_symlink());
    }

    #[test]
    fn links_to_deleted_mods_are_removed_too() {
        let env = Env::new();
        fs::create_dir(env.game("modloader")).unwrap();
        env.write_game("modloader/keep.txt", "player's");
        symlink(
            env.app.staging_dir().join("Gone"),
            env.game("modloader/Gone"),
        )
        .unwrap();

        let report = repair(&env.app).unwrap();

        assert_eq!(report.removed_links, ["modloader/Gone"]);
        assert!(
            env.game("modloader/keep.txt").is_file(),
            "folder still in use"
        );
    }

    #[test]
    fn everything_that_is_not_ours_is_left_alone() {
        let env = Env::new();
        let elsewhere = env.app.samml_dir.join("not-staging");
        fs::create_dir_all(&elsewhere).unwrap();
        env.write_game("data/stock.dat", "original");
        symlink(&elsewhere, env.game("players_link")).unwrap();
        symlink("data/stock.dat", env.game("relative_link")).unwrap();
        let before = env.snapshot();

        let report = repair(&env.app).unwrap();

        assert_eq!(report, RepairReport::default());
        assert_eq!(env.snapshot(), before);
    }

    #[test]
    fn a_relative_link_into_the_library_is_found() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let target = Path::new("../samml/staging/M/a.txt");
        symlink(target, env.game("a.txt")).unwrap();

        assert_eq!(repair(&env.app).unwrap().removed_links, ["a.txt"]);
    }

    #[test]
    fn after_repair_the_game_can_be_deployed_again() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.deploy_a_bit_of_everything();
        fs::write(env.game(RECEIPT_FILE), "").unwrap();

        repair(&env.app).unwrap();
        env.deploy_a_bit_of_everything();
        deploy::clean(&env.app).unwrap();

        assert_eq!(
            fs::read_to_string(env.game("data/stock.dat")).unwrap(),
            "original"
        );
    }

    #[test]
    fn saves_a_deploy_set_aside_go_back_without_its_receipt() {
        let root = TempDir::new().unwrap();
        let steamapps = root.path().join("steamapps");
        let app = AppConfig {
            game_dir: steamapps.join("common/GTA"),
            samml_dir: root.path().join("samml"),
            steam_app_id: None,
        };
        fs::create_dir_all(&app.game_dir).unwrap();
        fs::create_dir_all(app.staging_dir()).unwrap();
        fs::create_dir_all(steamapps.join("compatdata/12120/pfx/drive_c/users/steamuser")).unwrap();
        let folder = saves::folder(&app).unwrap();
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("GTASAsf1.b"), "before").unwrap();
        deploy::deploy(&app, "p", &[]).unwrap();
        assert_eq!(needs_repair(&app), None);
        fs::remove_file(app.game_dir.join(RECEIPT_FILE)).unwrap();

        let reason = needs_repair(&app).unwrap();
        assert!(reason.contains("1 game save(s)"), "{reason}");
        let report = repair(&app).unwrap();

        assert_eq!(report.saves_restored, ["GTASAsf1.b"]);
        assert_eq!(
            fs::read_to_string(folder.join("GTASAsf1.b")).unwrap(),
            "before"
        );
        assert_eq!(needs_repair(&app), None);
    }
}
