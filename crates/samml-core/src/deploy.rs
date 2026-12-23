//! Turns a list of mods into symlinks in `GAME_DIR`, and undoes them.
//!
//! Owns linking, stock-file backups and teardown. Reads and writes the
//! receipt through `receipt`; where backups live is `backups`. The mods to deploy come from `resolve`, which
//! has already picked the active ones and joined them with their rules, and
//! which links each mod needs comes from `links`.
//!
//! A deploy first works out and checks everything it will do (every link,
//! every folder to create, every stock file to back up) without touching
//! the game directory. It then writes the receipt listing all of it, and
//! only then changes anything. Each step teardown takes is safe whether or
//! not the matching deploy step happened, so if the app is killed part-way,
//! `clean` still undoes exactly what was done.
//!
//! Only files are links: every folder a mod deploys is a real folder in
//! the game directory (see `links::expand`), so neither deploying nor
//! playing writes into the mod library. A deploy that would create anything
//! inside the library (through a link left in the game folder) is refused.
//!
//! The profile's kept files (see `kept`) and game saves (see `saves`) go
//! back in after its mods are linked, and teardown saves what was made
//! while it was in, then takes it out, before undoing the links. The
//! receipt records what both need.
//!
//! When the receipt cannot be used (unreadable, or backups exist that no
//! receipt mentions), deploy and clean refuse and point to `repair`.

use crate::backups;
use crate::kept::{self, Placement};
use crate::links::{self, LinkPair, ModFiles};
use crate::profiles;
use crate::receipt::{self, Receipt, Stamp};
use crate::saves;
use anyhow::{Context, Result, bail};
use samml_manifest::{AppConfig, DeployMod, DeployReport, KeptReport};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// Why the game folder needs `repair`, for errors shown to the player.
const UNREADABLE_RECEIPT: &str = "SAMML's record of what it put in the game folder can't \
     be read; repair the game folder to put it back to how it was";
const UNRECORDED_BACKUPS: &str = "backed-up game files were found that SAMML's record \
     doesn't mention; repair the game folder to put them back";
const UNRECORDED_SAVES: &str = "game saves set aside while playing were found that SAMML's \
     record doesn't mention; repair the game folder to put them back";

/// `path` relative to the game directory, as the receipt stores it.
fn relative(game_dir: &Path, path: &Path) -> String {
    path.strip_prefix(game_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Saves what was made in the game while the receipt's profile was in for
/// that profile, and its game saves, and takes them out of the game (see
/// `kept` and `saves`); the saves set aside go back. Says what was kept,
/// or `None` for a receipt that names no profile.
fn keep_made(app: &AppConfig, receipt: &mut Receipt) -> Result<Option<KeptReport>> {
    let game_dir = &app.game_dir;
    let Some(slug) = receipt.profile.clone() else {
        return Ok(None);
    };
    let profile_dir = profiles::kept_dir(&app.profiles_dir(), &slug)?;
    let swapped = receipt.saves.clone().zip(saves::folder(app).ok());
    let mut saved = kept::Saved::default();
    let mut saved_saves = Vec::new();
    if !receipt.kept_saved && (receipt.game_files.is_some() || swapped.is_some()) {
        if let Some((record, folder)) = &swapped {
            saved_saves = saves::save(folder, &profile_dir, record)
                .context("keeping the game saves made while playing")?;
        }
        if receipt.game_files.is_some() {
            saved = kept::save(game_dir, &profile_dir, receipt)
                .context("keeping the files made while playing")?;
        }
        receipt.kept_saved = true;
        receipt::write(game_dir, receipt)?;
    }
    kept::remove(game_dir, receipt)?;
    let mut saves_restored = 0;
    if let Some((record, folder)) = &swapped {
        saves::remove(folder, record)?;
        saves_restored = saves::restore(folder, record)?;
    }
    let name = profiles::find_profile_by_slug(&app.profiles_dir(), &slug)
        .ok()
        .flatten()
        .map(|p| p.name);
    Ok(Some(KeptReport {
        slug,
        name,
        kept: saved.kept,
        changed_in_library: saved.changed_in_library,
        saves: saved_saves,
        saves_restored,
    }))
}

/// Keep what was made while the deployed profile was in (`keep_made`), then
/// remove every symlink listed in the last receipt, restore any stock
/// file/folder that was backed up to make room for a link or a kept file,
/// and remove any directory we created that's now empty. We never touch
/// anything else: our own symlinks, kept files and backups, and our own
/// (now-empty) directories. Says what was kept, or `None` if nothing was
/// deployed.
///
/// Every step is safe if the deploy never got that far: a link that was
/// not created yet is not a symlink, a stock file that was not moved yet
/// has no backup, and a folder that was not created is not there. So a
/// receipt written before an interrupted deploy is undone correctly.
///
/// Symlinks are processed in reverse of creation order, so that receipts
/// written before links were unfolded (which could hold a link placed
/// inside another link) are still undone child first.
fn teardown(app: &AppConfig) -> Result<Option<KeptReport>> {
    let game_dir = &app.game_dir;
    let Some(mut receipt) = receipt::read(game_dir).context(UNREADABLE_RECEIPT)? else {
        check_nothing_unrecorded(app)?;
        return Ok(None);
    };
    let kept = keep_made(app, &mut receipt)?;

    for rel in receipt.links.iter().chain(&receipt.placed_files).rev() {
        let path = game_dir.join(rel);
        if path.is_symlink() {
            fs::remove_file(&path)
                .with_context(|| format!("removing stale symlink {}", path.display()))?;
        }

        let backup = backups::path_for(game_dir, rel);
        if backup.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&backup, &path).with_context(|| {
                format!(
                    "restoring backup {} -> {}",
                    backup.display(),
                    path.display()
                )
            })?;
        }
    }

    // Deepest first, so a now-empty child directory is gone before we try
    // its now-maybe-empty parent.
    let mut dirs: Vec<&String> = receipt
        .created_dirs
        .iter()
        .chain(&receipt.placed_folders)
        .collect();
    dirs.sort_by_key(|rel| Reverse(Path::new(rel).components().count()));
    for rel in dirs {
        let path = game_dir.join(rel);
        if !path.is_dir() {
            continue;
        }
        match fs::remove_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => {
                // Something else (another mod, the user, the game itself)
                // put real content in here - leave it alone.
            }
            Err(e) => {
                return Err(e).with_context(|| format!("removing directory {}", path.display()));
            }
        }
    }

    backups::tidy(game_dir)?;
    receipt::remove(game_dir)?;
    check_nothing_unrecorded(app)?;
    Ok(kept)
}

/// Fails if backups or set-aside saves are waiting to go back that no
/// receipt covers (e.g. the receipt was deleted by hand), since only
/// `repair` can put them back.
fn check_nothing_unrecorded(app: &AppConfig) -> Result<()> {
    if backups::any(&app.game_dir)? {
        bail!("{UNRECORDED_BACKUPS}");
    }
    if let Ok(folder) = saves::folder(app)
        && !saves::unrecorded(&folder, None)?.is_empty()
    {
        bail!("{UNRECORDED_SAVES}");
    }
    Ok(())
}

