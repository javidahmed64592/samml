//! Plain data types shared by core and (via serde) the desktop app's
//! frontend. No filesystem access or behaviour lives here, beyond deriving paths
//! from the config.
//!
//! A crate of its own so that the GUI's frontend, which is compiled to
//! WASM and can't depend on `samml-core`, uses the same types as the
//! backend.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

// App config
/// The app config, stored as JSON in the platform config folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    /// The game folder, which holds `gta-sa.exe`.
    pub game_dir: PathBuf,
    /// The folder holding everything SAMML keeps for the player: the mod
    /// library in `staging/` and the profiles in `profiles/`. Zipping this
    /// one folder backs up the whole setup.
    pub samml_dir: PathBuf,
    /// The game's Steam app id, used to launch it. `None` means it can't be launched.
    #[serde(default)]
    pub steam_app_id: Option<u32>,
}

/// Folder names inside the SAMML folder.
const STAGING_DIR_NAME: &str = "staging";
const PROFILES_DIR_NAME: &str = "profiles";

impl AppConfig {
    /// The mod library: one folder per mod.
    pub fn staging_dir(&self) -> PathBuf {
        self.samml_dir.join(STAGING_DIR_NAME)
    }

    /// The profile files.
    pub fn profiles_dir(&self) -> PathBuf {
        self.samml_dir.join(PROFILES_DIR_NAME)
    }
}

// Setting up: checking the app config, and suggesting one on first run.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// A config setting that a [`ConfigProblem`] is about.
pub enum ConfigField {
    /// [`AppConfig::game_dir`].
    GameDir,
    /// [`AppConfig::samml_dir`].
    SammlDir,
}

/// One thing wrong with the config, in words the player can act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigProblem {
    /// The setting that is wrong.
    pub field: ConfigField,
    /// What is wrong with it.
    pub message: String,
}

/// Where the config file stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfigStatus {
    /// First run: there is no config file yet.
    Missing,
    /// The file exists but cannot be read or parsed.
    Broken {
        /// Why it can't be read or parsed.
        reason: String,
    },
    /// The file parses, but some of its paths are not usable (e.g. the game
    /// was moved).
    NeedsAttention {
        /// The config as it is, to fill in the setup form.
        config: AppConfig,
        /// Every problem, by setting.
        problems: Vec<ConfigProblem>,
    },
    /// The config can be used.
    Ready {
        /// The config.
        config: AppConfig,
    },
}

/// Starting values for the first-run setup screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSuggestion {
    /// The first GTA: San Andreas install found in a Steam library, if any.
    pub game_dir: Option<PathBuf>,
    /// Every install found, in case there is more than one.
    pub found_game_dirs: Vec<PathBuf>,
    /// The default SAMML folder, in the platform data folder.
    pub samml_dir: PathBuf,
    /// GTA: San Andreas's Steam app id.
    pub steam_app_id: u32,
}

// What the UI asks the manager for.

/// The profile currently deployed to the game directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployedInfo {
    /// The deployed profile's slug, from the receipt.
    pub slug: String,
    /// `None` if the profile has since been deleted; the deployment is still
    /// in the game directory until `clean` or the next deploy.
    pub name: Option<String>,
}

// Mod library: every folder in STAGING_DIR is a mod, named after its folder.
// Each mod has a stable id; profiles refer to mods by id, so renaming a mod
// (and its folder) only changes the library.
/// Where one of a mod's files or folders goes. Trailing slashes work as in rsync: see
/// `docs/how_it_works.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRule {
    /// A path inside the mod's folder.
    pub source: String,
    /// A path inside the game folder.
    pub target: String,
}

/// A mod's entry in the library file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModSettings {
    /// The mod's name: its folder in staging and its `modloader/<name>`
    /// folder, so what shows in game.
    pub name: String,
    /// Where the mod's files go. `None` deploys the whole mod folder to
    /// `modloader/<name>`.
    #[serde(default)]
    pub files: Option<Vec<FileRule>>,
    /// A copy into the mod's folder that was started and not seen to
    /// finish, because the app was closed or crashed during it. `None` once
    /// the copy is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<UnfinishedCopy>,
}

/// What a copy that didn't finish was doing, and so what it left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnfinishedCopy {
    /// The mod was being added: its folder may hold only some of its files,
    /// so it can't be used until it is deleted and added again.
    NewMod,
    /// Files were being added to a mod that worked before: some of them may
    /// be missing, but the mod can still be used.
    AddedFiles,
}

