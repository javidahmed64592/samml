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
//! When the receipt cannot be used (unreadable, or backups exist that no
//! receipt mentions), deploy and clean refuse and point to `repair`.

use crate::backups;
use crate::links::{self, LinkPair, MODLOADER_DIR, ModFiles};
use crate::receipt::{self, Receipt};
use anyhow::{Context, Result, bail};
use samml_manifest::{AppConfig, DeployMod};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// Why the game folder needs `repair`, for errors shown to the player.
const UNREADABLE_RECEIPT: &str = "the record of what was deployed cannot be read; \
     use repair to put the game folder back to how it was";
const UNRECORDED_BACKUPS: &str = "backed-up game files were found that no record of a \
     deploy mentions; use repair to put them back";

/// `path` relative to the game directory, as the receipt stores it.
fn relative(game_dir: &Path, path: &Path) -> String {
    path.strip_prefix(game_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Remove every symlink listed in the last receipt, then restore any stock
/// file/folder that was backed up to make room for it, then remove any
/// directory we created that's now empty. We never touch anything that
/// isn't either one of our own symlinks, one of our own backups, or one of
/// our own (now-empty) directories.
///
/// Every step is safe if the deploy never got that far: a link that was
/// not created yet is not a symlink, a stock file that was not moved yet
/// has no backup, and a folder that was not created is not there. So a
/// receipt written before an interrupted deploy is undone correctly.
///
/// Symlinks are processed in reverse of creation order, so that receipts
/// written before links were unfolded (which could hold a link placed
/// inside another link) are still undone child first.
fn teardown(game_dir: &Path) -> Result<()> {
    let Some(receipt) = receipt::read(game_dir).context(UNREADABLE_RECEIPT)? else {
        return check_no_unrecorded_backups(game_dir);
    };

    for rel in receipt.links.iter().rev() {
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
    let mut dirs: Vec<&String> = receipt.created_dirs.iter().collect();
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
    check_no_unrecorded_backups(game_dir)
}

/// Fails if backups are waiting to go back that no receipt covers (e.g. the
/// receipt was deleted by hand), since only `repair` can put them back.
fn check_no_unrecorded_backups(game_dir: &Path) -> Result<()> {
    if backups::any(game_dir)? {
        bail!("{UNRECORDED_BACKUPS}");
    }
    Ok(())
}

/// The folders and file links each mod needs (`result[i]` for `mods[i]`),
/// checked: names, rules and sources, `modloader/` before the mods that go
/// into it, and nothing inside a linked file. Reads only.
fn links_for(app: &AppConfig, mods: &[DeployMod]) -> Result<Vec<ModFiles>> {
    let game_dir = &app.game_dir;
    let staging_dir = app.staging_dir();
    let mut modloader_ready = game_dir.join(MODLOADER_DIR).exists();
    let mut per_mod = Vec::with_capacity(mods.len());
    for m in mods {
        let pairs = links::mod_links(m, &staging_dir, game_dir)
            .with_context(|| format!("deploying mod '{}'", m.name))?;
        if m.files.is_none() && !modloader_ready {
            bail!("{}", links::modloader_missing_message(&m.name));
        }
        modloader_ready |= pairs
            .iter()
            .any(|(link, _)| links::touches_modloader(game_dir, link));
        per_mod.push(pairs);
    }
    links::expand(game_dir, per_mod)
        .map_err(|(i, err)| err.context(format!("deploying mod '{}'", mods[i].name)))
}

/// Refuses, before anything is changed, links that would end up inside the
/// mod library (through a symlink in the game folder that leads there) or
/// that would need a backup where a leftover one already is.
fn check_links(app: &AppConfig, links: &[&LinkPair]) -> Result<()> {
    let game_dir = &app.game_dir;
    let library = app
        .staging_dir()
        .canonicalize()
        .with_context(|| format!("reading {}", app.staging_dir().display()))?;
    for (link_path, _) in links {
        let rel = relative(game_dir, link_path);
        if let Some(existing) = link_path.ancestors().skip(1).find(|p| p.exists()) {
            let real = existing
                .canonicalize()
                .with_context(|| format!("reading {}", existing.display()))?;
            if real.starts_with(&library) {
                bail!(
                    "{rel} would be created inside the mod library, because {} in the game \
                     folder leads to {}; remove that link from the game folder and deploy again",
                    relative(game_dir, existing),
                    real.display()
                );
            }
        }
        let backup = backups::path_for(game_dir, &rel);
        if !link_path.is_symlink() && link_path.exists() && backup.exists() {
            bail!(
                "a backup already exists at {} but {} is not a symlink - \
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
        bail!("source does not exist: {}", target.display());
    }
    if link_path.is_symlink() {
        fs::remove_file(link_path)?;
    } else if link_path.exists() {
        let backup = backups::path_for(game_dir, &relative(game_dir, link_path));
        if backup.exists() {
            bail!(
                "a backup already exists at {} but {} is not a symlink - \
                 refusing to proceed, this looks like a leftover inconsistent state",
                backup.display(),
                link_path.display()
            );
        }
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(link_path, &backup).with_context(|| {
            format!("backing up {} -> {}", link_path.display(), backup.display())
        })?;
    }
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
                .with_context(|| format!("deploying mod '{}'", m.name))?;
        }
    }
    Ok(())
}

/// Deploy the given mods (already the active ones, in deploy order). Each
/// file is a symlink straight into STAGING_DIR and each folder a real one
/// in GAME_DIR; nothing is copied. Any stock file a mod
/// overwrites is backed up first and restored on the next teardown.
///
/// All-or-nothing: if any mod fails, everything already done is rolled
/// back and the game directory is left as it was found.
pub fn deploy(app: &AppConfig, profile_slug: &str, mods: &[DeployMod]) -> Result<()> {
    let game_dir = &app.game_dir;

    teardown(game_dir)?;

    let per_mod = links_for(app, mods)?;
    let all: Vec<&LinkPair> = per_mod.iter().flat_map(|m| &m.links).collect();
    check_links(app, &all)?;
    let folders = folders_to_create(&per_mod);

    // Written before anything changes, so even if the app is killed
    // part-way the receipt names everything that may have been done.
    let receipt = Receipt {
        profile: Some(profile_slug.to_string()),
        links: all.iter().map(|(l, _)| relative(game_dir, l)).collect(),
        created_dirs: folders.iter().map(|d| relative(game_dir, d)).collect(),
    };
    receipt::write(game_dir, &receipt)?;

    match apply(game_dir, mods, &folders, &per_mod) {
        Ok(()) => Ok(()),
        Err(err) => Err(match teardown(game_dir) {
            Ok(()) => err.context("deploy failed; changes were rolled back"),
            Err(rollback_err) => err.context(format!(
                "deploy failed and rollback also failed (run clean to retry): {rollback_err:#}"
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

/// Tear down to a clean vanilla state without deploying anything.
pub fn clean(app: &AppConfig) -> Result<()> {
    teardown(&app.game_dir)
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
        assert!(err.contains("deploying mod 'B'"), "{err}");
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

    #[test]
    fn default_mod_requires_modloader_first() {
        let env = Env::new();
        env.stage("Cool/file.txt", "hi");

        let err = deploy(&env.app, "p", &[plain_mod("Cool")]).unwrap_err();

        assert!(format!("{err:#}").contains("modloader/ does not exist"));
    }

    #[test]
    fn errors_on_missing_mod_folder_or_source() {
        let env = Env::new();
        let err = deploy(&env.app, "p", &[plain_mod("Ghost")]).unwrap_err();
        assert!(format!("{err:#}").contains("has no folder"));

        env.stage("M/other.txt", "x");
        let m = mod_with_rules("M", vec![rule("missing.txt", "missing.txt")]);
        let err = deploy(&env.app, "p", &[m]).unwrap_err();
        assert!(format!("{err:#}").contains("source does not exist"));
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
            assert!(format!("{err:#}").contains("use repair"), "{err:#}");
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
            assert!(format!("{err:#}").contains("use repair"), "{err:#}");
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
    fn clean_leaves_foreign_files_in_created_dirs() {
        let env = Env::new();
        env.stage("M/a.txt", "a");
        let mods = [mod_with_rules("M", vec![rule("a.txt", "new/a.txt")])];
        deploy(&env.app, "p", &mods).unwrap();
        env.write_game("new/user.txt", "keep me");

        clean(&env.app).unwrap();

        assert!(!env.game("new/a.txt").exists());
        assert!(env.game("new/user.txt").is_file());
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

        assert!(format!("{err:#}").contains("rolled back"));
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
        assert!(format!("{err:#}").contains("cannot be used as a mod name"));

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

        assert!(format!("{err:#}").contains("use repair"), "{err:#}");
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
        };
        receipt::write(&env.app.game_dir, &old).unwrap();

        clean(&env.app).unwrap();

        assert!(!env.game("x").exists());
    }
}
