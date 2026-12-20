//! The one object the desktop app talks to: every action a player can
//! take, as a single method.
//!
//! `Manager` owns the `AppConfig` and strings the other modules together
//! (load a profile, edit it, save it; plan, resolve, deploy; and so on), so
//! a Tauri command is a one-line call. It adds no rules of its own beyond
//! what composing the modules needs.
//!
//! Anything that changes the library, a profile, or the game directory runs
//! under one lock, so two UI actions at once (e.g. adding two mods to the
//! same profile) cannot overwrite each other's changes. Reads are not
//! locked, and copying files into a mod (`import_into_mod`) is not either,
//! so a long import never freezes the rest of the app.
//!
//! A manager works on one config for its whole life. To use other folders
//! the app opens a new one and retires the old with `hand_over`, which is
//! refused while switching would leave something behind: a profile in the
//! game (its links, backups and saves are found from GAME_DIR, and its
//! teardown writes into PROFILES_DIR), a game folder that needs repair, or
//! a copy into the library. Once retired, every change is refused, so an
//! action that started on the old folders can't finish there.
//!
//! Deleting or renaming things never touches the game directory: a deployed
//! profile that is deleted stays deployed (see `deployed`) until `clean` or
//! the next deploy, and a renamed or deleted mod shows up as an out-of-date
//! deployment in the plan.

use crate::{
    browse, config, deploy, import, launch, left_out, library, plan, profile_mods, profiles,
    receipt, repair, resolve, saves, usage,
};
use anyhow::{Context, Result, bail};
use samml_manifest::{
    AppConfig, ConflictPolicy, DeployPlan, DeployReport, DeployedInfo, FileEntry, FileRule,
    ImportPreview, ImportProgress, ImportReport, ImportSource, KeptReport, LeftOutItem, LibraryMod,
    Placement, Profile, ProfileInfo, ProfileSaves, RepairReport,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Every player action, for the desktop app. Actions that change the library, a
/// profile or the game directory take one lock, so two at once can't overwrite each
/// other.
pub struct Manager {
    config: AppConfig,
    /// Held while changing the library, a profile or the game directory.
    write_lock: Mutex<()>,
    /// How many copies into the library are running (they don't hold the lock).
    copies: AtomicUsize,
    /// Set by `hand_over`: from then on every change is refused.
    retired: AtomicBool,
}

/// Counts a running copy for as long as it lives.
struct Copying<'a>(&'a AtomicUsize);

impl Drop for Copying<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Why changes are refused once the manager has handed over.
const RETIRED: &str = "SAMML has switched to other folders; try again";

impl Manager {
    /// Creates a manager for `config`, without checking it. [`Manager::open`] checks it.
    pub fn new(config: AppConfig) -> Self {
        Manager {
            config,
            write_lock: Mutex::new(()),
            copies: AtomicUsize::new(0),
            retired: AtomicBool::new(false),
        }
    }

    /// Opens the config file, refusing one whose paths are not usable (use
    /// `config::config_status` first to show setup), and makes sure the
    /// SAMML folder exists.
    pub fn open(config_path: &Path) -> Result<Self> {
        let loaded = config::load_config(config_path)?;
        Self::checked(loaded)
            .with_context(|| format!("opening the config at {}", config_path.display()))
    }

    /// A manager for `config`, refusing it if its paths are not usable, and
    /// making sure the SAMML folder exists.
    pub fn checked(config: AppConfig) -> Result<Self> {
        let problems = config::check_config(&config);
        if !problems.is_empty() {
            let messages: Vec<_> = problems
                .iter()
                .map(|p| format!("{:?}: {}", p.field, p.message))
                .collect();
            bail!("the folders are not usable: {}", messages.join("; "));
        }
        config::ensure_dirs(&config)?;
        Ok(Self::new(config))
    }