/// The contents of `STAGING_DIR/.samml_library.json`, keyed by mod id.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Library {
    /// Every mod, by id.
    #[serde(default)]
    pub mods: BTreeMap<String, ModSettings>,
}

/// A mod as the UI sees it: a library entry joined with its folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryMod {
    /// The mod's id, which never changes.
    pub id: String,
    /// The mod's name, which is also its folder's name.
    pub name: String,
    /// Where the mod's files go. `None` deploys the whole folder to `modloader/<name>`.
    pub files: Option<Vec<FileRule>>,
    /// Why the mod cannot be used yet (e.g. its folder is missing or its
    /// name is not valid), or `None` if it is fine.
    pub problem: Option<String>,
    /// True when the mod's folder is missing from the library (then
    /// `problem` says so), e.g. because it was renamed by hand: the mod can
    /// be relinked to the folder's new name.
    #[serde(default)]
    pub folder_missing: bool,
    /// Something the player should know that doesn't stop the mod being
    /// used (e.g. adding files to it didn't finish), or `None`.
    #[serde(default)]
    pub warning: Option<String>,
    /// What a copy into the mod that didn't finish was doing, so the
    /// screen can mark the mod (`problem` or `warning` says what to do).
    #[serde(default)]
    pub unfinished: Option<UnfinishedCopy>,
    /// What in the mod's folder none of its rules deploys. Always empty for
    /// a mod without rules, which deploys its whole folder.
    #[serde(default)]
    pub left_out: Vec<LeftOutItem>,
}

/// Something in a mod's folder that none of its deploy rules places in the
/// game, such as a readme. A folder left out as a whole is one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOutItem {
    /// Where it is inside the mod, with `/` between folders.
    pub path: String,
    /// True for a folder.
    pub is_dir: bool,
    /// How many files it holds (1 for a file).
    pub files: usize,
}

// Mod profiles: a choice of mods from the library, in deploy order.
/// One mod in a profile file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMod {
    /// The library mod's id.
    pub id: String,
    /// Whether the mod is deployed. Inactive mods stay in the profile.
    #[serde(default)]
    pub active: bool,
}

/// The contents of a profile file, `PROFILES_DIR/<slug>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    /// The display name, which can change without changing the slug.
    pub name: String,
    /// The profile's mods, in deploy order.
    #[serde(default)]
    pub mods: Vec<ProfileMod>,
}

/// A profile's slug and name, and how many mods it has, for lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileInfo {
    /// The profile's file name, which never changes.
    pub slug: String,
    /// The profile's display name.
    pub name: String,
    /// How many mods the profile lists, on or off.
    #[serde(default)]
    pub mods: usize,
    /// How many of its mods are on.
    #[serde(default)]
    pub active: usize,
}

/// A profile entry as the UI sees it: the entry joined with the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileModView {
    /// The library mod's id.
    pub id: String,
    /// `None` if the id is not in the library at all.
    pub name: Option<String>,
    /// Whether the mod is deployed.
    pub active: bool,
    /// Why the mod cannot be deployed (not in the library, folder missing,
    /// ...), or `None` if it is fine.
    pub problem: Option<String>,
}

/// What deploy needs to know about one mod: a profile entry joined with the
/// library. Only active mods are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployMod {
    /// The mod's name, which is also its folder's name.
    pub name: String,
    /// Where the mod's files go. `None` deploys the whole folder to `modloader/<name>`.
    pub files: Option<Vec<FileRule>>,
}

// The deploy plan: what deploying a profile would do, shown before it does it.

/// One file a mod links into the game, as paths relative to the game and staging
/// directories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedLink {
    /// Where the link goes, relative to GAME_DIR.
    pub path: String,
    /// What it points at, relative to STAGING_DIR.
    pub source: String,
    /// True if a file or folder that is not ours is already at `path` (e.g.
    /// a stock game file). It is backed up first and restored by `clean`.
    pub replaces_game_file: bool,
    /// True if the profile keeps its own copy of this file (the game
    /// changed it while playing), which goes in instead of the link.
    pub kept_copy: bool,
}

/// One profile entry in a [`DeployPlan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedMod {
    /// The library mod's id.
    pub id: String,
    /// `None` if the id is not in the library at all.
    pub name: Option<String>,
    /// Whether the mod is deployed.
    pub active: bool,
    /// Where the mod's rules put it, relative to GAME_DIR: a folder is one
    /// entry (`modloader/Widescreen Fix`), not one per file. Empty if the
    /// mod has a problem.
    pub deploys_to: Vec<String>,
    /// One link per file (folders are real folders in the game). Empty if
    /// the mod has a problem.
    pub links: Vec<PlannedLink>,
    /// Why the mod cannot be deployed, or `None` if it is fine.
    pub problem: Option<String>,
}