/// The folders and file links each mod needs (`result[i]` for `mods[i]`),
/// checked: names, rules and sources, `modloader/` before the mods that go
/// into it, and nothing inside a linked file. Reads only.
fn links_for(app: &AppConfig, mods: &[DeployMod]) -> Result<Vec<ModFiles>> {
    let game_dir = &app.game_dir;
    let staging_dir = app.staging_dir();
    // Torn down already, so whatever is in the game folder is its own.
    let mut modloader_ready = links::modloader_in_game(game_dir, None);
    let mut per_mod = Vec::with_capacity(mods.len());
    for m in mods {
        let pairs = links::mod_links(m, &staging_dir, game_dir)
            .with_context(|| format!("putting \u{201c}{}\u{201d} in the game", m.name))?;
        if m.files.is_none() && !modloader_ready {
            bail!("“{}” {}", m.name, links::MODLOADER_MISSING);
        }
        modloader_ready |= pairs
            .iter()
            .any(|(link, _)| links::touches_modloader(game_dir, link));
        per_mod.push(pairs);
    }
    links::expand(game_dir, None, per_mod).map_err(|(i, err)| {
        err.context(format!(
            "putting \u{201c}{}\u{201d} in the game",
            mods[i].name
        ))
    })
}

/// Refuses, before anything is changed, links or kept files (`paths`)
/// that would end up inside the mod library (through a symlink in the game
/// folder that leads there) or that would need a backup where a leftover
/// one already is.
fn check_paths(app: &AppConfig, paths: &[PathBuf]) -> Result<()> {
    let game_dir = &app.game_dir;
    let library = app
        .staging_dir()
        .canonicalize()
        .with_context(|| format!("reading {}", app.staging_dir().display()))?;
    for link_path in paths {
        let rel = relative(game_dir, link_path);
        if let Some(existing) = link_path.ancestors().skip(1).find(|p| p.exists()) {
            let real = existing
                .canonicalize()
                .with_context(|| format!("reading {}", existing.display()))?;
            if real.starts_with(&library) {
                bail!(
                    "{rel} would be created inside the mod library, because {} in the game \
                     folder leads to {}; remove that link from the game folder and press Play again",
                    relative(game_dir, existing),
                    real.display()
                );
            }
        }
        let backup = backups::path_for(game_dir, &rel);
        if !link_path.is_symlink() && link_path.exists() && backup.exists() {
            bail!(
                "a backup already exists at {} but {} isn't a symlink - \
                 refusing to proceed, this looks like a leftover inconsistent state",
                backup.display(),
                link_path.display()
            );
        }
    }
    Ok(())
}

/// The folders deploy will have to create, shallowest first: the mods'
/// own folders and those their links go in, where they don't exist yet.
fn folders_to_create(per_mod: &[ModFiles]) -> Vec<PathBuf> {
    let wanted = per_mod.iter().flat_map(|m| {
        m.folders.iter().map(PathBuf::as_path).chain(
            m.links
                .iter()
                .filter_map(|(link_path, _)| link_path.parent()),
        )
    });
    let mut seen = HashSet::new();
    let mut folders = Vec::new();
    for folder in wanted {
        let mut missing: Vec<&Path> = folder
            .ancestors()
            .take_while(|p| fs::symlink_metadata(p).is_err())
            .collect();
        missing.reverse();
        for dir in missing {
            if seen.insert(dir) {
                folders.push(dir.to_path_buf());
            }
        }
    }
    folders
}

/// Create `link_path -> target`. Its folder already exists.
///
/// If something real (not a symlink) already sits at `link_path` - e.g. a
/// stock game file a mod wants to override - it gets moved into
/// `${GAME_DIR}/.samml_backups/<rel path>` first, so `teardown` can put it
/// back later.
fn link(target: &Path, link_path: &Path, game_dir: &Path) -> Result<()> {
    if !target.exists() {
        bail!("source doesn't exist: {}", target.display());
    }
    backups::move_aside(game_dir, link_path)?;
    symlink(target, link_path)
        .with_context(|| format!("linking {} -> {}", link_path.display(), target.display()))
}

