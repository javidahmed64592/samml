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
//! locked, and copying files into a mod (`import_into_mod`) and unpacking
//! a mod's archive to import (`unpack_archive`) are not either, so a long import
//! never freezes the rest of the app. Such a copy marks
//! its mod in the library before it starts and clears the mark when it
//! ends, so a copy the app was closed during is known on the next start (see
//! `library`); while it runs, the manager shows the mark as a copy under way.
//!
//! A manager works on one config for its whole life. To use other folders
//! the app opens a new one and retires the old with `hand_over`, which is
//! refused while switching would leave something behind: a profile in the
//! game (its links, backups and saves are found from GAME_DIR, and its
//! teardown writes into PROFILES_DIR), a game folder that needs repair, or
//! a copy into the library. Once retired, every change is refused, so an
//! action that started on the old folders can't finish there. Importing a
//! setup zip (`import_setup`) unpacks it into a new folder and hands over
//! to it the same way. Exporting one (`export_setup`) takes a deployed
//! profile out of the game first, so its saves and kept files go into the
//! zip, and deploys it again afterwards.
//!
//! Deleting or renaming things never touches the game directory: a deployed
//! profile that is deleted stays deployed (see `deployed`) until `clean` or
//! the next deploy, and a renamed or deleted mod shows up as an out-of-date
//! deployment in the plan.
//!
//! Players don't deploy by hand: `play` puts the profile in and starts the
//! game, and `watch`, on a thread of its own, takes it out (keeping what
//! was made while playing) once the game has started and closed. While
//! that game hasn't finished, the session says so (`play_status`), and
//! whatever needs the game closed is refused: playing again, changing the
//! folders, exporting, cleaning, repairing, deleting that profile. Editing
//! profiles and the library goes on; changes show the next time. On
//! start, `resume` takes out a profile left in by a SAMML that was closed
//! while the game ran, or watches the game if it still runs. `deploy` and
//! `clean` stay for the rest: `clean` takes mods out that a failed teardown
//! left in.

use crate::game::{Game, SteamGame};
use crate::{
    browse, config, deploy, import, left_out, library, plan, profile_mods, profiles, receipt,
    repair, resolve, saves, setup_zip, unzip, usage,
};
use anyhow::{Context, Result, bail};
use samml_manifest::{
    AppConfig, ConfigField, ConflictPolicy, DeployPlan, DeployReport, DeployState, DeployedInfo,
    FileEntry, FileRule, ImportPreview, ImportProgress, ImportReport, ImportSource, KeptReport,
    LeftOutItem, LibraryMod, Placement, PlayEnd, PlayFinished, PlayPhase, PlayStatus, Profile,
    ProfileInfo, ProfileSaves, RepairReport, SetupExport, SetupImport, TakenOut, UnfinishedCopy,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How often `watch` looks whether the game is running.
const POLL: Duration = Duration::from_secs(2);

/// How many looks in a row must find the game gone before its mods are
/// taken out, so a moment between Steam's wrapper and the game doesn't
/// count as closing.
const GONE_AFTER: u32 = 2;

/// The game Play started, if any, and how the last one ended.
#[derive(Debug, Default)]
struct Session {
    phase: PlayPhase,
    /// The profile in the game, unless `phase` is `Idle`.
    slug: Option<String>,
    finished: Option<PlayFinished>,
}

/// Every player action, for the desktop app. Actions that change the library, a
/// profile or the game directory take one lock, so two at once can't overwrite each
/// other.
pub struct Manager {
    config: AppConfig,
    /// Held while changing the library, a profile or the game directory.
    write_lock: Mutex<()>,
    /// How many copies into the library are running (they don't hold the lock).
    copies: AtomicUsize,
    /// The ids of the mods those copies go into, once per copy. Changed
    /// under the lock, together with the mod's mark in the library.
    copying_into: Mutex<Vec<String>>,
    /// Set by `hand_over`: from then on every change is refused.
    retired: AtomicBool,
    /// Starts the game and sees whether it runs.
    game: Arc<dyn Game>,
    /// How often `watch` looks at the game.
    poll: Duration,
    /// The game Play started. Changed with the lock held, except for
    /// `watch` noting that the game has started.
    session: Mutex<Session>,
}

/// Refuses a config to import a setup with, before anything is unpacked:
/// one with problems, or whose SAMML folder isn't missing or empty.
fn check_import_config(config: &AppConfig) -> Result<()> {
    let problems = config::check_config(config);
    if let Some(problem) = problems.first() {
        let what = match problem.field {
            ConfigField::GameDir => "the game folder".to_string(),
            ConfigField::SammlDir => config.samml_dir.display().to_string(),
        };
        bail!("{what} can't be used: {}", problem.message);
    }
    setup_zip::check_target(&config.samml_dir)
}

/// Counts a running copy for as long as it lives, and the mod it goes into.
struct Copying<'a> {
    manager: &'a Manager,
    into: Option<String>,
}

impl Copying<'_> {
    /// Notes that the copy goes into the mod `id`, so that the mod's mark
    /// reads as a copy under way. Call it under the lock that set the mark.
    fn goes_into(&mut self, id: &str) {
        self.manager.copying_into().push(id.to_string());
        self.into = Some(id.to_string());
    }
}

impl Drop for Copying<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.into.take() {
            let mut ids = self.manager.copying_into();
            if let Some(at) = ids.iter().position(|other| *other == id) {
                ids.remove(at);
            }
        }
        self.manager.copies.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Why changes are refused once the manager has handed over.
const RETIRED: &str = "SAMML has switched to other folders; try again";

impl Manager {
    /// Creates a manager for `config`, without checking it. [`Manager::open`] checks it.
    pub fn new(config: AppConfig) -> Self {
        Self::with_game(config, Arc::new(SteamGame), POLL)
    }

    /// Creates a manager for `config` that starts and watches `game`,
    /// looking at it every `poll`: [`Manager::new`] uses the game in Steam.
    pub fn with_game(config: AppConfig, game: Arc<dyn Game>, poll: Duration) -> Self {
        Manager {
            config,
            write_lock: Mutex::new(()),
            copies: AtomicUsize::new(0),
            copying_into: Mutex::new(Vec::new()),
            retired: AtomicBool::new(false),
            game,
            poll,
            session: Mutex::new(Session::default()),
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
            bail!("the folders aren't usable: {}", messages.join("; "));
        }
        config::ensure_dirs(&config)?;
        // Nothing can be importing from the archives unpacked in an earlier
        // run; failing to remove them only leaves them.
        let _ = unzip::clear(&config.samml_dir);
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
        Ok(Copying {
            manager: self,
            into: None,
        })
    }