/// A game path that more than one active link would write to. The last
/// mod in deploy order wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanConflict {
    /// The game path, relative to GAME_DIR.
    pub path: String,
    /// Names of the mods, in deploy order.
    pub mods: Vec<String>,
}

/// How what is in the game directory differs from the plan (paths relative
/// to GAME_DIR).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployDrift {
    /// Planned links that are not deployed yet.
    pub missing: Vec<String>,
    /// Deployed links the plan no longer includes (e.g. a renamed mod's
    /// old folder).
    pub stale: Vec<String>,
    /// Links that are deployed but missing or pointing somewhere else.
    pub changed: Vec<String>,
}

/// Whether the game directory matches the profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeployState {
    /// Nothing is deployed.
    NotDeployed,
    /// Another profile is deployed (`None` if the receipt does not say
    /// which).
    OtherProfile {
        /// The deployed profile's slug.
        slug: Option<String>,
    },
    /// This profile is deployed, and nothing has changed since.
    UpToDate,
    /// This profile is deployed, but changes since then (mods added,
    /// renamed, re-ruled, ...) mean it should be redeployed.
    OutOfDate(DeployDrift),
    /// The record of the last deploy cannot be used (it is unreadable, or
    /// backed-up game files exist that it does not mention), so deploying
    /// and cleaning are refused until `repair` has run.
    NeedsRepair {
        /// Why the record can't be used.
        reason: String,
    },
}

/// What deploying a profile would do, worked out without changing anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployPlan {
    /// Every profile entry in profile order. Inactive mods are included so
    /// the UI can show where they would go, but they take no part in
    /// conflicts or the deployed state.
    pub mods: Vec<PlannedMod>,
    /// Game paths that more than one active mod writes to.
    pub conflicts: Vec<PlanConflict>,
    /// Whether the game directory matches the profile.
    pub state: DeployState,
    /// True if no active mod has a problem and the game folder does not
    /// need a repair. Conflicts do not block.
    pub can_deploy: bool,
    /// The files the profile keeps from playing, which deploying puts back.
    pub kept: KeptPlan,
}

/// The files a profile keeps from playing, as deploying it would put them
/// back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptPlan {
    /// How many files the profile keeps.
    pub files: usize,
    /// Why game saves are not swapped, if they aren't (see
    /// `DeployReport::saves_not_swapped`).
    pub saves_not_swapped: Option<String>,
    /// Kept files and folders that cannot go back where they were, with
    /// why. They stay kept for a later deploy.
    pub cannot_place: Vec<KeptProblem>,
}

/// A profile's game saves, by slot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSaves {
    /// The saves, by slot. While the profile is deployed, those it has in
    /// the game replace its stored copies, as removing it will.
    pub slots: Vec<SaveSlot>,
    /// True if the profile is deployed with its saves in the game, so
    /// `slots` are the ones there.
    pub in_game: bool,
}

/// One of a profile's game saves (`GTASAsf<slot>.b`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSlot {
    /// The save slot, 1 to 8 in the game's menu.
    pub slot: u32,
    /// When it was last saved, in milliseconds since the Unix epoch, if
    /// the file's modification time could be read.
    pub modified_ms: Option<u64>,
}

/// A kept file or folder that cannot go back into the game, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptProblem {
    /// Where it was, relative to GAME_DIR.
    pub path: String,
    /// Why it cannot go back there now.
    pub reason: String,
}

/// What removing a profile from the game kept for it: the files and
/// folders the game (or a mod, or the player) made while it was in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptReport {
    /// The profile's slug.
    pub slug: String,
    /// The profile's name, or `None` if it no longer exists.
    pub name: Option<String>,
    /// The files and folders kept, relative to GAME_DIR. A new folder is
    /// one entry, however much it holds.
    pub kept: Vec<String>,
    /// Mod files the game changed in place in the library, relative to
    /// GAME_DIR. The profile keeps its own copy of each from now on.
    pub changed_in_library: Vec<String>,
    /// The game saves kept for the profile (`GTASAsf1.b` ...).
    pub saves: Vec<String>,
    /// How many saves from before the profile went in (set aside while it
    /// was in) are back.
    pub saves_restored: usize,
}