/// Creates the folders, then every mod's links in order.
fn apply(
    game_dir: &Path,
    mods: &[DeployMod],
    folders: &[PathBuf],
    per_mod: &[ModFiles],
) -> Result<()> {
    for dir in folders {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    for (m, files) in mods.iter().zip(per_mod) {
        for (link_path, target) in &files.links {
            link(target, link_path, game_dir)
                .with_context(|| format!("putting \u{201c}{}\u{201d} in the game", m.name))?;
        }
    }
    Ok(())
}

/// The mods' links without those a kept file goes in place of.
fn without_replaced(
    game_dir: &Path,
    per_mod: Vec<ModFiles>,
    placement: &Placement,
) -> Vec<ModFiles> {
    per_mod
        .into_iter()
        .map(|mut m| {
            m.links.retain(|(link, _)| {
                !placement
                    .replaced_links
                    .contains(link.strip_prefix(game_dir).unwrap_or(link))
            });
            m
        })
        .collect()
}

/// Deploy the given mods (already the active ones, in deploy order), then
/// put back the files the profile `profile_slug` keeps and swap in its
/// game saves, setting aside those there. Each mod file is a
/// symlink straight into STAGING_DIR and each folder a real one in
/// GAME_DIR; only kept files are copied. Any stock file a mod or a kept
/// file overwrites is backed up first and restored on the next teardown.
/// Whatever profile was in before is torn down first, keeping its files.
///
/// All-or-nothing: if any mod fails, everything already done is rolled
/// back and the game directory is left as it was found.
pub fn deploy(app: &AppConfig, profile_slug: &str, mods: &[DeployMod]) -> Result<DeployReport> {
    let game_dir = &app.game_dir;

    let previous = teardown(app)?;

    let profile_dir = profiles::kept_dir(&app.profiles_dir(), profile_slug)?;
    let per_mod = links_for(app, mods)?;
    let placement = kept::placement(game_dir, &kept::read(&profile_dir)?, &per_mod, None);
    let per_mod = without_replaced(game_dir, per_mod, &placement);
    let all: Vec<&LinkPair> = per_mod.iter().flat_map(|m| &m.links).collect();
    let paths: Vec<PathBuf> = all
        .iter()
        .map(|(link, _)| link.clone())
        .chain(placement.files.iter().map(|f| game_dir.join(f)))
        .collect();
    check_paths(app, &paths)?;
    let folders = folders_to_create(&per_mod);
    let (saves_swap, saves_not_swapped) = match saves::folder(app) {
        Ok(folder) => (Some((saves::prepare(&folder, &profile_dir)?, folder)), None),
        Err(why) => (None, Some(why)),
    };

    // Written before anything changes, so even if the app is killed
    // part-way the receipt names everything that may have been done.
    let mut receipt = Receipt {
        profile: Some(profile_slug.to_string()),
        links: all.iter().map(|(l, _)| relative(game_dir, l)).collect(),
        created_dirs: folders.iter().map(|d| relative(game_dir, d)).collect(),
        game_files: Some(kept::snapshot(game_dir)?),
        library_stamps: all
            .iter()
            .filter_map(|(link, target)| Some((relative(game_dir, link), Stamp::of(target)?)))
            .collect(),
        placed_files: placement
            .files
            .iter()
            .map(|f| relative(game_dir, f))
            .collect(),
        placed_folders: placement
            .folders
            .iter()
            .map(|f| relative(game_dir, f))
            .collect(),
        placed_done: false,
        kept_saved: false,
        saves: saves_swap.as_ref().map(|(record, _)| record.clone()),
    };
    receipt::write(game_dir, &receipt)?;

    let applied = apply(game_dir, mods, &folders, &per_mod)
        .and_then(|()| kept::place(game_dir, &profile_dir, &placement))
        .and_then(|()| match &saves_swap {
            Some((record, folder)) => saves::swap_in(folder, &profile_dir, record)
                .context("putting in the profile's game saves"),
            None => Ok(()),
        })
        .and_then(|()| {
            receipt.placed_done = true;
            receipt::write(game_dir, &receipt)
        });
    match applied {
        Ok(()) => Ok(DeployReport {
            previous,
            put_back: placement.files.len(),
            not_put_back: placement.cannot,
            saves_put_in: saves_swap.as_ref().map_or(0, |(r, _)| r.placed.len()),
            saves_set_aside: saves_swap.as_ref().map_or(0, |(r, _)| r.set_aside.len()),
            saves_not_swapped,
        }),
        Err(err) => Err(match teardown(app) {
            Ok(_) => err.context("putting the mods in failed, so the game folder was put back"),
            Err(rollback_err) => err.context(format!(
                "putting the mods in failed, and taking them out again also failed (take the \
                 mods out on the profile's page to try again): {rollback_err:#}"
            )),
        }),
    }
}

/// Slug of the profile currently deployed to the game directory, or `None`
/// if nothing is deployed.
pub fn deployed_profile(app: &AppConfig) -> Result<Option<String>> {
    Ok(receipt::read(&app.game_dir)
        .context(UNREADABLE_RECEIPT)?
        .and_then(|r| r.profile))
}

/// Tear down to a clean vanilla state without deploying anything, keeping
/// what was made while the profile was in. Says what was kept, or `None`
/// if nothing was deployed.
pub fn clean(app: &AppConfig) -> Result<Option<KeptReport>> {
    teardown(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipt::RECEIPT_FILE;
    use samml_manifest::FileRule;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Env {
        _root: TempDir,
        app: AppConfig,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let game_dir = root.path().join("game");
            let app = AppConfig {
                game_dir,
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

        /// Creates a file in staging, e.g. `stage("Mod/a.txt", ..)` is the
        /// file `a.txt` in the mod called `Mod`.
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
    }

    /// Every path in staging, with what it is, to check deploy changed none.
    fn staging_tree(env: &Env) -> Vec<(PathBuf, bool, bool)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, bool, bool)>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let (link, is_dir) = (path.is_symlink(), path.is_dir());
                out.push((path.clone(), link, is_dir));
                if is_dir && !link {
                    walk(&path, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&env.app.staging_dir(), &mut out);
        out.sort();
        out
    }

    fn rule(source: &str, target: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: target.into(),
        }
    }

    fn mod_with_rules(name: &str, files: Vec<FileRule>) -> DeployMod {
        DeployMod {
            name: name.into(),
            files: Some(files),
        }
    }

    fn plain_mod(name: &str) -> DeployMod {
        DeployMod {
            name: name.into(),
            files: None,
        }
    }

    fn modloader() -> DeployMod {
        mod_with_rules("Modloader", vec![rule("modloader", "modloader")])
    }

    #[test]
    fn deploys_default_mod_into_modloader() {
        let env = Env::new();
        env.stage("Modloader/modloader/modloader.asi", "loader");
        env.stage("Cool/file.txt", "hi");
        let mods = [modloader(), plain_mod("Cool")];

        deploy(&env.app, "p", &mods).unwrap();

        // `modloader` is a real folder holding Modloader's items, so Cool's
        // link is not created inside Modloader's folder in staging
        assert!(env.game("modloader").is_dir() && !env.game("modloader").is_symlink());
        assert!(env.game("modloader/modloader.asi").is_symlink());
        assert_eq!(
            fs::read_to_string(env.game("modloader/Cool/file.txt")).unwrap(),
            "hi"
        );
        assert!(env.game(RECEIPT_FILE).is_file());
        assert!(
            !env.app
                .staging_dir()
                .join("Modloader/modloader/Cool")
                .exists()
        );

        clean(&env.app).unwrap();
        assert!(!env.game("modloader").exists());
    }

    #[test]
    fn folders_are_real_so_files_the_game_writes_stay_out_of_the_library() {
        let env = Env::new();
        env.stage("Modloader/modloader/modloader.asi", "loader");
        fs::create_dir_all(env.app.staging_dir().join("Modloader/modloader/.profiles")).unwrap();

        deploy(&env.app, "p", &[modloader()]).unwrap();

        let modloader_dir = env.game("modloader");
        assert!(modloader_dir.is_dir() && !modloader_dir.is_symlink());
        assert!(env.game("modloader/modloader.asi").is_symlink());
        assert!(
            env.game("modloader/.profiles").is_dir(),
            "empty folders too"
        );
        env.write_game("modloader/modloader.log", "written while playing");
        assert!(
            !env.app
                .staging_dir()
                .join("Modloader/modloader/modloader.log")
                .exists()
        );

        fs::remove_file(env.game("modloader/modloader.log")).unwrap();
        clean(&env.app).unwrap();
        assert!(!modloader_dir.exists(), "its folders are removed too");
    }

    #[test]
    fn deploying_never_changes_the_mod_library() {
        let env = Env::new();
        env.stage("Modloader/modloader/modloader.asi", "loader");
        env.stage("Modloader/modloader/x.ini", "modloader's");
        env.stage("Tweak/x.ini", "tweak's");
        env.stage("Cool/file.txt", "hi");
        let mods = [
            modloader(),
            mod_with_rules("Tweak", vec![rule("x.ini", "modloader/x.ini")]),
            plain_mod("Cool"),
        ];
        let before = staging_tree(&env);

        deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(staging_tree(&env), before);
        // last mod wins, and Modloader's own file stays where it is
        assert_eq!(
            fs::read_to_string(env.game("modloader/x.ini")).unwrap(),
            "tweak's"
        );
        assert!(!env.game(".samml_backups/modloader/x.ini").exists());
    }

    #[test]
    fn a_link_inside_a_linked_file_is_refused_before_anything_changes() {
        let env = Env::new();
        env.stage("A/file", "a");
        env.stage("B/inner", "b");
        let mods = [
            mod_with_rules("A", vec![rule("file", "thing")]),
            mod_with_rules("B", vec![rule("inner", "thing/inner")]),
        ];

        let err = deploy(&env.app, "p", &mods).unwrap_err();

        let err = format!("{err:#}");
        assert!(
            err.contains("putting \u{201c}B\u{201d} in the game"),
            "{err}"
        );
        assert!(err.contains("links as a file"), "{err}");
        assert_eq!(fs::read_dir(&env.app.game_dir).unwrap().count(), 0);
    }

    #[test]
    fn refuses_to_create_links_through_a_game_symlink_into_staging() {
        let env = Env::new();
        env.stage("Other/keep.txt", "k");
        env.stage("M/a.txt", "a");
        // e.g. a link left behind by hand, or by an older version
        symlink(env.app.staging_dir().join("Other"), env.game("sneaky")).unwrap();
        let mods = [mod_with_rules("M", vec![rule("a.txt", "sneaky/a.txt")])];

        let err = deploy(&env.app, "p", &mods).unwrap_err();

        assert!(
            format!("{err:#}").contains("inside the mod library"),
            "{err:#}"
        );
        assert!(!env.app.staging_dir().join("Other/a.txt").exists());
        assert!(!env.game(RECEIPT_FILE).exists());
    }

    #[test]
    fn default_deploy_uses_the_mod_name_as_the_folder() {
        let env = Env::new();
        env.stage("Modloader/modloader/modloader.asi", "loader");
        env.stage("Cool Cars!/file.txt", "hi");

        deploy(&env.app, "p", &[modloader(), plain_mod("Cool Cars!")]).unwrap();

        let folder = env.game("modloader/Cool Cars!");
        assert!(folder.is_dir() && !folder.is_symlink());
        assert!(env.game("modloader/Cool Cars!/file.txt").is_symlink());
    }

    #[test]
    fn deploys_explicit_rules() {
        let env = Env::new();
        env.stage("M/contents/a.txt", "a");
        env.stage("M/whole/b.txt", "b");
        env.stage("M/file.txt", "c");
        let mods = [mod_with_rules(
            "M",
            vec![
                rule("contents/", "merged/"),
                rule("whole", "renamed"),
                rule("file.txt", "container/"),
            ],
        )];

        deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(fs::read_to_string(env.game("merged/a.txt")).unwrap(), "a");
        assert_eq!(fs::read_to_string(env.game("renamed/b.txt")).unwrap(), "b");
        assert_eq!(
            fs::read_to_string(env.game("container/file.txt")).unwrap(),
            "c"
        );
        // contents were merged, so `merged` is a real dir, not a symlink
        assert!(env.game("merged").is_dir() && !env.game("merged").is_symlink());
        assert!(env.game("merged/a.txt").is_symlink());
    }

    #[test]
    fn a_folder_deployed_onto_a_game_folder_merges_into_it() {
        let env = Env::new();
        env.write_game("data/replaced.dat", "stock");
        env.write_game("data/kept.dat", "stock");
        env.stage("M/data/replaced.dat", "modded");
        env.stage("M/data/new.dat", "new");
        let mods = [mod_with_rules("M", vec![rule("data", "./")])];

        deploy(&env.app, "p", &mods).unwrap();

        assert!(!env.game("data").is_symlink());
        assert_eq!(
            fs::read_to_string(env.game("data/replaced.dat")).unwrap(),
            "modded"
        );
        assert_eq!(
            fs::read_to_string(env.game("data/kept.dat")).unwrap(),
            "stock"
        );
        assert!(env.game("data/new.dat").is_symlink());

        clean(&env.app).unwrap();
        assert_eq!(
            fs::read_to_string(env.game("data/replaced.dat")).unwrap(),
            "stock"
        );
        assert_eq!(
            fs::read_to_string(env.game("data/kept.dat")).unwrap(),
            "stock"
        );
        assert!(!env.game("data/new.dat").exists());
    }

    /// The names in the game folder `rel`, sorted.
    fn names_in(env: &Env, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(env.game(rel))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_mod_spelled_in_another_case_joins_the_games_folders_and_replaces_its_files() {
        let env = Env::new();
        env.write_game("data/handling.cfg", "stock");
        env.write_game("vorbisFile.dll", "stock dll");
        env.stage("M/Data/handling.cfg", "modded");
        env.stage("M/Data/new.dat", "new");
        env.stage("M/vorbisfile.dll", "loader");
        let mods = [mod_with_rules(
            "M",
            vec![rule("Data", "./"), rule("vorbisfile.dll", "./")],
        )];

        deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(
            names_in(&env, ""),
            [
                ".samml_backups",
                ".samml_receipt.json",
                "data",
                "vorbisFile.dll"
            ]
        );
        assert_eq!(env.read_game("data/handling.cfg"), "modded");
        assert!(env.game("data/new.dat").is_symlink());
        assert_eq!(env.read_game("vorbisFile.dll"), "loader");
        assert_eq!(env.read_game(".samml_backups/data/handling.cfg"), "stock");
        assert_eq!(env.read_game(".samml_backups/vorbisFile.dll"), "stock dll");

        clean(&env.app).unwrap();
        assert_eq!(names_in(&env, ""), ["data", "vorbisFile.dll"]);
        assert_eq!(names_in(&env, "data"), ["handling.cfg"]);
        assert_eq!(env.read_game("data/handling.cfg"), "stock");
        assert_eq!(env.read_game("vorbisFile.dll"), "stock dll");
    }

    #[test]
    fn mods_spelling_a_folder_differently_share_it() {
        let env = Env::new();
        env.stage("Lib/cleo/a.cs", "lib a");
        env.stage("Scripts/CLEO/A.CS", "scripts a");
        env.stage("Scripts/CLEO/b.cs", "scripts b");
        let mods = [
            mod_with_rules("Lib", vec![rule("cleo", "./")]),
            mod_with_rules("Scripts", vec![rule("CLEO", "./")]),
        ];

        deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(names_in(&env, "cleo"), ["a.cs", "b.cs"]);
        assert!(!names_in(&env, "").contains(&"CLEO".to_string()));
        assert_eq!(
            env.read_game("cleo/a.cs"),
            "scripts a",
            "the later mod wins"
        );

        clean(&env.app).unwrap();
        assert_eq!(names_in(&env, ""), Vec::<String>::new());
    }

    #[test]
    fn mods_go_into_a_modloader_folder_spelled_in_another_case() {
        let env = Env::new();
        env.stage("Modloader/ModLoader/modloader.ini", "ini");
        env.stage("Cool/file.txt", "hi");
        let mods = [
            mod_with_rules("Modloader", vec![rule("ModLoader", "ModLoader")]),
            plain_mod("Cool"),
        ];

        deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(env.read_game("ModLoader/Cool/file.txt"), "hi");
        assert!(!names_in(&env, "").contains(&"modloader".to_string()));
    }

    #[test]
    fn kept_files_go_back_into_the_folder_as_it_is_spelled_now() {
        let env = Env::new();
        env.stage("Upper/CLEO/a.cs", "a");
        env.stage("Lower/cleo/b.cs", "b");
        let upper = mod_with_rules("Upper", vec![rule("CLEO", "./")]);
        let lower = mod_with_rules("Lower", vec![rule("cleo", "./")]);
        deploy(&env.app, "p", std::slice::from_ref(&upper)).unwrap();
        env.write_game("CLEO/cleo.log", "log");
        clean(&env.app).unwrap();
        assert!(env.kept("p", "CLEO/cleo.log").is_file());

        let report = deploy(&env.app, "p", &[lower, upper]).unwrap();

        assert_eq!(report.put_back, 1);
        assert_eq!(names_in(&env, "cleo"), ["a.cs", "b.cs", "cleo.log"]);
        assert!(!names_in(&env, "").contains(&"CLEO".to_string()));
        assert_eq!(env.read_game("cleo/cleo.log"), "log");
        clean(&env.app).unwrap();
        assert_eq!(
            fs::read_to_string(env.kept("p", "cleo/cleo.log")).unwrap(),
            "log"
        );
        assert!(!env.kept("p", "CLEO").exists());
    }

    #[test]
    fn default_mod_requires_modloader_first() {
        let env = Env::new();
        env.stage("Cool/file.txt", "hi");

        let err = deploy(&env.app, "p", &[plain_mod("Cool")]).unwrap_err();

        assert!(format!("{err:#}").contains("“Cool” needs Modloader"));
    }

    #[test]
    fn errors_on_missing_mod_folder_or_source() {
        let env = Env::new();
        let err = deploy(&env.app, "p", &[plain_mod("Ghost")]).unwrap_err();
        assert!(format!("{err:#}").contains("has no folder"));

        env.stage("M/other.txt", "x");
        let m = mod_with_rules("M", vec![rule("missing.txt", "missing.txt")]);
        let err = deploy(&env.app, "p", &[m]).unwrap_err();
        assert!(format!("{err:#}").contains("source doesn't exist"));
    }

    #[test]
    fn backs_up_and_restores_stock_files() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.stage("M/stock.dat", "modded");
        let mods = [mod_with_rules(
            "M",
            vec![rule("stock.dat", "data/stock.dat")],
        )];

        deploy(&env.app, "p", &mods).unwrap();
        assert_eq!(
            fs::read_to_string(env.game("data/stock.dat")).unwrap(),
            "modded"
        );
        assert_eq!(
            fs::read_to_string(env.game(".samml_backups/data/stock.dat")).unwrap(),
            "original"
        );

        clean(&env.app).unwrap();
        let restored = env.game("data/stock.dat");
        assert!(!restored.is_symlink());
        assert_eq!(fs::read_to_string(restored).unwrap(), "original");
        assert!(!env.game(".samml_backups").exists(), "emptied and removed");
    }

    #[test]
    fn deploy_and_clean_refuse_an_unreadable_receipt_and_point_to_repair() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        deploy(&env.app, "p", &mods).unwrap();
        fs::write(env.game(RECEIPT_FILE), "{").unwrap();

        for err in [
            clean(&env.app).unwrap_err(),
            deploy(&env.app, "p", &mods).unwrap_err(),
            deployed_profile(&env.app).unwrap_err(),
        ] {
            assert!(
                format!("{err:#}").contains("repair the game folder"),
                "{err:#}"
            );
        }
        assert!(env.game("a.txt").is_symlink(), "nothing was touched");
    }

    #[test]
    fn backups_no_receipt_mentions_block_deploy_and_clean() {
        let env = Env::new();
        env.write_game("data/stock.dat", "modded by hand");
        env.write_game(".samml_backups/data/stock.dat", "original");
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];

        for err in [
            clean(&env.app).unwrap_err(),
            deploy(&env.app, "p", &mods).unwrap_err(),
        ] {
            assert!(
                format!("{err:#}").contains("repair the game folder"),
                "{err:#}"
            );
        }
        assert!(!env.game("a.txt").exists());
    }

    #[test]
    fn clean_removes_links_and_created_dirs_only() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.stage("M/a.txt", "a");
        env.stage("M/b.txt", "b");
        let mods = [mod_with_rules(
            "M",
            vec![rule("a.txt", "data/a.txt"), rule("b.txt", "new/deep/b.txt")],
        )];

        deploy(&env.app, "p", &mods).unwrap();
        assert!(env.game("new/deep/b.txt").is_symlink());

        clean(&env.app).unwrap();

        assert!(!env.game("data/a.txt").exists());
        assert!(!env.game("new").exists(), "dirs we created are removed");
        assert!(
            env.game("data/stock.dat").is_file(),
            "pre-existing dirs stay"
        );
        // staging is untouched
        assert!(env.app.staging_dir().join("M/a.txt").is_file());
    }

    #[test]
    fn a_receipt_from_an_older_version_keeps_nothing_and_leaves_new_files() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "new/a.txt")])];
        deploy(&env.app, "p", &mods).unwrap();
        let mut old = receipt::read(&env.app.game_dir).unwrap().unwrap();
        old.game_files = None;
        receipt::write(&env.app.game_dir, &old).unwrap();
        env.write_game("new/user.txt", "keep me");

        let kept = clean(&env.app).unwrap().unwrap();

        assert!(kept.kept.is_empty());
        assert!(!env.game("new/a.txt").exists());
        assert!(env.game("new/user.txt").is_file());
    }

    // --- kept files ---

    impl Env {
        fn kept(&self, slug: &str, rel: &str) -> PathBuf {
            self.app.profiles_dir().join(slug).join("game").join(rel)
        }

        fn read_game(&self, rel: &str) -> String {
            fs::read_to_string(self.game(rel)).unwrap()
        }
    }

    #[test]
    fn what_was_made_while_playing_is_kept_for_that_profile_and_put_back() {
        let env = Env::new();
        env.write_game("stock.dat", "stock");
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "new/a.txt")])];
        deploy(&env.app, "p", &mods).unwrap();
        env.write_game("cleo.log", "log");
        env.write_game("new/user.txt", "mine");
        env.write_game("saves/slot/s.sav", "save");
        fs::create_dir_all(env.game("saves/empty")).unwrap();

        let kept = clean(&env.app).unwrap().unwrap();

        assert_eq!(kept.slug, "p");
        assert_eq!(kept.kept, ["cleo.log", "new/user.txt", "saves"]);
        for gone in ["cleo.log", "new", "saves"] {
            assert!(!env.game(gone).exists(), "{gone} left the game");
        }
        assert_eq!(env.read_game("stock.dat"), "stock", "stock files stay");
        assert_eq!(
            fs::read_to_string(env.kept("p", "saves/slot/s.sav")).unwrap(),
            "save"
        );
        assert!(env.kept("p", "saves/empty").is_dir());

        let other = deploy(&env.app, "q", &mods).unwrap();
        assert_eq!(other.put_back, 0);
        assert!(
            !env.game("cleo.log").exists(),
            "another profile has its own"
        );

        let report = deploy(&env.app, "p", &mods).unwrap();
        assert_eq!(report.previous.unwrap().slug, "q");
        assert_eq!(report.put_back, 3);
        assert!(report.not_put_back.is_empty());
        assert_eq!(env.read_game("cleo.log"), "log");
        assert_eq!(env.read_game("new/user.txt"), "mine");
        assert!(env.game("new/a.txt").is_symlink());
        assert_eq!(env.read_game("saves/slot/s.sav"), "save");
        assert!(env.game("saves/empty").is_dir());

        env.write_game("cleo.log", "more log");
        fs::remove_file(env.game("new/user.txt")).unwrap();
        clean(&env.app).unwrap();
        assert_eq!(
            fs::read_to_string(env.kept("p", "cleo.log")).unwrap(),
            "more log"
        );
        assert!(
            !env.kept("p", "new/user.txt").exists(),
            "a kept file the game deleted is no longer kept"
        );
        assert_eq!(
            fs::read_dir(env.app.profiles_dir().join("p"))
                .unwrap()
                .count(),
            1,
            "nothing is left beside the kept files"
        );
    }

    #[test]
    fn a_library_file_the_game_changed_becomes_the_profiles_own_copy() {
        let env = Env::new();
        env.stage("M/x.ini", "original");
        let mods = [mod_with_rules("M", vec![rule("x.ini", "x.ini")])];
        deploy(&env.app, "p", &mods).unwrap();
        fs::write(env.game("x.ini"), "changed by the game").unwrap();

        let kept = clean(&env.app).unwrap().unwrap();

        assert_eq!(kept.changed_in_library, ["x.ini"]);
        assert_eq!(
            fs::read_to_string(env.kept("p", "x.ini")).unwrap(),
            "changed by the game"
        );

        deploy(&env.app, "p", &mods).unwrap();
        assert!(
            !env.game("x.ini").is_symlink(),
            "its own copy, not the link"
        );
        assert_eq!(env.read_game("x.ini"), "changed by the game");
        let receipt = receipt::read(&env.app.game_dir).unwrap().unwrap();
        assert!(receipt.links.is_empty());
        fs::write(env.game("x.ini"), "changed again").unwrap();
        clean(&env.app).unwrap();
        assert_eq!(
            fs::read_to_string(env.kept("p", "x.ini")).unwrap(),
            "changed again"
        );
        assert_eq!(
            fs::read_to_string(env.app.staging_dir().join("M/x.ini")).unwrap(),
            "changed by the game",
            "the library changes only the first time"
        );
    }

    #[test]
    fn a_link_the_game_replaced_is_kept_and_the_stock_file_comes_back() {
        let env = Env::new();
        env.write_game("data/h.cfg", "stock");
        env.stage("M/h.cfg", "modded");
        let mods = [mod_with_rules("M", vec![rule("h.cfg", "data/h.cfg")])];
        deploy(&env.app, "p", &mods).unwrap();
        fs::remove_file(env.game("data/h.cfg")).unwrap();
        env.write_game("data/h.cfg", "the game's");

        clean(&env.app).unwrap();

        assert_eq!(env.read_game("data/h.cfg"), "stock");
        assert_eq!(
            fs::read_to_string(env.kept("p", "data/h.cfg")).unwrap(),
            "the game's"
        );

        deploy(&env.app, "p", &mods).unwrap();
        assert_eq!(env.read_game("data/h.cfg"), "the game's");
        clean(&env.app).unwrap();
        assert_eq!(env.read_game("data/h.cfg"), "stock");
        assert!(!backups::any(&env.app.game_dir).unwrap());
    }

    #[test]
    fn a_kept_file_that_cannot_go_back_stays_kept() {
        let env = Env::new();
        env.stage("M/x/inner.txt", "a folder now");
        fs::create_dir_all(env.kept("p", "")).unwrap();
        fs::write(env.kept("p", "x"), "a kept file").unwrap();
        let mods = [mod_with_rules("M", vec![rule("x", "./")])];

        let report = deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(report.put_back, 0);
        assert_eq!(report.not_put_back[0].path, "x");
        assert!(
            report.not_put_back[0]
                .reason
                .contains("a mod puts a folder there")
        );
        assert!(env.game("x/inner.txt").is_symlink());
        clean(&env.app).unwrap();
        assert_eq!(
            fs::read_to_string(env.kept("p", "x")).unwrap(),
            "a kept file"
        );
    }

    #[test]
    fn a_teardown_stopped_part_way_loses_nothing_when_run_again() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        deploy(&env.app, "p", &mods).unwrap();
        env.write_game("first.log", "1");
        clean(&env.app).unwrap();
        deploy(&env.app, "p", &mods).unwrap();
        env.write_game("second.log", "2");
        // Stopped while building the new set, before swapping it in.
        fs::create_dir_all(env.app.profiles_dir().join("p/game.new")).unwrap();
        fs::write(env.app.profiles_dir().join("p/game.new/junk"), "half").unwrap();
        // ...and, from another attempt, after taking the old set away.
        fs::rename(
            env.app.profiles_dir().join("p/game"),
            env.app.profiles_dir().join("p/game.old"),
        )
        .unwrap();

        clean(&env.app).unwrap();

        assert_eq!(fs::read_to_string(env.kept("p", "first.log")).unwrap(), "1");
        assert_eq!(
            fs::read_to_string(env.kept("p", "second.log")).unwrap(),
            "2"
        );
        assert!(!env.kept("p", "junk").exists());
        assert!(!env.app.profiles_dir().join("p/game.old").exists());
    }

    #[test]
    fn a_teardown_stopped_after_saving_does_not_save_again() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        deploy(&env.app, "p", &mods).unwrap();
        env.write_game("made.log", "1");
        let mut receipt = receipt::read(&env.app.game_dir).unwrap().unwrap();
        let profile_dir = env.app.profiles_dir().join("p");
        kept::save(&env.app.game_dir, &profile_dir, &receipt).unwrap();
        receipt.kept_saved = true;
        receipt::write(&env.app.game_dir, &receipt).unwrap();
        // Stopped part-way through taking the files out of the game.
        fs::remove_file(env.game("made.log")).unwrap();

        clean(&env.app).unwrap();

        assert_eq!(fs::read_to_string(env.kept("p", "made.log")).unwrap(), "1");
    }

    #[test]
    fn kept_files_a_stopped_deploy_had_not_put_back_stay_kept() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        fs::create_dir_all(env.kept("p", "")).unwrap();
        fs::write(env.kept("p", "kept.log"), "kept").unwrap();
        deploy(&env.app, "p", &mods).unwrap();
        // As if the deploy had stopped before putting kept.log back.
        let mut receipt = receipt::read(&env.app.game_dir).unwrap().unwrap();
        receipt.placed_done = false;
        receipt::write(&env.app.game_dir, &receipt).unwrap();
        fs::remove_file(env.game("kept.log")).unwrap();

        clean(&env.app).unwrap();

        assert_eq!(
            fs::read_to_string(env.kept("p", "kept.log")).unwrap(),
            "kept"
        );
    }

    #[test]
    fn clean_is_a_noop_without_a_receipt() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");

        clean(&env.app).unwrap();

        assert!(env.game("data/stock.dat").is_file());
    }

    #[test]
    fn redeploy_replaces_previous_deployment() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        env.stage("M/b.txt", "b");
        let first = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        let second = [mod_with_rules("M", vec![rule("b.txt", "b.txt")])];

        deploy(&env.app, "p", &first).unwrap();
        deploy(&env.app, "p", &second).unwrap();

        assert!(!env.game("a.txt").exists());
        assert!(env.game("b.txt").is_symlink());
    }

    #[test]
    fn failed_deploy_rolls_back_everything() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.stage("M/a.txt", "a");
        env.stage("M/stock.dat", "modded");
        env.stage("Broken/x.txt", "x");
        // a stock file where Broken needs a folder: only linking finds out
        env.write_game("blocker", "stock");
        let mods = [
            mod_with_rules(
                "M",
                vec![
                    rule("a.txt", "new/a.txt"),
                    rule("stock.dat", "data/stock.dat"),
                ],
            ),
            mod_with_rules("Broken", vec![rule("x.txt", "blocker/x.txt")]),
        ];

        let err = deploy(&env.app, "p", &mods).unwrap_err();

        assert!(format!("{err:#}").contains("the game folder was put back"));
        assert!(!env.game("new").exists(), "created dirs are removed");
        let stock = env.game("data/stock.dat");
        assert!(!stock.is_symlink());
        assert_eq!(fs::read_to_string(stock).unwrap(), "original");
        assert!(!env.game(".samml_backups/data/stock.dat").exists());
        assert!(!env.game(RECEIPT_FILE).exists());
        assert_eq!(deployed_profile(&env.app).unwrap(), None);
    }

    #[test]
    fn failed_redeploy_leaves_vanilla_not_the_old_deployment() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let good = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        let bad = [mod_with_rules("M", vec![rule("nope.txt", "nope.txt")])];
        deploy(&env.app, "good", &good).unwrap();

        deploy(&env.app, "bad", &bad).unwrap_err();

        assert!(!env.game("a.txt").exists());
        assert_eq!(deployed_profile(&env.app).unwrap(), None);
    }

    #[test]
    fn receipt_records_deployed_profile_until_clean() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        assert_eq!(deployed_profile(&env.app).unwrap(), None);

        deploy(&env.app, "my_profile", &mods).unwrap();
        assert_eq!(
            deployed_profile(&env.app).unwrap().as_deref(),
            Some("my_profile")
        );

        clean(&env.app).unwrap();
        assert_eq!(deployed_profile(&env.app).unwrap(), None);
        assert!(!env.game(RECEIPT_FILE).exists());
    }

    #[test]
    fn rejects_names_and_rules_that_escape_staging_or_the_game_dir() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        env.stage("Modloader/modloader/modloader.asi", "loader");
        fs::write(env.app.staging_dir().join("outside.txt"), "x").unwrap();

        let bad_name = plain_mod("../escape");
        let err = deploy(&env.app, "p", &[modloader(), bad_name]).unwrap_err();
        assert!(format!("{err:#}").contains("can't be used as a mod name"));

        let bad_target = mod_with_rules("M", vec![rule("a.txt", "../../evil")]);
        let err = deploy(&env.app, "p", &[bad_target]).unwrap_err();
        assert!(format!("{err:#}").contains("invalid file rules"));

        let bad_source = mod_with_rules("M", vec![rule("../outside.txt", "x")]);
        assert!(deploy(&env.app, "p", &[bad_source]).is_err());
    }

    #[test]
    fn dot_slash_target_places_items_in_the_game_folder() {
        let env = Env::new();
        env.stage("M/dir/a.txt", "a");
        env.stage("M/top.txt", "t");
        let mods = [mod_with_rules(
            "M",
            vec![rule("dir", "./"), rule("top.txt", "./")],
        )];

        deploy(&env.app, "p", &mods).unwrap();

        assert_eq!(fs::read_to_string(env.game("dir/a.txt")).unwrap(), "a");
        assert_eq!(fs::read_to_string(env.game("top.txt")).unwrap(), "t");
        clean(&env.app).unwrap();
        assert!(!env.game("dir").exists() && !env.game("top.txt").exists());
    }

    #[test]
    fn refuses_to_overwrite_an_existing_backup() {
        let env = Env::new();
        env.write_game("stock.dat", "original");
        env.write_game(".samml_backups/stock.dat", "older original");
        env.stage("M/stock.dat", "modded");
        let mods = [mod_with_rules("M", vec![rule("stock.dat", "stock.dat")])];

        let err = deploy(&env.app, "p", &mods).unwrap_err();

        assert!(
            format!("{err:#}").contains("repair the game folder"),
            "{err:#}"
        );
        assert_eq!(
            fs::read_to_string(env.game(".samml_backups/stock.dat")).unwrap(),
            "older original"
        );
    }

    #[test]
    fn clean_undoes_a_deploy_that_was_interrupted_part_way() {
        let env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.stage("M/a.txt", "a");
        env.stage("M/stock.dat", "modded");
        let mods = [mod_with_rules(
            "M",
            vec![
                rule("a.txt", "new/deep/a.txt"),
                rule("stock.dat", "data/stock.dat"),
                rule("a.txt", "later.txt"),
            ],
        )];
        deploy(&env.app, "p", &mods).unwrap();
        // as if killed after backing up stock.dat but before linking it, and
        // before reaching later.txt: the receipt was written up front
        fs::remove_file(env.game("data/stock.dat")).unwrap();
        fs::remove_file(env.game("later.txt")).unwrap();

        clean(&env.app).unwrap();

        assert_eq!(
            fs::read_to_string(env.game("data/stock.dat")).unwrap(),
            "original"
        );
        assert!(!env.game("new").exists());
        assert!(!env.game(RECEIPT_FILE).exists());
    }

    #[test]
    fn folders_are_worked_out_before_linking_and_removed_on_failure() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        env.write_game("blocker", "stock");
        let mods = [mod_with_rules(
            "M",
            vec![rule("a.txt", "new/a.txt"), rule("a.txt", "blocker/a.txt")],
        )];
        let per_mod = links_for(&env.app, &mods).unwrap();

        assert_eq!(folders_to_create(&per_mod), [env.game("new")]);
        // and a failure while linking still rolls everything back
        deploy(&env.app, "p", &mods).unwrap_err();
        assert!(!env.game("new").exists());
        assert!(!env.game(RECEIPT_FILE).exists());
    }

    #[test]
    fn folders_made_for_different_links_are_all_removed() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        env.stage("M/b.txt", "b");
        let mods = [mod_with_rules(
            "M",
            vec![rule("a.txt", "x/a.txt"), rule("b.txt", "x/y/b.txt")],
        )];
        deploy(&env.app, "p", &mods).unwrap();

        clean(&env.app).unwrap();

        assert!(!env.game("x").exists());
    }

    #[test]
    fn clean_removes_folders_deepest_first_in_receipts_from_older_versions() {
        let env = Env::new();
        fs::create_dir_all(env.game("x/y")).unwrap();
        let old = Receipt {
            profile: Some("p".into()),
            links: vec![],
            created_dirs: vec!["x".into(), "x/y".into()],
            ..Receipt::default()
        };
        receipt::write(&env.app.game_dir, &old).unwrap();

        clean(&env.app).unwrap();

        assert!(!env.game("x").exists());
    }

    // --- game saves ---

    impl Env {
        /// The game in a Steam library, with its Proton prefix, so game
        /// saves are swapped.
        fn in_steam() -> Self {
            let root = TempDir::new().unwrap();
            let steamapps = root.path().join("library/steamapps");
            let app = AppConfig {
                game_dir: steamapps.join("common/Grand Theft Auto San Andreas"),
                samml_dir: root.path().join("samml"),
                steam_app_id: None,
            };
            fs::create_dir_all(&app.game_dir).unwrap();
            fs::create_dir_all(app.staging_dir()).unwrap();
            fs::create_dir_all(steamapps.join("compatdata/12120/pfx/drive_c/users/steamuser"))
                .unwrap();
            Env { _root: root, app }
        }

        fn saves_folder(&self) -> PathBuf {
            saves::folder(&self.app).unwrap()
        }

        fn write_save(&self, name: &str, contents: &str) {
            fs::create_dir_all(self.saves_folder()).unwrap();
            fs::write(self.saves_folder().join(name), contents).unwrap();
        }

        fn read_save(&self, name: &str) -> Option<String> {
            fs::read_to_string(self.saves_folder().join(name)).ok()
        }

        fn saves_in_game(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.saves_folder())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| saves::is_save(n))
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn each_profile_has_its_own_saves_and_those_from_before_come_back() {
        let env = Env::in_steam();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "a.txt")])];
        env.write_save("GTASAsf1.b", "before");
        env.write_save("gta_sa.set", "settings");

        let report = deploy(&env.app, "p", &mods).unwrap();
        assert_eq!((report.saves_set_aside, report.saves_put_in), (1, 0));
        assert_eq!(report.saves_not_swapped, None);
        assert!(env.saves_in_game().is_empty(), "the profile has none yet");
        env.write_save("GTASAsf1.b", "p's 1");
        env.write_save("gta_sa.set", "new keys");

        let report = deploy(&env.app, "q", &mods).unwrap();
        let previous = report.previous.unwrap();
        assert_eq!(previous.saves, ["GTASAsf1.b"]);
        assert_eq!(previous.saves_restored, 1);
        assert_eq!(report.saves_set_aside, 1, "the save from before again");
        assert!(env.saves_in_game().is_empty());
        env.write_save("GTASAsf2.b", "q's 2");

        let kept = clean(&env.app).unwrap().unwrap();
        assert_eq!(kept.saves, ["GTASAsf2.b"]);
        assert_eq!(env.saves_in_game(), ["GTASAsf1.b"]);
        assert_eq!(env.read_save("GTASAsf1.b").unwrap(), "before");
        assert_eq!(
            env.read_save("gta_sa.set").unwrap(),
            "new keys",
            "settings are shared"
        );
        assert!(!env.saves_folder().join(saves::ASIDE_DIR).exists());

        let report = deploy(&env.app, "p", &mods).unwrap();
        assert_eq!(report.saves_put_in, 1);
        assert_eq!(env.saves_in_game(), ["GTASAsf1.b"]);
        assert_eq!(env.read_save("GTASAsf1.b").unwrap(), "p's 1");
        clean(&env.app).unwrap();
        assert_eq!(env.read_save("GTASAsf1.b").unwrap(), "before");
    }

    #[test]
    fn a_failed_deploy_leaves_the_saves_as_they_were() {
        let env = Env::in_steam();
        env.write_save("GTASAsf1.b", "before");
        let store = env.app.profiles_dir().join("p/saves");
        fs::create_dir_all(&store).unwrap();
        fs::write(store.join("GTASAsf2.b"), "p's 2").unwrap();
        env.stage("Broken/x.txt", "x");
        env.write_game("blocker", "stock");
        let mods = [mod_with_rules(
            "Broken",
            vec![rule("x.txt", "blocker/x.txt")],
        )];

        deploy(&env.app, "p", &mods).unwrap_err();

        assert_eq!(env.saves_in_game(), ["GTASAsf1.b"]);
        assert_eq!(env.read_save("GTASAsf1.b").unwrap(), "before");
        assert_eq!(
            fs::read_to_string(store.join("GTASAsf2.b")).unwrap(),
            "p's 2"
        );
    }

    #[test]
    fn a_teardown_stopped_after_keeping_the_saves_finishes_without_losing_any() {
        let env = Env::in_steam();
        env.write_save("GTASAsf1.b", "before");
        deploy(&env.app, "p", &[]).unwrap();
        env.write_save("GTASAsf3.b", "played");
        let mut receipt = receipt::read(&env.app.game_dir).unwrap().unwrap();
        let record = receipt.saves.clone().unwrap();
        let profile_dir = env.app.profiles_dir().join("p");
        saves::save(&env.saves_folder(), &profile_dir, &record).unwrap();
        receipt.kept_saved = true;
        receipt::write(&env.app.game_dir, &receipt).unwrap();
        // Stopped after taking the profile's save out.
        saves::remove(&env.saves_folder(), &record).unwrap();

        clean(&env.app).unwrap();

        assert_eq!(env.saves_in_game(), ["GTASAsf1.b"]);
        assert_eq!(env.read_save("GTASAsf1.b").unwrap(), "before");
        assert_eq!(
            fs::read_to_string(profile_dir.join("saves/GTASAsf3.b")).unwrap(),
            "played"
        );
    }

    #[test]
    fn saves_set_aside_that_no_receipt_mentions_block_deploy_and_clean() {
        let env = Env::in_steam();
        env.write_save("GTASAsf1.b", "before");
        deploy(&env.app, "p", &[]).unwrap();
        fs::remove_file(env.game(RECEIPT_FILE)).unwrap();

        let err = format!("{:#}", deploy(&env.app, "p", &[]).unwrap_err());
        assert!(err.contains("repair the game folder"), "{err}");
        let err = format!("{:#}", clean(&env.app).unwrap_err());
        assert!(err.contains("repair the game folder"), "{err}");
    }

    #[test]
    fn saves_are_not_swapped_when_the_saves_folder_cannot_be_found() {
        let env = Env::new();
        let report = deploy(&env.app, "p", &[]).unwrap();
        assert!(
            report
                .saves_not_swapped
                .unwrap()
                .contains("isn't in a Steam library")
        );
        assert!(
            receipt::read(&env.app.game_dir)
                .unwrap()
                .unwrap()
                .saves
                .is_none()
        );
    }
}