    /// The ids of the mods being copied into right now.
    fn copying_into(&self) -> MutexGuard<'_, Vec<String>> {
        self.copying_into
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The problem to show for the mod `id`: a copy under way, rather than
    /// one that didn't finish, if its files are being copied in now.
    fn while_copying(&self, id: &str, problem: &mut Option<String>) -> bool {
        let copying = self.copying_into().iter().any(|other| other == id);
        if copying && problem.as_deref() == Some(library::NOT_FINISHED) {
            *problem = Some(library::STILL_COPYING.to_string());
        }
        copying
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
        if let Some(playing) = self.playing_text()? {
            return Ok(Some(format!(
                "{playing} Change the folders once you have closed the game."
            )));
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
            "{which} still in the game. Take its mods out on its page before changing the \
             folders, so that they, and what was made while playing, aren't left behind."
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

    // --- The whole setup --------------------------------------------------

    /// Writes the whole setup (the SAMML folder's mods and profiles) into a
    /// zip at `dest`, reporting each file to `progress`. A profile in the
    /// game is taken out first, so that its saves and what was made while
    /// playing go into the zip, and deployed again afterwards, even if the
    /// export failed; the report says so. Refused while a copy into the
    /// library runs or the game folder needs repair, and, before anything
    /// changes, if the profile in the game couldn't be deployed again.
    pub fn export_setup(
        &self,
        dest: &Path,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<SetupExport> {
        let _guard = self.lock()?;
        if self.copies.load(Ordering::SeqCst) > 0 {
            bail!("Files are being copied into the library. Export once they are in.");
        }
        if let Some(playing) = self.playing_text()? {
            bail!("{playing} Export once you have closed the game.");
        }
        if let Some(reason) = repair::needs_repair(&self.config) {
            bail!(
                "SAMML can't trust its record of what it put in the game folder: {reason}. \
                 Repair the game folder before exporting."
            );
        }
        let samml_dir = &self.config.samml_dir;
        setup_zip::check_destination(samml_dir, dest)?;
        let Some(slug) = deploy::deployed_profile(&self.config)? else {
            return setup_zip::export(samml_dir, dest, progress);
        };

        let profile = self
            .load_profile(&slug)
            .context("reading the profile in the game")?;
        let name = profile.name.clone();
        if !plan::plan_deploy(&self.config, &slug, &profile)?.can_deploy {
            bail!(
                "The mods of \u{201c}{name}\u{201d} are still in the game. Exporting takes \
                 them out, so that its saves go into the zip, and puts them back, but they \
                 couldn't go back now: some of its mods have problems. Fix them, or take the \
                 mods out on its page, then export."
            );
        }
        deploy::clean(&self.config).context("taking the profile out of the game")?;
        let exported = setup_zip::export(samml_dir, dest, progress);
        let put_back = resolve::resolve_profile(&self.config.staging_dir(), &profile)
            .and_then(|mods| deploy::deploy(&self.config, &slug, &mods));
        match (exported, put_back) {
            (Ok(mut report), put_back) => {
                report.taken_out = Some(TakenOut {
                    name,
                    put_back_error: put_back.err().map(|e| format!("{e:#}")),
                });
                Ok(report)
            }
            (Err(error), Ok(_)) => Err(error),
            (Err(error), Err(put_back)) => bail!(
                "{error:#}. \u{201c}{name}\u{201d} was taken out of the game for the export and \
                 couldn't be put back: {put_back:#}"
            ),
        }
    }

    /// Unpacks the setup zip at `zip` into `target`, a new or empty folder,
    /// reporting each file to `progress`, and switches to it: `switch` gets
    /// the config that uses it (with the same game folder), and puts a
    /// manager for it in place, as for `hand_over`. This manager is then
    /// retired, and its SAMML folder is left as it was. Refused, before
    /// anything is unpacked, for the reasons [`Manager::why_folders_cant_change`]
    /// gives, or if the folder can't be used.
    pub fn import_setup(
        &self,
        zip: &Path,
        target: &Path,
        progress: impl FnMut(&ImportProgress),
        switch: impl FnOnce(AppConfig) -> Result<()>,
    ) -> Result<SetupImport> {
        let config = AppConfig {
            samml_dir: target.to_path_buf(),
            ..self.config.clone()
        };
        if target == self.config.samml_dir {
            bail!(
                "{} is the SAMML folder in use; choose an empty folder for the imported setup",
                target.display()
            );
        }
        if target.starts_with(&self.config.samml_dir) {
            bail!(
                "{} is inside the SAMML folder in use ({}); choose a folder outside it",
                target.display(),
                self.config.samml_dir.display()
            );
        }
        check_import_config(&config)?;
        let mut report = None;
        self.hand_over(|| {
            let unpacked = setup_zip::unpack(zip, target, progress)?;
            if let Err(error) = switch(config) {
                let _ = setup_zip::remove_unpacked(target);
                return Err(error);
            }
            report = Some(SetupImport {
                samml_dir: target.to_path_buf(),
                previous_samml_dir: Some(self.config.samml_dir.clone()),
                mods: unpacked.mods,
                profiles: unpacked.profiles,
            });
            Ok(())
        })?;
        report.context("the setup wasn't imported")
    }

    /// Sets SAMML up from a setup zip, for the first-run screen, where there
    /// is no manager yet: unpacks the zip at `zip` into `config`'s SAMML
    /// folder (which must be missing or empty), reporting each file to
    /// `progress`, then gives `install` a manager for `config` (which saves
    /// the config and keeps the manager). If `install` fails, what was
    /// unpacked is removed again. Refused, before anything is unpacked, if
    /// the config has problems or the folder isn't empty.
    pub fn import_first(
        config: AppConfig,
        zip: &Path,
        progress: impl FnMut(&ImportProgress),
        install: impl FnOnce(Manager) -> Result<()>,
    ) -> Result<SetupImport> {
        check_import_config(&config)?;
        let target = config.samml_dir.clone();
        let unpacked = setup_zip::unpack(zip, &target, progress)?;
        let installed = Self::checked(config).and_then(install);
        if let Err(error) = installed {
            let _ = setup_zip::remove_unpacked(&target);
            return Err(error);
        }
        Ok(SetupImport {
            samml_dir: target,
            previous_samml_dir: None,
            mods: unpacked.mods,
            profiles: unpacked.profiles,
        })
    }

    // --- Profiles ---------------------------------------------------------

    /// Every profile's slug and name.
    pub fn list_profiles(&self) -> Result<Vec<ProfileInfo>> {
        profiles::list_profiles(&self.config.profiles_dir())
    }

    fn load_profile(&self, slug: &str) -> Result<Profile> {
        profiles::find_profile_by_slug(&self.config.profiles_dir(), slug)?
            .with_context(|| format!("profile “{slug}” not found"))
    }

    fn info_for(&self, slug: String) -> Result<ProfileInfo> {
        let profile = self.load_profile(&slug)?;
        Ok(profiles::info(slug, &profile))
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
            if self.session().phase != PlayPhase::Idle {
                bail!(
                    "You are playing with \u{201c}{name}\u{201d}; close the game before \
                     deleting it"
                );
            }
            bail!(
                "The mods of \u{201c}{name}\u{201d} are still in the game; take them out \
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
        for m in &mut mods {
            if self.while_copying(&m.id, &mut m.problem) {
                m.warning = None;
            }
        }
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
    /// `sources` into it. If the copy fails, the new mod is removed again;
    /// if the app is closed during it, the mod is left marked as not
    /// finished. Sources unpacked from archives are removed once the mod is
    /// in. Returns the new mod's id.
    pub fn create_mod(
        &self,
        name: &str,
        files: Option<Vec<FileRule>>,
        sources: &[PathBuf],
        placement: Placement,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<String> {
        let staging = self.config.staging_dir();
        let mut copying = self.start_copy()?;
        let id = {
            let _guard = self.lock()?;
            let (id, _) = library::add_mod(&staging, name, files)?;
            copying.goes_into(&id);
            id
        };
        let imported = import::import_into_mod(
            &staging,
            &id,
            sources,
            placement,
            ConflictPolicy::Fail,
            progress,
        );
        // A copy holds off `hand_over`, so the lock can't be refused here.
        let _guard = self.lock()?;
        let finished =
            imported.and_then(|_| library::clear_unfinished(&staging, &id, UnfinishedCopy::NewMod));
        if let Err(err) = finished {
            let _ = library::delete_mod(&staging, &id);
            return Err(err);
        }
        self.discard_unpacked(sources);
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

    /// Dismisses the warning that adding files to the mod didn't finish, for
    /// a mod the player has found to work, and removes the temporary files
    /// that stopped copy left in its folder.
    pub fn dismiss_mod_warning(&self, id: &str) -> Result<()> {
        let staging = self.config.staging_dir();
        let _guard = self.lock()?;
        import::remove_leftover_temps(&staging, id)?;
        library::clear_unfinished(&staging, id, UnfinishedCopy::AddedFiles)
    }

    /// Deletes the mod's files and removes it from every profile that uses
    /// it, returning those profiles.
    pub fn delete_mod(&self, id: &str) -> Result<Vec<ProfileInfo>> {
        let _guard = self.lock()?;
        usage::delete_mod_everywhere(&self.config, id)
    }

    /// The mods whose folder a mod with a missing folder can be relinked
    /// to: usable ones that no profile uses. Listing registers new folders,
    /// so it takes the lock, like `list_mods`.
    pub fn relink_choices(&self) -> Result<Vec<LibraryMod>> {
        let _guard = self.lock()?;
        usage::relink_choices(&self.config)
    }

    /// Relinks the mod `id`, whose folder is missing (renamed by hand), to
    /// the folder of the mod `folder_id`: the mod keeps its id and rules and
    /// takes that folder's name, and the entry `folder_id` is removed, with
    /// any profile using it switched to `id`. Refused while files are being
    /// copied into either.
    pub fn relink_mod(&self, id: &str, folder_id: &str) -> Result<()> {
        let _guard = self.lock()?;
        if self
            .copying_into()
            .iter()
            .any(|other| other == id || other == folder_id)
        {
            bail!("files are being copied into the mod; try again once that has finished");
        }
        usage::relink_mod_everywhere(&self.config, id, folder_id).map(|_| ())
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

    /// Unpacks the mod's archive (a zip, `.7z` or `.rar`) at `archive`, to
    /// import from like a folder: its one folder, if everything in it is in
    /// one, or else a folder named after the archive that holds what it
    /// does. Errors are worded to follow the archive's name ("it isn't a zip
    /// that can be read", "it isn't an archive that can be read"). Not locked, since it changes nothing the player
    /// owns. What it unpacked is removed once a mod has been made from it
    /// (or files added from it), by `discard_unpacked`, or when the app next
    /// starts.
    pub fn unpack_archive(
        &self,
        archive: &Path,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<ImportSource> {
        let samml_dir = &self.config.samml_dir;
        let folder = unzip::unpack_mod(samml_dir, archive, progress)?;
        match import::describe_sources(std::slice::from_ref(&folder)) {
            Ok(mut described) if described.len() == 1 => {
                let mut source = described.remove(0);
                source.from_archive = Some(archive.to_path_buf());
                Ok(source)
            }
            other => {
                let _ = unzip::discard(samml_dir, &folder);
                other?;
                bail!("it gave nothing to import")
            }
        }
    }

    /// Removes what was unpacked from archives for those of `sources` that are
    /// such folders, when they are no longer wanted. Others are left alone.
    /// Failing to remove one only leaves it until the app next starts.
    pub fn discard_unpacked(&self, sources: &[PathBuf]) {
        for source in sources {
            let _ = unzip::discard(&self.config.samml_dir, source);
        }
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
    /// does not block other actions. The mod is marked while the files are
    /// copied, so that if the app is closed during the copy, the mod is
    /// shown with a warning. A copy that finishes clears that warning, and
    /// any left by an earlier one, with the temporary files it left, and
    /// removes the sources unpacked from archives.
    pub fn import_into_mod(
        &self,
        id: &str,
        sources: &[PathBuf],
        placement: Placement,
        policy: ConflictPolicy,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<ImportReport> {
        let staging = self.config.staging_dir();
        let mut copying = self.start_copy()?;
        let left_out_now = || -> Result<Vec<LeftOutItem>> {
            let library = library::load_library(&staging)?;
            let settings = library::entry(&library, id)?;
            left_out::of_mod(&staging, &settings.name, settings.files.as_deref())
        };
        let before = left_out_now()?;
        let marked = {
            let _guard = self.lock()?;
            let marked = library::mark_adding_files(&staging, id)?;
            copying.goes_into(id);
            marked
        };
        let imported = import::import_into_mod(&staging, id, sources, placement, policy, progress);
        {
            // A copy holds off `hand_over`, so the lock can't be refused here.
            let _guard = self.lock()?;
            // The copy has ended: the files are in, or the player is told
            // why not. A failed one leaves an earlier copy's warning as it
            // was, and failing to clear the mark only leaves a warning.
            let finished = imported.is_ok() && import::remove_leftover_temps(&staging, id).is_ok();
            if finished || marked {
                let _ = library::clear_unfinished(&staging, id, UnfinishedCopy::AddedFiles);
            }
        }
        let mut report = imported?;
        self.discard_unpacked(sources);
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
        let mut plan = plan::plan_deploy(&self.config, slug, &profile)?;
        for m in &mut plan.mods {
            self.while_copying(&m.id, &mut m.problem);
        }
        Ok(plan)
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
        if let Some(playing) = self.playing_text()? {
            bail!("{playing} The mods come out when you close the game.");
        }
        deploy::clean(&self.config)
    }

    /// Puts the game directory back without trusting the deploy record, for
    /// when the plan's state is `NeedsRepair` (see `repair`).
    pub fn repair(&self) -> Result<RepairReport> {
        let _guard = self.lock()?;
        if let Some(playing) = self.playing_text()? {
            bail!("{playing} Repair once you have closed the game.");
        }
        repair::repair(&self.config)
    }

    /// The profile deployed right now, if any.
    pub fn deployed(&self) -> Result<Option<DeployedInfo>> {
        let Some(slug) = deploy::deployed_profile(&self.config)? else {
            return Ok(None);
        };
        Ok(Some(self.info_of_slug(slug)))
    }

    // --- Playing ----------------------------------------------------------

    /// Puts the profile in the game, unless it is already in as it is, and
    /// starts the game through Steam; [`Manager::watch`] then takes the
    /// mods out once the game has started and closed. Refused while a game
    /// started by Play hasn't finished, while the game runs without one
    /// (its mods couldn't go in), and while files are copied into the
    /// library. If Steam can't be asked, the mods are taken out again.
    pub fn play(&self, slug: &str) -> Result<()> {
        let _guard = self.lock()?;
        if let Some(playing) = self.playing_text()? {
            bail!("{playing} Close the game before playing again.");
        }
        if self.copies.load(Ordering::SeqCst) > 0 {
            bail!("Files are being copied into the library. Play once they are in.");
        }
        if self.game.is_running() {
            bail!("GTA: San Andreas is already running. Close it, then press Play.");
        }
        let profile = self.load_profile(slug)?;
        let plan = plan::plan_deploy(&self.config, slug, &profile)?;
        if plan.state != DeployState::UpToDate {
            let mods = resolve::resolve_profile(&self.config.staging_dir(), &profile)?;
            deploy::deploy(&self.config, slug, &mods)?;
        }
        if let Err(error) = self.game.launch(&self.config) {
            return match deploy::clean(&self.config) {
                Ok(_) => Err(error.context("starting the game")),
                Err(clean) => Err(error.context(format!(
                    "starting the game (and taking the mods out again: {clean:#})"
                ))),
            };
        }
        let mut session = self.session();
        session.phase = PlayPhase::Starting;
        session.slug = Some(slug.to_string());
        session.finished = None;
        Ok(())
    }

    /// Takes the mods out while the game Play started is still starting,
    /// such as when Steam shows an error instead. Refused once the game
    /// runs: then they come out when it closes.
    pub fn cancel_play(&self) -> Result<()> {
        let _guard = self.lock()?;
        // Read first: the session's lock must not be held while finishing.
        let phase = self.session().phase;
        match phase {
            PlayPhase::Idle => return Ok(()),
            PlayPhase::Playing => {
                bail!("The game has started. Its mods come out when you close it.")
            }
            PlayPhase::Starting => {}
        }
        self.finish_locked(PlayEnd::Cancelled);
        Ok(())
    }

    /// Picks up a profile left in the game, for when SAMML starts: if the
    /// game still runs, as playing it (returning true: run
    /// [`Manager::watch`] next); if not, SAMML was closed while it ran, so
    /// its mods are taken out now. Does nothing while the game folder needs
    /// repair.
    pub fn resume(&self) -> bool {
        let Ok(_guard) = self.lock() else {
            return false;
        };
        if self.session().phase != PlayPhase::Idle || repair::needs_repair(&self.config).is_some() {
            return false;
        }
        let Ok(Some(slug)) = deploy::deployed_profile(&self.config) else {
            return false;
        };
        let running = self.game.is_running();
        {
            let mut session = self.session();
            session.slug = Some(slug);
            session.phase = PlayPhase::Playing;
        }
        if running {
            return true;
        }
        self.finish_locked(PlayEnd::FoundOnStart);
        false
    }

    /// Waits for the game Play started (or [`Manager::resume`] found) to
    /// start and then to close, and takes its mods out, keeping what was
    /// made while playing. Returns once there is no such game, so run it on
    /// a thread of its own. Waits as long as the game takes to start;
    /// [`Manager::cancel_play`] stops that.
    pub fn watch(&self) {
        let mut gone = 0;
        loop {
            std::thread::sleep(self.poll);
            let running = self.game.is_running();
            let mut session = self.session();
            match session.phase {
                PlayPhase::Idle => return,
                PlayPhase::Starting if running => session.phase = PlayPhase::Playing,
                PlayPhase::Starting => {}
                PlayPhase::Playing if running => gone = 0,
                PlayPhase::Playing => {
                    gone += 1;
                    if gone >= GONE_AFTER {
                        drop(session);
                        let Ok(_guard) = self.lock() else {
                            return;
                        };
                        // Cancelling can't happen once it plays, so the
                        // session is still this one.
                        self.finish_locked(PlayEnd::Closed);
                        return;
                    }
                }
            }
        }
    }

    /// What playing is doing, the profile being played, and how the last
    /// game ended.
    pub fn play_status(&self) -> Result<PlayStatus> {
        let (phase, slug, finished) = {
            let session = self.session();
            (
                session.phase,
                session.slug.clone(),
                session.finished.clone(),
            )
        };
        let profile = match (phase, slug) {
            (PlayPhase::Idle, _) | (_, None) => None,
            (_, Some(slug)) => Some(self.info_of_slug(slug)),
        };
        Ok(PlayStatus {
            phase,
            profile,
            finished,
        })
    }

    /// Takes the played profile's mods out and notes how the game ended.
    /// Call it with the lock held.
    fn finish_locked(&self, how: PlayEnd) {
        let slug = self.session().slug.clone().unwrap_or_default();
        let result = deploy::clean(&self.config);
        let name = self.info_of_slug(slug.clone()).name;
        let (kept, error) = match result {
            Ok(kept) => (kept, None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let mut session = self.session();
        session.phase = PlayPhase::Idle;
        session.slug = None;
        session.finished = Some(PlayFinished {
            slug,
            name,
            how,
            kept,
            error,
        });
    }

    /// "You are playing with “Default”." while a game Play started hasn't
    /// finished, or `None`.
    fn playing_text(&self) -> Result<Option<String>> {
        let status = self.play_status()?;
        let name = status.profile.and_then(|p| p.name);
        Ok(match (status.phase, name) {
            (PlayPhase::Idle, _) => None,
            (PlayPhase::Starting, Some(name)) => Some(format!(
                "GTA: San Andreas is starting with \u{201c}{name}\u{201d}."
            )),
            (PlayPhase::Starting, None) => Some("GTA: San Andreas is starting.".into()),
            (PlayPhase::Playing, Some(name)) => {
                Some(format!("You are playing with \u{201c}{name}\u{201d}."))
            }
            (PlayPhase::Playing, None) => Some("You are playing GTA: San Andreas.".into()),
        })
    }

    /// The profile `slug` with its name, or none if it has been deleted.
    fn info_of_slug(&self, slug: String) -> DeployedInfo {
        let name = profiles::find_profile_by_slug(&self.config.profiles_dir(), &slug)
            .ok()
            .flatten()
            .map(|p| p.name);
        DeployedInfo { slug, name }
    }

    /// The session, even if a thread panicked holding it.
    fn session(&self) -> MutexGuard<'_, Session> {
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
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
            err.contains("config.json: the folders aren't usable"),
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
            reason.contains("\u{201c}Vanilla Plus\u{201d} is still in the game"),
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

    // --- the whole setup ---

    impl Env {
        fn out(&self, name: &str) -> PathBuf {
            let dir = self.root.path().join("out");
            fs::create_dir_all(&dir).unwrap();
            dir.join(name)
        }
    }

    #[test]
    fn exporting_with_nothing_in_the_game_takes_nothing_out() {
        let env = Env::new();
        let m = &env.manager;
        env.profile_with_modloader("P");

        let report = m.export_setup(&env.out("setup.zip"), |_| {}).unwrap();

        assert_eq!(report.taken_out, None);
        assert_eq!(
            report.files, 4,
            "two mod files, the library and the profile"
        );
        assert!(env.out("setup.zip").is_file());
    }

    #[test]
    fn exporting_takes_the_profile_out_of_the_game_and_puts_it_back() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Vanilla Plus");
        m.deploy(&p).unwrap();
        fs::write(env.game("modloader/modloader.log"), "played").unwrap();

        let report = m.export_setup(&env.out("setup.zip"), |_| {}).unwrap();

        assert_eq!(
            report.taken_out,
            Some(TakenOut {
                name: "Vanilla Plus".into(),
                put_back_error: None
            })
        );
        assert_eq!(m.deployed().unwrap().unwrap().slug, p);
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
        assert!(env.game("modloader.asi").is_symlink());
        assert_eq!(
            fs::read_to_string(env.game("modloader/modloader.log")).unwrap(),
            "played",
            "what was made while playing is back in the game"
        );
        let restored = env.root.path().join("restored");
        setup_zip::unpack(&env.out("setup.zip"), &restored, |_| {}).unwrap();
        assert_eq!(
            fs::read_to_string(
                restored
                    .join("profiles")
                    .join(&p)
                    .join("game/modloader/modloader.log")
            )
            .unwrap(),
            "played",
            "and in the zip"
        );
    }

    #[test]
    fn exporting_is_refused_without_changes_if_the_profile_couldnt_go_back() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        fs::remove_dir_all(m.config().staging_dir().join("Modloader")).unwrap();

        let err = m.export_setup(&env.out("setup.zip"), |_| {}).unwrap_err();

        assert!(err.to_string().contains("couldn't go back now"), "{err}");
        assert_eq!(m.deployed().unwrap().unwrap().slug, p, "still in the game");
        assert!(env.game("modloader.asi").is_symlink());
        assert!(!env.out("setup.zip").exists());
    }

    #[test]
    fn exporting_is_refused_while_the_game_folder_needs_repair() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        fs::write(env.game(".samml_receipt.json"), "garbage").unwrap();

        let err = m.export_setup(&env.out("setup.zip"), |_| {}).unwrap_err();

        assert!(err.to_string().contains("Repair the game folder"), "{err}");
        assert!(!env.out("setup.zip").exists());
    }

    #[test]
    fn a_failed_export_still_puts_the_profile_back() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.deploy(&p).unwrap();
        // A folder where the zip goes: refused before anything changes.
        fs::create_dir_all(env.out("setup.zip")).unwrap();
        assert!(m.export_setup(&env.out("setup.zip"), |_| {}).is_err());
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);

        // A file that can't be read: fails part-way, after taking it out.
        let unreadable = m.config().staging_dir().join("Modloader/modloader.asi");
        fs::set_permissions(
            &unreadable,
            std::os::unix::fs::PermissionsExt::from_mode(0o000),
        )
        .unwrap();
        if fs::File::open(&unreadable).is_ok() {
            return; // Running as root: every file can be read.
        }
        let err = m.export_setup(&env.out("other.zip"), |_| {}).unwrap_err();

        assert!(format!("{err:#}").contains("modloader.asi"), "{err:#}");
        assert_eq!(m.deployed().unwrap().unwrap().slug, p);
        assert_eq!(m.plan(&p).unwrap().state, DeployState::UpToDate);
        assert!(!env.out("other.zip").exists());
    }

    #[test]
    fn importing_a_setup_unpacks_it_into_a_new_folder_and_switches_to_it() {
        let env = Env::new();
        let m = &env.manager;
        env.profile_with_modloader("P");
        m.export_setup(&env.out("setup.zip"), |_| {}).unwrap();
        let target = env.root.path().join("restored");
        let mut switched_to = None;

        let report = m
            .import_setup(
                &env.out("setup.zip"),
                &target,
                |_| {},
                |config| {
                    switched_to = Some(config);
                    Ok(())
                },
            )
            .unwrap();

        assert_eq!(report.samml_dir, target);
        assert_eq!(
            report.previous_samml_dir,
            Some(m.config().samml_dir.clone())
        );
        assert_eq!((report.mods, report.profiles), (1, 1));
        let config = switched_to.unwrap();
        assert_eq!(config.samml_dir, target);
        assert_eq!(config.game_dir, m.config().game_dir);
        let next = Manager::checked(config).unwrap();
        assert_eq!(next.list_profiles().unwrap()[0].name, "P");
        assert_eq!(next.list_mods().unwrap()[0].name, "Modloader");
        assert!(
            m.create_profile("Late").is_err(),
            "the old manager is retired"
        );
        assert_eq!(
            m.list_profiles().unwrap().len(),
            1,
            "the old folder is as it was"
        );
    }

    #[test]
    fn the_first_setup_can_come_from_a_zip() {
        let env = Env::new();
        env.profile_with_modloader("P");
        env.manager
            .export_setup(&env.out("setup.zip"), |_| {})
            .unwrap();
        let config = AppConfig {
            samml_dir: env.root.path().join("new computer"),
            ..env.manager.config().clone()
        };
        let mut installed = None;

        let report = Manager::import_first(
            config.clone(),
            &env.out("setup.zip"),
            |_| {},
            |m| {
                installed = Some(m);
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(report.samml_dir, config.samml_dir);
        assert_eq!(report.previous_samml_dir, None);
        assert_eq!((report.mods, report.profiles), (1, 1));
        let installed = installed.unwrap();
        assert_eq!(installed.config(), &config);
        assert_eq!(installed.list_profiles().unwrap()[0].name, "P");
    }

    #[test]
    fn a_first_setup_from_a_zip_is_refused_before_unpacking_if_the_folders_have_problems() {
        let env = Env::new();
        env.manager
            .export_setup(&env.out("setup.zip"), |_| {})
            .unwrap();
        let no_game = AppConfig {
            game_dir: env.root.path().join("nowhere"),
            samml_dir: env.root.path().join("new"),
            steam_app_id: None,
        };
        let not_empty = AppConfig {
            samml_dir: env.manager.config().samml_dir.clone(),
            ..env.manager.config().clone()
        };

        for (config, says) in [
            (no_game, "the game folder can't be used"),
            (not_empty, "isn't empty"),
        ] {
            let err = Manager::import_first(
                config,
                &env.out("setup.zip"),
                |_| {},
                |_| panic!("not installed"),
            )
            .unwrap_err();
            assert!(err.to_string().contains(says), "{err}");
        }
        assert!(!env.root.path().join("new").exists());
    }

    #[test]
    fn a_first_setup_whose_install_fails_leaves_the_folder_empty() {
        let env = Env::new();
        env.manager
            .export_setup(&env.out("setup.zip"), |_| {})
            .unwrap();
        let config = AppConfig {
            samml_dir: env.root.path().join("new"),
            ..env.manager.config().clone()
        };

        let err = Manager::import_first(
            config,
            &env.out("setup.zip"),
            |_| {},
            |_| bail!("disk full"),
        )
        .unwrap_err();

        assert_eq!(err.to_string(), "disk full");
        assert_eq!(
            fs::read_dir(env.root.path().join("new")).unwrap().count(),
            0
        );
    }

    #[test]
    fn importing_is_refused_before_unpacking_while_a_profile_is_in_the_game() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        m.export_setup(&env.out("setup.zip"), |_| {}).unwrap();
        m.deploy(&p).unwrap();
        let target = env.root.path().join("restored");

        let err = m
            .import_setup(
                &env.out("setup.zip"),
                &target,
                |_| {},
                |_| panic!("not switched"),
            )
            .unwrap_err();

        assert!(err.to_string().contains("Take its mods out"), "{err}");
        assert!(!target.exists());
        m.create_profile("Still Working").unwrap();
    }

    #[test]
    fn importing_into_the_samml_folder_in_use_is_refused() {
        let env = Env::new();
        let m = &env.manager;
        m.export_setup(&env.out("setup.zip"), |_| {}).unwrap();
        let inside = m.config().samml_dir.join("restored");

        let err = m
            .import_setup(
                &env.out("setup.zip"),
                &inside,
                |_| {},
                |_| panic!("not switched"),
            )
            .unwrap_err();

        assert!(err.to_string().contains("inside the SAMML folder"), "{err}");
        assert!(!inside.exists());
        let same = m.config().samml_dir.clone();
        let err = m
            .import_setup(
                &env.out("setup.zip"),
                &same,
                |_| {},
                |_| panic!("not switched"),
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("is the SAMML folder in use"),
            "{err}"
        );
    }

    #[test]
    fn an_import_whose_switch_fails_leaves_nothing_and_the_manager_working() {
        let env = Env::new();
        let m = &env.manager;
        env.profile_with_modloader("P");
        m.export_setup(&env.out("setup.zip"), |_| {}).unwrap();
        let target = env.root.path().join("restored");
        fs::create_dir_all(&target).unwrap();

        let err = m
            .import_setup(
                &env.out("setup.zip"),
                &target,
                |_| {},
                |_| bail!("disk full"),
            )
            .unwrap_err();

        assert_eq!(err.to_string(), "disk full");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        m.create_profile("Still Working").unwrap();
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

    // --- copies the app was closed during ---

    /// A mod as `create_mod` leaves it when the app is closed mid-copy.
    fn half_added_mod(env: &Env, name: &str) -> String {
        let staging = env.manager.config().staging_dir();
        let (id, dir) = library::add_mod(&staging, name, None).unwrap();
        fs::write(dir.join("first.txt"), "copied").unwrap();
        fs::write(dir.join(".second.txt.samml_tmp"), "half").unwrap();
        id
    }

    #[test]
    fn a_new_mod_shows_it_is_being_copied_and_then_that_it_is_done() {
        let env = Env::new();
        let source = env.download("pack", &["a.txt", "b.txt"]);
        let mut seen = Vec::new();

        let id = env
            .manager
            .create_mod("New", None, &[source], Placement::Contents, |_| {
                let listed = env.manager.list_mods().unwrap();
                seen.push(listed[0].problem.clone());
            })
            .unwrap();

        let copying = Some(library::STILL_COPYING.to_string());
        assert_eq!(seen, [copying.clone(), copying]);
        let listed = env.manager.list_mods().unwrap();
        assert_eq!(
            (listed[0].id.as_str(), &listed[0].problem),
            (id.as_str(), &None)
        );
        let library = library::load_library(&env.manager.config().staging_dir()).unwrap();
        assert_eq!(library.mods[&id].unfinished, None);
    }

    #[test]
    fn a_new_mod_the_app_was_closed_while_copying_cant_be_deployed_until_deleted() {
        let env = Env::new();
        let (slug, _) = env.profile_with_modloader("P");
        let id = half_added_mod(&env, "Half");
        env.manager.add_mod_to_profile(&slug, &id).unwrap();

        let listed = env.manager.list_mods().unwrap();
        let half = listed.iter().find(|m| m.id == id).unwrap();
        assert_eq!(half.problem.as_deref(), Some(library::NOT_FINISHED));
        assert_eq!(half.warning, None);
        let plan = env.manager.plan(&slug).unwrap();
        assert!(!plan.can_deploy);
        let planned = plan.mods.iter().find(|m| m.id == id).unwrap();
        assert_eq!(planned.problem.as_deref(), Some(library::NOT_FINISHED));
        let err = env.manager.deploy(&slug).unwrap_err().to_string();
        assert!(err.contains("Half (adding it didn't finish"), "{err}");

        env.manager.delete_mod(&id).unwrap();
        assert!(env.manager.plan(&slug).unwrap().can_deploy);
        // The name is free to add it again.
        env.create_mod("Half", &["first.txt", "second.txt"], None);
    }

    #[test]
    fn adding_files_the_app_was_closed_during_warns_but_still_deploys() {
        let env = Env::new();
        let (slug, _) = env.profile_with_modloader("P");
        let id = env.create_mod("Cars", &["car.dff"], None);
        env.manager.add_mod_to_profile(&slug, &id).unwrap();
        let staging = env.manager.config().staging_dir();
        assert!(library::mark_adding_files(&staging, &id).unwrap());
        fs::write(staging.join("Cars/.big.txd.samml_tmp"), "half").unwrap();

        let listed = env.manager.list_mods().unwrap();
        let cars = listed.iter().find(|m| m.id == id).unwrap();
        assert_eq!(cars.problem, None);
        assert_eq!(cars.warning.as_deref(), Some(library::FILES_NOT_FINISHED));
        assert!(env.manager.plan(&slug).unwrap().can_deploy);

        // An Add files that fails leaves the warning.
        let clash = env.download("clash", &["car.dff"]);
        env.manager
            .import_into_mod(
                &id,
                &[clash],
                Placement::Contents,
                ConflictPolicy::Fail,
                |_| {},
            )
            .unwrap_err();
        let warning = |env: &Env| {
            let listed = env.manager.list_mods().unwrap();
            listed.into_iter().find(|m| m.id == id).unwrap().warning
        };
        assert!(warning(&env).is_some());

        // One that finishes clears it, and the temporary file.
        let more = env.download("more", &["big.txd"]);
        let mut seen = Vec::new();
        env.manager
            .import_into_mod(
                &id,
                &[more],
                Placement::Contents,
                ConflictPolicy::Fail,
                |_| {
                    seen.push(warning(&env));
                },
            )
            .unwrap();
        assert_eq!(seen, [None], "no warning while the copy runs");
        assert_eq!(warning(&env), None);
        assert!(!staging.join("Cars/.big.txd.samml_tmp").exists());
        assert!(staging.join("Cars/big.txd").exists());
    }

    #[test]
    fn the_player_can_dismiss_the_warning_about_files_not_all_added() {
        let env = Env::new();
        let id = env.create_mod("Cars", &["car.dff"], None);
        let staging = env.manager.config().staging_dir();
        library::mark_adding_files(&staging, &id).unwrap();
        fs::write(staging.join("Cars/.big.txd.samml_tmp"), "half").unwrap();

        env.manager.dismiss_mod_warning(&id).unwrap();

        assert_eq!(env.manager.list_mods().unwrap()[0].warning, None);
        assert!(!staging.join("Cars/.big.txd.samml_tmp").exists());
        assert!(staging.join("Cars/car.dff").exists());
    }

    #[test]
    fn a_failed_add_files_leaves_no_warning_behind() {
        let env = Env::new();
        let id = env.create_mod("Cars", &["car.dff"], None);
        let clash = env.download("clash", &["car.dff"]);

        env.manager
            .import_into_mod(
                &id,
                &[clash],
                Placement::Contents,
                ConflictPolicy::Fail,
                |_| {},
            )
            .unwrap_err();

        assert_eq!(env.manager.list_mods().unwrap()[0].warning, None);
    }

    #[test]
    fn invalid_mod_names_are_refused_before_anything_is_copied() {
        let env = Env::new();
        let source = env.download("pack", &["a.txt"]);

        let err = env
            .manager
            .create_mod("a/b", None, &[source], Placement::Contents, |_| {})
            .unwrap_err();

        assert!(err.to_string().contains("can't contain “/”"), "{err}");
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

    /// Writes a zip of `files` (each holding its own name) in downloads.
    fn download_zip(env: &Env, name: &str, files: &[&str]) -> PathBuf {
        use std::io::Write;
        let dir = env.root.path().join("downloads");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for file in files {
            zip.start_file(*file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(file.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn a_mod_is_added_from_a_zip_and_what_was_unpacked_is_then_removed() {
        let env = Env::new();
        let zip = download_zip(
            &env,
            "skygfx_v3.zip",
            &["SkyGfx/skygfx.asi", "SkyGfx/x/y.ini"],
        );
        let area = unzip::area(&env.manager.config().samml_dir);

        let source = env.manager.unpack_archive(&zip, |_| {}).unwrap();
        assert_eq!(
            (source.name.as_str(), source.is_dir, source.files),
            ("SkyGfx", true, 2)
        );
        assert_eq!(source.from_archive.as_deref(), Some(zip.as_path()));
        assert!(source.path.starts_with(&area));

        let id = env
            .manager
            .create_mod(
                "SkyGfx",
                None,
                std::slice::from_ref(&source.path),
                Placement::Contents,
                |_| {},
            )
            .unwrap();

        let staging = env.manager.config().staging_dir();
        let mod_dir = staging.join("SkyGfx");
        assert_eq!(
            fs::read_to_string(mod_dir.join("skygfx.asi")).unwrap(),
            "SkyGfx/skygfx.asi"
        );
        assert!(mod_dir.join("x/y.ini").is_file());
        assert!(env.manager.list_mods().unwrap().iter().any(|m| m.id == id));
        assert!(!source.path.exists(), "what was unpacked is removed");
        assert_eq!(fs::read_dir(&area).unwrap().count(), 0);
        assert!(zip.is_file(), "the zip itself is left");
    }

    #[test]
    fn mods_are_added_from_7zs_and_rars() {
        let env = Env::new();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/archives");
        let staging = env.manager.config().staging_dir();
        for (fixture, name) in [
            ("folder.7z", "Night Sky 7z"),
            ("folder.rar", "Night Sky rar"),
        ] {
            let archive = env.root.path().join("downloads").join(fixture);
            fs::create_dir_all(archive.parent().unwrap()).unwrap();
            fs::copy(fixtures.join(fixture), &archive).unwrap();

            let source = env.manager.unpack_archive(&archive, |_| {}).unwrap();
            assert_eq!(
                (source.name.as_str(), source.is_dir, source.files),
                ("Night Sky", true, 2),
                "{fixture}"
            );
            assert_eq!(source.from_archive.as_deref(), Some(archive.as_path()));
            let paths = std::slice::from_ref(&source.path);
            env.manager
                .create_mod(name, None, paths, Placement::Contents, |_| {})
                .unwrap();

            let mod_dir = staging.join(name);
            assert_eq!(
                fs::read_to_string(mod_dir.join("nightsky.asi")).unwrap(),
                "asi\n"
            );
            assert_eq!(
                fs::read_to_string(mod_dir.join("stars/stars.png")).unwrap(),
                "png\n"
            );
            assert!(!source.path.exists(), "what was unpacked is removed");
        }
    }

    #[test]
    fn an_archive_that_cannot_be_read_is_refused_in_words() {
        let env = Env::new();
        let archive = env.root.path().join("downloads/broken.7z");
        fs::create_dir_all(archive.parent().unwrap()).unwrap();
        fs::write(&archive, "not an archive").unwrap();

        let error = env.manager.unpack_archive(&archive, |_| {}).unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "it isn't an archive that can be read (unrecognized archive format)"
        );
    }

    #[test]
    fn what_was_unpacked_stays_while_adding_it_fails_so_it_can_be_tried_again() {
        let env = Env::new();
        env.create_mod("Taken", &["a.txt"], None);
        let zip = download_zip(&env, "mod.zip", &["a.txt", "b.txt"]);
        let source = env.manager.unpack_archive(&zip, |_| {}).unwrap();
        assert_eq!(source.name, "mod", "named after the zip");

        let paths = std::slice::from_ref(&source.path);
        assert!(
            env.manager
                .create_mod("Taken", None, paths, Placement::Contents, |_| {})
                .is_err()
        );
        assert!(source.path.is_dir());

        env.manager
            .create_mod("Free", None, paths, Placement::Contents, |_| {})
            .unwrap();
        assert!(!source.path.exists());
    }

    #[test]
    fn files_are_added_to_a_mod_from_a_zip() {
        let env = Env::new();
        let id = env.create_mod("M", &["a.txt"], None);
        let zip = download_zip(&env, "update.zip", &["a.txt", "b.txt"]);
        let source = env.manager.unpack_archive(&zip, |_| {}).unwrap();
        let paths = std::slice::from_ref(&source.path);

        let preview = env
            .manager
            .preview_import(&id, paths, Placement::Contents)
            .unwrap();
        assert_eq!(preview.conflicts, ["a.txt"]);
        let report = env
            .manager
            .import_into_mod(
                &id,
                paths,
                Placement::Contents,
                ConflictPolicy::Overwrite,
                |_| {},
            )
            .unwrap();

        assert_eq!(report.files_copied, 2);
        let mod_dir = env.manager.config().staging_dir().join("M");
        assert_eq!(fs::read_to_string(mod_dir.join("a.txt")).unwrap(), "a.txt");
        assert!(mod_dir.join("b.txt").is_file());
        assert!(!source.path.exists());
    }

    #[test]
    fn unpacked_zips_no_longer_wanted_are_removed_and_leftovers_go_at_the_next_start() {
        let env = Env::new();
        let zip = download_zip(&env, "mod.zip", &["Mod/a.txt"]);
        let dropped = env.manager.unpack_archive(&zip, |_| {}).unwrap();
        let left = env.manager.unpack_archive(&zip, |_| {}).unwrap();
        let elsewhere = env.download("folder", &["f.txt"]);

        env.manager
            .discard_unpacked(&[dropped.path.clone(), elsewhere.clone()]);
        assert!(!dropped.path.exists());
        assert!(left.path.is_dir());
        assert!(elsewhere.join("f.txt").is_file(), "only unpacked zips go");

        Manager::checked(env.manager.config().clone()).unwrap();
        assert!(!left.path.exists());
        assert!(!unzip::area(&env.manager.config().samml_dir).exists());
    }

    #[test]
    fn a_zip_that_cant_be_unpacked_says_why_and_leaves_nothing() {
        let env = Env::new();
        let empty = download_zip(&env, "empty.zip", &[]);

        let err = format!(
            "{:#}",
            env.manager.unpack_archive(&empty, |_| {}).unwrap_err()
        );

        assert_eq!(err, "the zip is empty");
        let area = unzip::area(&env.manager.config().samml_dir);
        assert!(!area.exists() || fs::read_dir(&area).unwrap().count() == 0);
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
    fn a_mod_whose_folder_was_renamed_by_hand_is_relinked_and_redeployed() {
        let env = Env::new();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("P");
        let cars = env.create_mod("Cars", &["car.dff"], None);
        m.add_mod_to_profile(&p, &cars).unwrap();
        m.deploy(&p).unwrap();
        let staging = m.config().staging_dir();
        fs::rename(staging.join("Cars"), staging.join("Better Cars")).unwrap();
        assert!(
            !m.plan(&p).unwrap().can_deploy,
            "the profile's mod is missing"
        );

        let choices = m.relink_choices().unwrap();
        let names: Vec<_> = choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["Better Cars"],
            "the mods in the profile aren't offered"
        );
        m.relink_mod(&cars, &choices[0].id).unwrap();

        let plan = m.plan(&p).unwrap();
        assert!(plan.can_deploy);
        assert!(matches!(plan.state, DeployState::OutOfDate(_)));
        m.deploy(&p).unwrap();
        assert!(env.game("modloader/Better Cars/car.dff").is_symlink());
        assert!(!env.game("modloader/Cars").exists());
        assert_eq!(m.list_mods().unwrap().len(), 2);
    }

    #[test]
    fn relinking_is_refused_while_files_are_copied_into_the_mod() {
        let env = Env::new();
        let manager = Arc::new(env.manager);
        let source = env.root.path().join("downloads/A");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("f"), "f").unwrap();
        let id = manager
            .create_mod(
                "A",
                None,
                std::slice::from_ref(&source),
                Placement::Contents,
                |_| {},
            )
            .unwrap();
        let more = env.root.path().join("downloads/More");
        fs::create_dir_all(&more).unwrap();
        fs::write(more.join("g"), "g").unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let copy = {
            let manager = Arc::clone(&manager);
            let id = id.clone();
            std::thread::spawn(move || {
                manager.import_into_mod(
                    &id,
                    &[more],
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
        // The player renames the folder by hand in the middle of the copy.
        let staging = manager.config().staging_dir();
        fs::rename(staging.join("A"), staging.join("B")).unwrap();
        let renamed = library::list_mods(&staging)
            .unwrap()
            .into_iter()
            .find(|m| m.name == "B")
            .unwrap();

        let err = manager.relink_mod(&id, &renamed.id).unwrap_err();

        assert!(err.to_string().contains("try again once"), "{err}");
        go_tx.send(()).unwrap();
        let _ = copy.join().unwrap();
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

        assert!(err.to_string().contains("take them out"), "{err}");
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

        assert!(!env.game("modloader/Cars").exists(), "Cars isn't loaded");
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

    // --- playing ---

    /// A game that runs when a test says so, and counts its launches.
    #[derive(Default)]
    struct FakeGame {
        running: AtomicBool,
        launches: AtomicUsize,
        no_steam: AtomicBool,
    }

    impl Game for FakeGame {
        fn is_running(&self) -> bool {
            self.running.load(Ordering::SeqCst)
        }

        fn launch(&self, _config: &AppConfig) -> Result<()> {
            if self.no_steam.load(Ordering::SeqCst) {
                bail!("failed to run “steam”");
            }
            self.launches.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// An `Env` whose manager plays `FakeGame`, looking at it often.
    fn with_fake_game() -> (Env, Arc<FakeGame>) {
        let env = Env::new();
        let game = Arc::new(FakeGame::default());
        let manager = Manager::with_game(
            env.manager.config().clone(),
            game.clone(),
            Duration::from_millis(5),
        );
        (
            Env {
                root: env.root,
                manager,
            },
            game,
        )
    }

    /// Waits up to two seconds for the phase to become `phase`.
    fn wait_for(m: &Manager, phase: PlayPhase) {
        for _ in 0..400 {
            if m.play_status().unwrap().phase == phase {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the phase never became {phase:?}");
    }

    #[test]
    fn play_puts_the_profile_in_and_closing_the_game_takes_it_out() {
        let (env, game) = with_fake_game();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Default");

        m.play(&p).unwrap();
        assert_eq!(game.launches.load(Ordering::SeqCst), 1);
        assert!(env.game("modloader.asi").is_symlink());
        let status = m.play_status().unwrap();
        assert_eq!(status.phase, PlayPhase::Starting);
        assert_eq!(status.profile.unwrap().name.as_deref(), Some("Default"));

        std::thread::scope(|scope| {
            scope.spawn(|| m.watch());
            // Steam takes its time: the mods stay in while it starts.
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(m.play_status().unwrap().phase, PlayPhase::Starting);
            game.running.store(true, Ordering::SeqCst);
            wait_for(m, PlayPhase::Playing);
            // Made while playing, kept for the profile.
            fs::write(env.game("gta_sa.log"), "log").unwrap();
            game.running.store(false, Ordering::SeqCst);
        });

        let status = m.play_status().unwrap();
        assert_eq!(status.phase, PlayPhase::Idle);
        let finished = status.finished.unwrap();
        assert_eq!(finished.how, PlayEnd::Closed);
        assert_eq!(finished.name.as_deref(), Some("Default"));
        assert_eq!(finished.error, None);
        assert_eq!(finished.kept.unwrap().kept, ["gta_sa.log"]);
        assert!(!env.game("modloader.asi").exists());
        assert!(m.deployed().unwrap().is_none());
    }

    #[test]
    fn play_waits_while_the_game_runs_without_its_mods() {
        let (env, game) = with_fake_game();
        let (p, _) = env.profile_with_modloader("Default");
        game.running.store(true, Ordering::SeqCst);

        let err = env.manager.play(&p).unwrap_err().to_string();

        assert!(err.contains("already running"), "{err}");
        assert_eq!(game.launches.load(Ordering::SeqCst), 0);
        assert!(!env.game("modloader.asi").exists());
    }

    #[test]
    fn when_steam_cant_be_asked_the_mods_come_out_again() {
        let (env, game) = with_fake_game();
        let (p, _) = env.profile_with_modloader("Default");
        game.no_steam.store(true, Ordering::SeqCst);

        let err = format!("{:#}", env.manager.play(&p).unwrap_err());

        assert!(err.contains("starting the game"), "{err}");
        assert!(err.contains("steam"), "{err}");
        assert!(!env.game("modloader.asi").exists());
        assert_eq!(env.manager.play_status().unwrap().phase, PlayPhase::Idle);
    }

    #[test]
    fn cancelling_while_the_game_starts_takes_the_mods_out_but_not_once_it_runs() {
        let (env, game) = with_fake_game();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Default");

        m.play(&p).unwrap();
        m.cancel_play().unwrap();
        let status = m.play_status().unwrap();
        assert_eq!(status.phase, PlayPhase::Idle);
        assert_eq!(status.finished.unwrap().how, PlayEnd::Cancelled);
        assert!(!env.game("modloader.asi").exists());

        m.play(&p).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| m.watch());
            game.running.store(true, Ordering::SeqCst);
            wait_for(m, PlayPhase::Playing);
            let err = m.cancel_play().unwrap_err().to_string();
            assert!(err.contains("come out when you close it"), "{err}");
            assert!(env.game("modloader.asi").is_symlink());
            game.running.store(false, Ordering::SeqCst);
        });
        assert!(!env.game("modloader.asi").exists());
    }

    #[test]
    fn while_playing_nothing_that_needs_the_game_closed_goes_ahead() {
        let (env, game) = with_fake_game();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Default");
        let other = m.create_profile("Other").unwrap().slug;
        m.play(&p).unwrap();
        game.running.store(true, Ordering::SeqCst);

        let playing = "starting with \u{201c}Default\u{201d}";
        let why = m.why_folders_cant_change().unwrap().unwrap();
        assert!(why.contains(playing), "{why}");
        for err in [
            m.play(&other).unwrap_err(),
            m.clean().unwrap_err(),
            m.repair().unwrap_err(),
            m.export_setup(&env.root.path().join("setup.zip"), |_| {})
                .unwrap_err(),
        ] {
            assert!(err.to_string().contains(playing), "{err}");
        }
        let err = m.delete_profile(&p).unwrap_err().to_string();
        assert!(err.contains("close the game"), "{err}");
        // Changing the profile is fine: it shows the next time.
        m.set_profile_mod_active(&p, &m.plan(&p).unwrap().mods[0].id, false)
            .unwrap();
        assert!(env.game("modloader.asi").is_symlink());
    }

    #[test]
    fn on_start_a_profile_left_in_is_taken_out_unless_the_game_still_runs() {
        let (env, game) = with_fake_game();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Default");
        assert!(!m.resume(), "nothing in the game: nothing to do");

        m.deploy(&p).unwrap();
        game.running.store(true, Ordering::SeqCst);
        assert!(m.resume());
        assert_eq!(m.play_status().unwrap().phase, PlayPhase::Playing);
        std::thread::scope(|scope| {
            scope.spawn(|| m.watch());
            game.running.store(false, Ordering::SeqCst);
        });
        assert_eq!(
            m.play_status().unwrap().finished.unwrap().how,
            PlayEnd::Closed
        );

        m.deploy(&p).unwrap();
        assert!(!m.resume());
        let status = m.play_status().unwrap();
        assert_eq!(status.phase, PlayPhase::Idle);
        assert_eq!(status.finished.unwrap().how, PlayEnd::FoundOnStart);
        assert!(!env.game("modloader.asi").exists());
    }

    #[test]
    fn playing_a_profile_replaces_one_left_in_and_brings_changes_in() {
        let (env, _game) = with_fake_game();
        let m = &env.manager;
        let (p, _) = env.profile_with_modloader("Default");
        let widescreen = env.create_mod(
            "Widescreen",
            &["widescreen.asi"],
            Some(vec![rule("widescreen.asi", "widescreen.asi")]),
        );
        let other = m.create_profile("Other").unwrap().slug;
        m.add_mod_to_profile(&other, &widescreen).unwrap();

        m.deploy(&other).unwrap();
        m.play(&p).unwrap();
        assert_eq!(m.deployed().unwrap().unwrap().slug, p);
        assert!(env.game("modloader.asi").is_symlink());
        assert!(!env.game("widescreen.asi").exists());
        m.cancel_play().unwrap();

        // In the game, then changed.
        m.deploy(&p).unwrap();
        m.add_mod_to_profile(&p, &widescreen).unwrap();
        m.play(&p).unwrap();
        assert!(env.game("widescreen.asi").is_symlink());
    }
}