/// What deploying a profile did besides linking its mods.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployReport {
    /// What the profile in the game before kept when it was removed, if
    /// one was in.
    pub previous: Option<KeptReport>,
    /// How many kept files were put back into the game.
    pub put_back: usize,
    /// Kept files and folders that could not be put back. They stay kept.
    pub not_put_back: Vec<KeptProblem>,
    /// How many of the profile's game saves were put in.
    pub saves_put_in: usize,
    /// How many saves that were there before were set aside, to come back
    /// when the profile is removed.
    pub saves_set_aside: usize,
    /// Why game saves were not swapped, if they weren't: then the saves
    /// there are shared, as without SAMML.
    pub saves_not_swapped: Option<String>,
}

/// What `repair` did to put the game folder back (paths relative to
/// GAME_DIR).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairReport {
    /// Links into the mod library that were removed.
    pub removed_links: Vec<String>,
    /// Backed-up game files and folders that were put back.
    pub restored: Vec<String>,
    /// Backups that could not be put back because something is already in
    /// their place (e.g. Steam restored the file). They were moved to
    /// `GAME_DIR/.samml_unrestored/` for the player to check.
    pub set_aside: Vec<String>,
    /// Game saves set aside by a deploy that were put back.
    pub saves_restored: Vec<String>,
    /// Game saves set aside by a deploy that could not go back because a
    /// save is in their place. They were moved to `.samml_unrestored/` in
    /// the game's saves folder.
    pub saves_unrestored: Vec<String>,
}

// Importing files into a mod, and browsing what is in one.

/// Where imported sources end up inside the mod's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Placement {
    /// Each source (file or folder) is placed inside the mod folder under
    /// its own name.
    Items,
    /// A single source folder's contents are merged into the mod folder, so
    /// the chosen folder becomes the mod's root.
    Contents,
}

/// What to do when an imported file already exists in the mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictPolicy {
    /// Refuse to import anything.
    Fail,
    /// Replace the existing files.
    Overwrite,
}

/// What an import would do, worked out without changing anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreview {
    /// How many files would be copied.
    pub files: usize,
    /// How many bytes would be copied.
    pub bytes: u64,
    /// Existing files (relative to the mod folder) that would be replaced.
    pub conflicts: Vec<String>,
}

/// How far an import has got, given to its progress callback after each file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportProgress {
    /// Files copied so far.
    pub files_done: usize,
    /// Files to copy in all.
    pub files_total: usize,
    /// Bytes copied so far.
    pub bytes_done: u64,
    /// Bytes to copy in all.
    pub bytes_total: u64,
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// How many files were copied.
    pub files_copied: usize,
    /// How many bytes were copied.
    pub bytes_copied: u64,
    /// Existing files (relative to the mod folder) that were replaced.
    pub overwritten: Vec<String>,
    /// What the import added that none of the mod's rules deploys: items
    /// left out now that weren't before, or left-out folders it added to.
    #[serde(default)]
    pub left_out: Vec<LeftOutItem>,
}

/// One file or folder chosen to import, as the import form shows it before
/// anything is copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSource {
    /// Where it is on disk.
    pub path: PathBuf,
    /// Its name: what it is called inside the mod when placed as an item.
    pub name: String,
    /// True for a folder.
    pub is_dir: bool,
    /// How many files it holds (1 for a file).
    pub files: usize,
    /// How many bytes those files hold.
    pub bytes: u64,
    /// The archive (a zip, `.7z` or `.rar`) it was unpacked from, for a
    /// folder unpacked from one; `path` is then where it was unpacked to.
    #[serde(default)]
    pub from_archive: Option<PathBuf>,
}

/// One item in a mod folder, for the rule picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// The file or folder's name.
    pub name: String,
    /// True for a folder.
    pub is_dir: bool,
    /// Size in bytes; `None` for folders.
    pub size: Option<u64>,
}

// Setup export and import

/// What exporting the whole setup (the SAMML folder) to a zip did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupExport {
    /// How many files went into the zip.
    pub files: usize,
    /// How many bytes those files hold, before compression.
    pub bytes: u64,
    /// What was left out, relative to the SAMML folder: anything that is
    /// neither a file nor a folder (such as a link), and names that aren't
    /// valid text.
    pub skipped: Vec<String>,
    /// The profile that was in the game, if one was. The export took it
    /// out first, so that its saves and the files made while playing went
    /// into the zip, and then deployed it again.
    pub taken_out: Option<TakenOut>,
}

/// A profile that an export took out of the game and put back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakenOut {
    /// The profile's name.
    pub name: String,
    /// Why it could not be put back, if it couldn't: then it is no longer
    /// in the game.
    pub put_back_error: Option<String>,
}