    /// The config that the manager uses.
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// The lock for changing anything, refused once the manager has handed over.
    fn lock(&self) -> Result<MutexGuard<'_, ()>> {
        // A panic in another action must not wedge the app: the files it
        // was writing are replaced atomically, so the state is still sound.
        let guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.retired.load(Ordering::SeqCst) {
            bail!(RETIRED);
        }
        Ok(guard)
    }

    /// Counts a copy into the library until the result is dropped. Counted
    /// under the lock, so `hand_over` sees every copy that has started.
    fn start_copy(&self) -> Result<Copying<'_>> {
        let _guard = self.lock()?;
        self.copies.fetch_add(1, Ordering::SeqCst);
        Ok(Copying(&self.copies))
    }

    // --- Folders ----------------------------------------------------------

    /// Why the app can't switch to other folders right now, in words for the
    /// player, or `None` if it can. Read-only; `hand_over` checks again.
    pub fn why_folders_cant_change(&self) -> Result<Option<String>> {
        if self.retired.load(Ordering::SeqCst) {
            return Ok(Some(RETIRED.into()));
        }
        if self.copies.load(Ordering::SeqCst) > 0 {
            return Ok(Some(
                "Files are being copied into the library. Change the folders once they are in."
                    .into(),
            ));
        }
        if let Some(reason) = repair::needs_repair(&self.config) {
            return Ok(Some(format!(
                "SAMML can't trust its record of what it put in the game folder: {reason}. \
                 Repair the game folder before changing the folders."
            )));
        }
        if receipt::read(&self.config.game_dir)?.is_none() {
            return Ok(None);
        }
        let which = match self.deployed()?.and_then(|d| d.name) {
            Some(name) => format!("\u{201c}{name}\u{201d} is"),
            None => "A profile is".into(),
        };
        Ok(Some(format!(
            "{which} in the game. Remove it from the game before changing the folders, so that \
             its mods, and what was made while playing, aren't left behind."
        )))
    }

    /// Retires this manager for other folders: runs `switch` (which saves
    /// the new config and puts the new manager in place), then refuses every
    /// change from here on. Refused, without running `switch`, for any
    /// reason [`Manager::why_folders_cant_change`] gives. All under the lock,
    /// so nothing changes between the check and the switch.
    pub fn hand_over(&self, switch: impl FnOnce() -> Result<()>) -> Result<()> {
        let _guard = self.lock()?;
        if let Some(reason) = self.why_folders_cant_change()? {
            bail!(reason);
        }
        switch()?;
        self.retired.store(true, Ordering::SeqCst);
        Ok(())
    }

    // --- Profiles ---------------------------------------------------------

    /// Every profile's slug and name.
    pub fn list_profiles(&self) -> Result<Vec<ProfileInfo>> {
        profiles::list_profiles(&self.config.profiles_dir())
    }

    fn load_profile(&self, slug: &str) -> Result<Profile> {
        profiles::find_profile_by_slug(&self.config.profiles_dir(), slug)?
            .with_context(|| format!("profile '{slug}' not found"))
    }

    fn info_for(&self, slug: String) -> Result<ProfileInfo> {
        let name = self.load_profile(&slug)?.name;
        Ok(ProfileInfo { slug, name })
    }

    /// Creates an empty profile.
    pub fn create_profile(&self, name: &str) -> Result<ProfileInfo> {
        let _guard = self.lock()?;
        let (slug, _) = profiles::create_profile(&self.config.profiles_dir(), name)?;
        self.info_for(slug)
    }

    /// Changes a profile's name. Its slug, and so its file, stay the same.
    pub fn rename_profile(&self, slug: &str, new_name: &str) -> Result<()> {
        let _guard = self.lock()?;
        profiles::rename_profile(&self.config.profiles_dir(), slug, new_name)
    }

    /// Copies a profile's mod list under a new name. The mods themselves are shared.
    pub fn duplicate_profile(&self, slug: &str, new_name: &str) -> Result<ProfileInfo> {
        let _guard = self.lock()?;
        let (new_slug, _) =
            profiles::duplicate_profile(&self.config.profiles_dir(), slug, new_name)?;
        self.info_for(new_slug)
    }

    /// Deletes the profile and the files it keeps from playing. Refused
    /// while it is in the game: removing it first keeps what was made while
    /// playing, which deleting then removes with it.
    pub fn delete_profile(&self, slug: &str) -> Result<()> {
        let _guard = self.lock()?;
        if deploy::deployed_profile(&self.config)?.as_deref() == Some(slug) {
            let name = self.load_profile(slug)?.name;
            bail!(
                "\u{201c}{name}\u{201d} is in the game right now; remove it from the game \
                 before deleting it"
            );
        }
        profiles::delete_profile(&self.config.profiles_dir(), slug)
    }

    /// Loads the profile, applies `edit`, and saves it, all under the lock.
    fn edit_profile(
        &self,
        slug: &str,
        edit: impl FnOnce(&mut Profile) -> Result<()>,
    ) -> Result<()> {
        let _guard = self.lock()?;
        let mut profile = self.load_profile(slug)?;
        edit(&mut profile)?;
        profiles::save_profile(&self.config.profiles_dir(), slug, &profile)
    }

    /// Adds a library mod to the end of the profile (active).
    pub fn add_mod_to_profile(&self, slug: &str, id: &str) -> Result<()> {
        let staging = self.config.staging_dir();
        self.edit_profile(slug, |profile| {
            library::entry(&library::load_library(&staging)?, id)?;
            profile_mods::add_mod(profile, id)
        })
    }

    /// Takes the mod out of the profile; the mod stays in the library.
    pub fn remove_mod_from_profile(&self, slug: &str, id: &str) -> Result<()> {
        self.edit_profile(slug, |profile| {
            profile_mods::remove_mod(profile, id).map(|_| ())
        })
    }

    /// Turns a mod on or off in the profile.
    pub fn set_profile_mod_active(&self, slug: &str, id: &str, active: bool) -> Result<()> {
        self.edit_profile(slug, |profile| {
            profile_mods::set_mod_active(profile, id, active)
        })
    }

    /// Moves a mod to `new_index` in the profile's deploy order.
    pub fn move_profile_mod(&self, slug: &str, id: &str, new_index: usize) -> Result<()> {
        self.edit_profile(slug, |profile| {
            profile_mods::move_mod(profile, id, new_index)
        })
    }

    // --- Library ----------------------------------------------------------

    /// Every mod in the library. Folders dropped into staging get their id
    /// here.
    /// Each usable mod's `left_out` says what its rules don't deploy.
    pub fn list_mods(&self) -> Result<Vec<LibraryMod>> {
        let staging = self.config.staging_dir();
        let _guard = self.lock()?;
        let mut mods = library::list_mods(&staging)?;
        // What is left out is information; a folder that can't be read
        // mustn't hide the whole library.
        for m in mods.iter_mut().filter(|m| m.problem.is_none()) {
            m.left_out =
                left_out::of_mod(&staging, &m.name, m.files.as_deref()).unwrap_or_default();
        }
        Ok(mods)
    }

    /// The profiles that use the mod, e.g. to show before deleting it.
    pub fn profiles_using_mod(&self, id: &str) -> Result<Vec<ProfileInfo>> {
        usage::profiles_using_mod(&self.config.profiles_dir(), id)
    }

    /// Creates a mod named `name` with the given deploy rules and copies
    /// `sources` into it. If the copy fails, the new mod is removed again.
    /// Returns the new mod's id.
    pub fn create_mod(
        &self,
        name: &str,
        files: Option<Vec<FileRule>>,
        sources: &[PathBuf],
        placement: Placement,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<String> {
        let staging = self.config.staging_dir();
        let _copying = self.start_copy()?;
        let (id, _) = {
            let _guard = self.lock()?;
            library::add_mod(&staging, name, files)?
        };
        let imported = import::import_into_mod(
            &staging,
            &id,
            sources,
            placement,
            ConflictPolicy::Fail,
            progress,
        );
        if let Err(err) = imported {
            // A copy holds off `hand_over`, so the lock can't be refused here.
            let _guard = self.lock()?;
            let _ = library::delete_mod(&staging, &id);
            return Err(err);
        }
        Ok(id)
    }

    /// Renames the mod. Profiles are unaffected (they use ids); the game
    /// folder follows on the next deploy.
    pub fn rename_mod(&self, id: &str, new_name: &str) -> Result<()> {
        let _guard = self.lock()?;
        library::rename_mod(&self.config.staging_dir(), id, new_name)
    }

    /// Sets where the mod's files go. `None` or an empty list deploys the whole folder to
    /// `modloader/<name>`.
    pub fn set_mod_files(&self, id: &str, files: Option<Vec<FileRule>>) -> Result<()> {
        let _guard = self.lock()?;
        library::set_mod_files(&self.config.staging_dir(), id, files)
    }

    /// Deletes the mod's files and removes it from every profile that uses
    /// it, returning those profiles.
    pub fn delete_mod(&self, id: &str) -> Result<Vec<ProfileInfo>> {
        let _guard = self.lock()?;
        usage::delete_mod_everywhere(&self.config, id)
    }

    /// The items directly inside a folder of the mod (empty or `.` for its root), folders
    /// first, for the rule picker.
    pub fn list_mod_files(&self, id: &str, relative: &str) -> Result<Vec<FileEntry>> {
        browse::list_mod_files(&self.config.staging_dir(), id, relative)
    }

    /// The items directly inside a folder (empty for its root) of a mod not
    /// added yet: what importing `sources` with `placement` would put there,
    /// for choosing its rules before anything is copied.
    pub fn list_source_files(
        &self,
        sources: &[PathBuf],
        placement: Placement,
        relative: &str,
    ) -> Result<Vec<FileEntry>> {
        browse::list_source_files(sources, placement, relative)
    }

    /// Which of `items` (paths inside a mod not added yet, as its rules name
    /// them) importing `sources` with `placement` would not provide.
    pub fn missing_from_sources(
        &self,
        sources: &[PathBuf],
        placement: Placement,
        items: &[String],
    ) -> Result<Vec<String>> {
        browse::missing_from_sources(sources, placement, items)
    }

    /// What in the mod's folder the rules `files` (not saved yet, perhaps)
    /// would leave out of the game.
    pub fn left_out_of_mod(
        &self,
        id: &str,
        files: Option<&[FileRule]>,
    ) -> Result<Vec<LeftOutItem>> {
        let staging = self.config.staging_dir();
        let library = library::load_library(&staging)?;
        let name = &library::entry(&library, id)?.name;
        left_out::of_mod(&staging, name, files)
    }

    /// What the rules `files` would leave out of a mod not added yet, made
    /// by importing `sources` with `placement`.
    pub fn left_out_of_sources(
        &self,
        sources: &[PathBuf],
        placement: Placement,
        files: Option<&[FileRule]>,
    ) -> Result<Vec<LeftOutItem>> {
        left_out::of_sources(sources, placement, files)
    }

    /// Why each of `names`, for mods about to be added together, can't be
    /// used, or `None` where it can. Read-only: checked before anything is
    /// copied; `create_mod` checks again.
    pub fn check_new_mod_names(&self, names: &[String]) -> Result<Vec<Option<String>>> {
        library::check_new_names(&self.config.staging_dir(), names)
    }

    /// What each of the chosen `sources` is and holds, before importing
    /// them into a new or existing mod.
    pub fn describe_sources(&self, sources: &[PathBuf]) -> Result<Vec<ImportSource>> {
        import::describe_sources(sources)
    }

    /// What importing `sources` into the mod would do, without changing anything.
    pub fn preview_import(
        &self,
        id: &str,
        sources: &[PathBuf],
        placement: Placement,
    ) -> Result<ImportPreview> {
        import::preview_import(&self.config.staging_dir(), id, sources, placement)
    }

    /// Copies `sources` into an existing mod. Not locked, so a long copy
    /// does not block other actions.
    pub fn import_into_mod(
        &self,
        id: &str,
        sources: &[PathBuf],
        placement: Placement,
        policy: ConflictPolicy,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<ImportReport> {
        let staging = self.config.staging_dir();
        let _copying = self.start_copy()?;
        let left_out_now = || -> Result<Vec<LeftOutItem>> {
            let library = library::load_library(&staging)?;
            let settings = library::entry(&library, id)?;
            left_out::of_mod(&staging, &settings.name, settings.files.as_deref())
        };
        let before = left_out_now()?;
        let mut report =
            import::import_into_mod(&staging, id, sources, placement, policy, progress)?;
        // The files are in; not knowing what is left out mustn't turn that
        // into a failure.
        report.left_out = left_out_now()
            .map(|after| left_out::added(&before, after))
            .unwrap_or_default();
        Ok(report)
    }

    // --- Deploying --------------------------------------------------------

    /// What deploying the profile would do, and whether the game directory
    /// already matches.
    pub fn plan(&self, slug: &str) -> Result<DeployPlan> {
        let profile = self.load_profile(slug)?;
        plan::plan_deploy(&self.config, slug, &profile)
    }

    /// The profile's game saves by slot, with when each was last saved;
    /// while it is deployed, the ones in the game. Doesn't take the lock,
    /// so it can be read while playing.
    pub fn profile_saves(&self, slug: &str) -> Result<ProfileSaves> {
        self.load_profile(slug)?;
        let receipt = match repair::needs_repair(&self.config) {
            Some(_) => None,
            None => receipt::read(&self.config.game_dir)?,
        };
        saves::of_profile(&self.config, slug, receipt.as_ref())
    }

    /// Deploys the profile and puts back the files it keeps, replacing
    /// whatever is deployed (whose files are kept for it first). All or
    /// nothing. Says what was kept and put back.
    pub fn deploy(&self, slug: &str) -> Result<DeployReport> {
        let _guard = self.lock()?;
        let profile = self.load_profile(slug)?;
        let mods = resolve::resolve_profile(&self.config.staging_dir(), &profile)?;
        deploy::deploy(&self.config, slug, &mods)
    }

    /// Removes everything deployed and restores backed-up game files,
    /// keeping what was made while playing for the deployed profile. Says
    /// what was kept, or `None` if nothing was deployed.
    pub fn clean(&self) -> Result<Option<KeptReport>> {
        let _guard = self.lock()?;
        deploy::clean(&self.config)
    }

    /// Puts the game directory back without trusting the deploy record, for
    /// when the plan's state is `NeedsRepair` (see `repair`).
    pub fn repair(&self) -> Result<RepairReport> {
        let _guard = self.lock()?;
        repair::repair(&self.config)
    }

    /// The profile deployed right now, if any.
    pub fn deployed(&self) -> Result<Option<DeployedInfo>> {
        let Some(slug) = deploy::deployed_profile(&self.config)? else {
            return Ok(None);
        };
        let name = profiles::find_profile_by_slug(&self.config.profiles_dir(), &slug)
            .ok()
            .flatten()
            .map(|p| p.name);
        Ok(Some(DeployedInfo { slug, name }))
    }

    /// Starts the game through Steam.
    pub fn launch(&self) -> Result<()> {
        launch::launch(&self.config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_manifest::{DeployState, FileRule};
    use std::fs;
    use std::sync::Arc;
    use tempfile::TempDir;

    struct Env {
        root: TempDir,
        manager: Manager,
    }

    fn rule(source: &str, target: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: target.into(),
        }
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let game = root.path().join("Game");
            fs::create_dir_all(&game).unwrap();
            fs::write(game.join("gta-sa.exe"), "").unwrap();
            let config = AppConfig {
                game_dir: game,
                samml_dir: root.path().join("samml"),
                steam_app_id: Some(12120),
            };
            config::ensure_dirs(&config).unwrap();
            Env {
                root,
                manager: Manager::new(config),
            }
        }

        /// A folder of downloaded files to import from.
        fn download(&self, name: &str, files: &[&str]) -> PathBuf {
            let dir = self.root.path().join("downloads").join(name);
            for f in files {
                let path = dir.join(f);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, f).unwrap();
            }
            dir
        }

        fn create_mod(&self, name: &str, files: &[&str], rules: Option<Vec<FileRule>>) -> String {
            let source = self.download(name, files);
            self.manager
                .create_mod(name, rules, &[source], Placement::Contents, |_| {})
                .unwrap()
        }

        fn game(&self, rel: &str) -> PathBuf {
            self.manager.config().game_dir.join(rel)
        }

        /// Modloader first, as a real profile has it.
        fn profile_with_modloader(&self, name: &str) -> (String, String) {
            let modloader = self.create_mod(
                "Modloader",
                &["modloader/.data/x", "modloader.asi"],
                Some(vec![
                    rule("modloader", "modloader"),
                    rule("modloader.asi", "modloader.asi"),
                ]),
            );
            let profile = self.manager.create_profile(name).unwrap();
            self.manager
                .add_mod_to_profile(&profile.slug, &modloader)
                .unwrap();
            (profile.slug, modloader)
        }
    }

    // --- opening ---

    #[test]
    fn open_refuses_an_unusable_config_and_creates_the_folders_for_a_good_one() {
        let env = Env::new();
        let path = env.root.path().join("cfg/config.json");
        let mut config = env.manager.config().clone();
        config.game_dir = env.root.path().join("nope");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_string(&config).unwrap()).unwrap();
        let err = Manager::open(&path).err().unwrap();
        let err = format!("{err:#}");
        assert!(
            err.contains("config.json: the folders are not usable"),
            "{err}"
        );

        config.game_dir = env.manager.config().game_dir.clone();
        config.samml_dir = env.root.path().join("fresh");
        config::save_config(&path, &config).unwrap();
        let manager = Manager::open(&path).unwrap();
        assert!(manager.config().staging_dir().is_dir());
        assert!(manager.config().profiles_dir().is_dir());
    }

    // --- switching folders ---

    #[test]
    fn handing_over_runs_the_switch_and_then_refuses_every_change() {
        let env = Env::new();
        let m = &env.manager;
        let p = m.create_profile("P").unwrap().slug;
        assert_eq!(m.why_folders_cant_change().unwrap(), None);
        let mut switched = false;

        m.hand_over(|| {
            switched = true;
            Ok(())
        })
        .unwrap();

        assert!(switched);
        let err = m.rename_profile(&p, "Q").unwrap_err();
        assert!(err.to_string().contains("switched"), "{err}");
        assert!(m.create_profile("R").is_err());
        assert!(m.deploy(&p).is_err());
        assert!(m.why_folders_cant_change().unwrap().is_some());
        assert!(m.hand_over(|| Ok(())).is_err(), "only once");
        assert_eq!(m.list_profiles().unwrap().len(), 1, "reading still works");
    }

    #[test]
    fn a_switch_that_fails_leaves_the_manager_working() {
        let env = Env::new();
        let m = &env.manager;

        let err = m.hand_over(|| bail!("disk full")).unwrap_err();

        assert_eq!(err.to_string(), "disk full");
        m.create_profile("P").unwrap();
    }

    #[test]
    fn handing_over_is_refused_while_a_profile_is_in_the_game() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Vanilla Plus");
        m.deploy(&p).unwrap();

        let reason = m.why_folders_cant_change().unwrap().unwrap();
        assert!(
            reason.contains("\u{201c}Vanilla Plus\u{201d} is in the game"),
            "{reason}"
        );
        let err = m.hand_over(|| panic!("not switched")).unwrap_err();
        assert_eq!(err.to_string(), reason);
        m.rename_profile(&p, "Still Working").unwrap();

        m.clean().unwrap();
        assert_eq!(m.why_folders_cant_change().unwrap(), None);
    }

    #[test]
    fn handing_over_is_refused_while_the_game_folder_needs_repair() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        fs::write(env.game(".samml_receipt.json"), "garbage").unwrap();

        let reason = m.why_folders_cant_change().unwrap().unwrap();

        assert!(reason.contains("Repair the game folder"), "{reason}");
        assert!(m.hand_over(|| panic!("not switched")).is_err());
    }

    #[test]
    fn handing_over_is_refused_while_files_are_being_copied() {
        let env = Env::new();
        let manager = Arc::new(env.manager);
        let id = {
            let source = env.root.path().join("downloads/A");
            fs::create_dir_all(&source).unwrap();
            fs::write(source.join("f"), "f").unwrap();
            manager
                .create_mod("A", None, &[source], Placement::Contents, |_| {})
                .unwrap()
        };
        let source = env.root.path().join("downloads/B");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("g"), "g").unwrap();
        // The copy stops after its first file until the test lets it go on.
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let copy = {
            let manager = Arc::clone(&manager);
            std::thread::spawn(move || {
                manager.import_into_mod(
                    &id,
                    &[source],
                    Placement::Contents,
                    ConflictPolicy::Fail,
                    |_| {
                        started_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                    },
                )
            })
        };
        started_rx.recv().unwrap();

        let reason = manager.why_folders_cant_change().unwrap().unwrap();
        assert!(reason.contains("being copied"), "{reason}");
        assert!(manager.hand_over(|| panic!("not switched")).is_err());

        go_tx.send(()).unwrap();
        copy.join().unwrap().unwrap();
        assert_eq!(manager.why_folders_cant_change().unwrap(), None);
    }

    // --- profiles ---

    #[test]
    fn profile_lifecycle_create_rename_duplicate_delete() {
        let env = Env::new();
        let m = &env.manager;

        let created = m.create_profile("  My Profile ").unwrap();
        assert_eq!(
            (created.slug.as_str(), created.name.as_str()),
            ("my_profile", "My Profile")
        );

        m.rename_profile(&created.slug, "Renamed").unwrap();
        let copy = m.duplicate_profile(&created.slug, "Copy").unwrap();
        let names: Vec<_> = m
            .list_profiles()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Copy", "Renamed"]);

        m.delete_profile(&copy.slug).unwrap();
        assert_eq!(m.list_profiles().unwrap().len(), 1);
        assert!(m.plan(&copy.slug).is_err());
        assert!(m.plan("../escape").is_err());
    }

    #[test]
    fn editing_a_profile_adds_toggles_moves_and_removes_mods() {
        let env = Env::new();
        let m = &env.manager;
        let a = env.create_mod("A", &["f"], None);
        let b = env.create_mod("B", &["f"], None);
        let p = m.create_profile("P").unwrap().slug;

        m.add_mod_to_profile(&p, &a).unwrap();
        m.add_mod_to_profile(&p, &b).unwrap();
        m.move_profile_mod(&p, &b, 0).unwrap();
        m.set_profile_mod_active(&p, &a, false).unwrap();

        let view = m.plan(&p).unwrap();
        let shown: Vec<_> = view
            .mods
            .iter()
            .map(|v| (v.name.as_deref().unwrap(), v.active))
            .collect();
        assert_eq!(shown, [("B", true), ("A", false)]);

        m.remove_mod_from_profile(&p, &a).unwrap();
        assert_eq!(m.plan(&p).unwrap().mods.len(), 1);
        assert_eq!(m.list_mods().unwrap().len(), 2, "the library keeps it");
    }

    #[test]
    fn only_library_mods_can_be_added_to_a_profile() {
        let env = Env::new();
        let p = env.manager.create_profile("P").unwrap().slug;

        let err = env
            .manager
            .add_mod_to_profile(&p, "ghost-0000")
            .unwrap_err();

        assert!(err.to_string().contains("no mod with id"), "{err}");
        assert!(env.manager.plan(&p).unwrap().mods.is_empty());
    }

    #[test]
    fn concurrent_edits_to_one_profile_do_not_lose_updates() {
        let env = Env::new();
        let ids: Vec<String> = (0..16)
            .map(|i| env.create_mod(&format!("Mod {i}"), &["f"], None))
            .collect();
        let slug = env.manager.create_profile("P").unwrap().slug;
        let manager = Arc::new(env.manager);

        let handles: Vec<_> = ids
            .iter()
            .map(|id| {
                let (manager, slug, id) = (Arc::clone(&manager), slug.clone(), id.clone());
                std::thread::spawn(move || manager.add_mod_to_profile(&slug, &id).unwrap())
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }

        assert_eq!(manager.plan(&slug).unwrap().mods.len(), 16);
    }

    // --- library ---

    #[test]
    fn create_mod_copies_the_files_and_applies_the_rules() {
        let env = Env::new();
        let source = env.download("pack", &["a.txt", "dir/b.txt"]);
        let mut seen = Vec::new();

        let id = env
            .manager
            .create_mod(
                "Cool Pack",
                Some(vec![rule("a.txt", "a.txt")]),
                &[source],
                Placement::Contents,
                |p| seen.push(p.files_done),
            )
            .unwrap();

        let mods = env.manager.list_mods().unwrap();
        assert_eq!(
            (mods[0].id.as_str(), mods[0].name.as_str()),
            (id.as_str(), "Cool Pack")
        );
        assert_eq!(mods[0].files.as_ref().unwrap().len(), 1);
        let files = env.manager.list_mod_files(&id, "").unwrap();
        let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["dir", "a.txt"]);
        assert_eq!(seen, [1, 2]);
    }

    #[test]
    fn a_failed_create_mod_leaves_no_trace() {
        let env = Env::new();
        let source = env.download("pack", &["a.txt"]);
        std::os::unix::fs::symlink(source.join("a.txt"), source.join("link")).unwrap();

        let err = env
            .manager
            .create_mod("Broken", None, &[source], Placement::Contents, |_| {})
            .unwrap_err();

        assert!(err.to_string().contains("symbolic links"), "{err}");
        assert!(env.manager.list_mods().unwrap().is_empty());
        assert!(!env.manager.config().staging_dir().join("Broken").exists());
        // the name is free again
        env.create_mod("Broken", &["f"], None);
    }

    #[test]
    fn invalid_mod_names_are_refused_before_anything_is_copied() {
        let env = Env::new();
        let source = env.download("pack", &["a.txt"]);

        let err = env
            .manager
            .create_mod("a/b", None, &[source], Placement::Contents, |_| {})
            .unwrap_err();

        assert!(err.to_string().contains("cannot contain '/'"), "{err}");
        assert!(env.manager.list_mods().unwrap().is_empty());
    }

    #[test]
    fn importing_more_files_into_an_existing_mod_previews_conflicts_first() {
        let env = Env::new();
        let id = env.create_mod("M", &["a.txt"], None);
        let more = env.download("more", &["a.txt", "b.txt"]);

        let preview = env
            .manager
            .preview_import(&id, std::slice::from_ref(&more), Placement::Contents)
            .unwrap();
        assert_eq!(preview.conflicts, ["a.txt"]);
        assert!(
            env.manager
                .import_into_mod(
                    &id,
                    std::slice::from_ref(&more),
                    Placement::Contents,
                    ConflictPolicy::Fail,
                    |_| {}
                )
                .is_err()
        );

        let report = env
            .manager
            .import_into_mod(
                &id,
                &[more],
                Placement::Contents,
                ConflictPolicy::Overwrite,
                |_| {},
            )
            .unwrap();
        assert_eq!(report.overwritten, ["a.txt"]);
        assert!(report.left_out.is_empty(), "a modloader mod deploys it all");
    }

    #[test]
    fn the_library_and_imports_say_what_custom_rules_leave_out() {
        let env = Env::new();
        let id = env.create_mod(
            "M",
            &["M.asi", "readme.txt"],
            Some(vec![rule("M.asi", "./")]),
        );
        let paths =
            |items: &[LeftOutItem]| items.iter().map(|i| i.path.clone()).collect::<Vec<_>>();
        let listed = env.manager.list_mods().unwrap();
        assert_eq!(paths(&listed[0].left_out), ["readme.txt"]);

        // Only what the import newly leaves out is reported.
        let more = env.download("more", &["New.asi", "M.asi"]);
        let report = env
            .manager
            .import_into_mod(
                &id,
                &[more],
                Placement::Contents,
                ConflictPolicy::Overwrite,
                |_| {},
            )
            .unwrap();
        assert_eq!(paths(&report.left_out), ["New.asi"]);
        let listed = env.manager.list_mods().unwrap();
        assert_eq!(paths(&listed[0].left_out), ["New.asi", "readme.txt"]);

        // Rules being edited are checked before they are saved.
        let left = env
            .manager
            .left_out_of_mod(&id, Some(&[rule("M.asi", "./"), rule("New.asi", "./")]))
            .unwrap();
        assert_eq!(paths(&left), ["readme.txt"]);
        let source = env.download("Other", &["x.asi", "notes.txt"]);
        let left = env
            .manager
            .left_out_of_sources(&[source], Placement::Contents, Some(&[rule("x.asi", "./")]))
            .unwrap();
        assert_eq!(paths(&left), ["notes.txt"]);
    }

    #[test]
    fn deleting_a_mod_reports_and_updates_the_profiles_that_used_it() {
        let env = Env::new();
        let a = env.create_mod("A", &["f"], None);
        let p = env.manager.create_profile("P").unwrap().slug;
        env.manager.add_mod_to_profile(&p, &a).unwrap();
        assert_eq!(env.manager.profiles_using_mod(&a).unwrap().len(), 1);

        let affected = env.manager.delete_mod(&a).unwrap();

        assert_eq!(affected[0].slug, p);
        assert!(env.manager.plan(&p).unwrap().mods.is_empty());
        assert!(env.manager.list_mods().unwrap().is_empty());
    }

    // --- deploying ---

    #[test]
    fn deploy_flow_plan_deploy_rename_redeploy_clean() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        let cars = env.create_mod("Old Name", &["car.dff"], None);
        m.add_mod_to_profile(&p, &cars).unwrap();

        let plan = m.plan(&p).unwrap();
        assert!(plan.can_deploy);
        assert_eq!(plan.state, DeployState::NotDeployed);
        assert!(m.deployed().unwrap().is_none());

        m.deploy(&p).unwrap();
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
        assert!(env.game("modloader/Old Name/car.dff").is_symlink());
        let deployed = m.deployed().unwrap().unwrap();
        assert_eq!(
            (deployed.slug.as_str(), deployed.name.as_deref()),
            (p.as_str(), Some("P"))
        );

        m.rename_mod(&cars, "New Name").unwrap();
        assert!(matches!(
            m.plan(&p).unwrap().state,
            DeployState::OutOfDate(_)
        ));
        m.deploy(&p).unwrap();
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
        assert!(env.game("modloader/New Name/car.dff").is_symlink());
        assert!(!env.game("modloader/Old Name").exists());

        m.clean().unwrap();
        assert!(!env.game("modloader").exists());
        assert!(m.deployed().unwrap().is_none());
    }

    #[test]
    fn deploying_a_profile_with_problems_is_refused_and_changes_nothing() {
        let env = Env::new();
        let (p, _) = env.profile_with_modloader("P");
        let gone = env.create_mod("Gone", &["f"], None);
        env.manager.add_mod_to_profile(&p, &gone).unwrap();
        fs::remove_dir_all(env.manager.config().staging_dir().join("Gone")).unwrap();

        let err = env.manager.deploy(&p).unwrap_err();

        assert!(err.to_string().contains("Gone"), "{err}");
        assert!(!env.manager.plan(&p).unwrap().can_deploy);
        assert!(env.manager.deployed().unwrap().is_none());
        assert!(!env.game("modloader").exists());
    }

    #[test]
    fn the_deployed_profile_is_deleted_only_once_removed_with_what_it_kept() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        fs::write(env.game("modloader/modloader.log"), "log").unwrap();

        let err = m.delete_profile(&p).unwrap_err();

        assert!(err.to_string().contains("remove it from the game"), "{err}");
        assert!(env.game("modloader.asi").is_symlink(), "still deployed");
        let kept = m.clean().unwrap().unwrap();
        assert_eq!(
            (kept.name.as_deref(), kept.kept.as_slice()),
            (
                Some("P"),
                ["modloader/modloader.log".to_string()].as_slice()
            )
        );
        let kept_dir = m.config().profiles_dir().join(&p);
        assert!(kept_dir.join("game/modloader/modloader.log").is_file());
        m.delete_profile(&p).unwrap();
        assert!(!kept_dir.exists());
        assert!(!env.game("modloader").exists());
    }

    #[test]
    fn a_duplicate_gets_the_files_the_profile_kept() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        fs::write(env.game("cleo.log"), "log").unwrap();
        m.clean().unwrap();

        let copy = m.duplicate_profile(&p, "Copy").unwrap().slug;
        let report = m.deploy(&copy).unwrap();

        assert_eq!(report.put_back, 1);
        assert_eq!(fs::read_to_string(env.game("cleo.log")).unwrap(), "log");
        assert_eq!(m.plan(&copy).unwrap().kept.files, 1);
    }

    #[test]
    fn a_duplicate_gets_the_profiles_game_saves_and_deleting_deletes_them() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        let saves = m.config().profiles_dir().join(&p).join("saves");
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join("GTASAsf1.b"), "save").unwrap();
        assert_eq!(m.profile_saves(&p).unwrap().slots.len(), 1);
        assert!(m.profile_saves("nope").is_err());

        let copy = m.duplicate_profile(&p, "Copy").unwrap().slug;
        assert_eq!(m.profile_saves(&copy).unwrap().slots.len(), 1);
        m.delete_profile(&p).unwrap();

        assert!(!saves.exists());
        assert_eq!(m.profile_saves(&copy).unwrap().slots.len(), 1);
    }

    #[test]
    fn deleting_a_deployed_mod_leaves_dangling_links_that_redeploying_clears() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        let cars = env.create_mod("Cars", &["car.dff"], None);
        m.add_mod_to_profile(&p, &cars).unwrap();
        m.deploy(&p).unwrap();

        m.delete_mod(&cars).unwrap();

        let DeployState::OutOfDate(drift) = m.plan(&p).unwrap().state else {
            panic!("expected out of date");
        };
        assert!(drift.stale.contains(&"modloader/Cars/car.dff".to_string()));
        m.deploy(&p).unwrap();
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
        assert!(env.game("modloader/Cars").symlink_metadata().is_err());
    }

    #[test]
    fn renaming_the_modloader_mod_while_deployed_leaves_nothing_behind() {
        let env = Env::new();
        let m = &env.manager;
        let (p, modloader) = env.profile_with_modloader("P");
        let cars = env.create_mod("Cars", &["car.dff"], None);
        m.add_mod_to_profile(&p, &cars).unwrap();
        m.deploy(&p).unwrap();

        m.rename_mod(&modloader, "Modloader 2").unwrap();
        m.remove_mod_from_profile(&p, &cars).unwrap();
        m.deploy(&p).unwrap();

        assert!(!env.game("modloader/Cars").exists(), "Cars is not loaded");
        let staging = m.config().staging_dir();
        assert!(!staging.join("Modloader 2/modloader/Cars").exists());
        let names: Vec<_> = m
            .list_mod_files(&modloader, "modloader")
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, [".data"], "the library holds only its own files");
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
    }

    #[test]
    fn a_broken_deploy_record_is_repaired_and_deploying_works_again() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        fs::write(env.game(".samml_receipt.json"), "garbage").unwrap();
        assert!(matches!(
            m.plan(&p).unwrap().state,
            DeployState::NeedsRepair { .. }
        ));
        assert!(m.deploy(&p).is_err());

        let report = m.repair().unwrap();

        assert_eq!(report.removed_links, ["modloader.asi", "modloader/.data/x"]);
        assert!(!env.game("modloader").exists());
        assert!(m.deployed().unwrap().is_none());
        m.deploy(&p).unwrap();
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
    }

    #[test]
    fn another_profile_deployed_is_reported_and_replaced_by_deploying() {
        let env = Env::new();
        let m = &env.manager;
        let (first, modloader) = env.profile_with_modloader("First");
        let second = m.create_profile("Second").unwrap().slug;
        m.add_mod_to_profile(&second, &modloader).unwrap();
        m.deploy(&first).unwrap();

        assert_eq!(
            m.plan(&second).unwrap().state,
            DeployState::OtherProfile {
                slug: Some(first.clone())
            }
        );
        m.deploy(&second).unwrap();
        assert_eq!(m.deployed().unwrap().unwrap().slug, second);
    }
}