/// What importing a setup zip did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupImport {
    /// The new SAMML folder, which SAMML uses from now on.
    pub samml_dir: PathBuf,
    /// The SAMML folder used before, left as it was; `None` when the import
    /// set SAMML up for the first time.
    pub previous_samml_dir: Option<PathBuf>,
    /// How many mods the imported library has.
    pub mods: usize,
    /// How many profiles the imported setup has.
    pub profiles: usize,
}

/// What playing is doing: nothing, waiting for the game Play started, or
/// the game running with a profile in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayPhase {
    /// No game started by SAMML is running.
    #[default]
    Idle,
    /// The profile is in the game, and Steam is starting it.
    Starting,
    /// The game is running with the profile in it.
    Playing,
}

/// How a game with a profile in it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayEnd {
    /// The game closed.
    Closed,
    /// The player cancelled while the game was starting.
    Cancelled,
    /// SAMML started and found the profile still in the game, with the
    /// game closed: SAMML was closed while it ran.
    FoundOnStart,
}

/// How the last game ended, and taking its profile out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayFinished {
    /// The profile that was played.
    pub slug: String,
    /// Its name, or `None` if it has been deleted.
    pub name: Option<String>,
    /// How the game ended.
    pub how: PlayEnd,
    /// What was kept from playing, once the mods were taken out.
    pub kept: Option<KeptReport>,
    /// Why the mods couldn't be taken out, if they couldn't: then they are
    /// still in the game.
    pub error: Option<String>,
}

/// Where playing stands, for every screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayStatus {
    /// What playing is doing.
    pub phase: PlayPhase,
    /// The profile being played, unless the phase is `Idle`.
    pub profile: Option<DeployedInfo>,
    /// How the last game ended, until Play is pressed again.
    pub finished: Option<PlayFinished>,
}

/// One of SAMML's pages on the web, which About opens in the player's
/// browser. The frontend names a page, never an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebPage {
    /// How to use SAMML.
    Guide,
    /// How SAMML works: its folders, files and rules.
    HowItWorks,
    /// The form for reporting a problem.
    Issues,
    /// The licence SAMML is under.
    Licence,
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP_CONFIG: &str = include_str!("../../../tests/config.json");
    const TEST_PROFILE: &str = include_str!("../../../tests/profiles/test_profile.json");
    const TEST_LIBRARY: &str = include_str!("../../../tests/library/.samml_library.json");

    #[test]
    fn parses_config() {
        let config: AppConfig = serde_json::from_str(APP_CONFIG).unwrap();
        assert!(!config.game_dir.as_os_str().is_empty());
        assert!(!config.samml_dir.as_os_str().is_empty());
        assert_eq!(config.steam_app_id, Some(12120));
    }

    #[test]
    fn parses_test_profile() {
        let profile: Profile = serde_json::from_str(TEST_PROFILE).unwrap();
        assert_eq!(profile.name, "Test Profile");
        let ids: Vec<_> = profile.mods.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "cleo_5_4_0-4f2a",
                "modloader-91c3",
                "test_mod_1-77de",
                "test_mod_2-0b5e"
            ]
        );
        assert!(profile.mods.iter().all(|m| m.active));
    }

    #[test]
    fn mods_without_rules_use_the_default_deployment() {
        let library: Library = serde_json::from_str(TEST_LIBRARY).unwrap();
        let plain = &library.mods["test_mod_1-77de"];
        assert_eq!(plain.name, "Test Mod 1");
        assert!(plain.files.is_none());
    }

    #[test]
    fn parses_trailing_slash_rules() {
        let library: Library = serde_json::from_str(TEST_LIBRARY).unwrap();
        let files = library.mods["test_mod_2-0b5e"].files.as_ref().unwrap();

        let rule = |source: &str| {
            files
                .iter()
                .find(|f| f.source == source)
                .unwrap_or_else(|| panic!("missing rule for {source}"))
        };

        // Trailing slashes must survive parsing untouched
        assert_eq!(rule("contents_dir/").target, "merged_dir/");
        assert_eq!(rule("contents_dir_b/").target, "merged_dir_b");
        assert_eq!(rule("whole_dir").target, "container_dir/");
        assert_eq!(rule("whole_dir_b").target, "renamed_dir");
        assert_eq!(rule("file.txt").target, "container_dir/");
        assert_eq!(rule("file_b.txt").target, "renamed_file.txt");
    }
}
