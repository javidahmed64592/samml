//! The commands the frontend can call, each a one-line call into
//! [`AppState`] or the `Manager` it holds.
//!
//! Every command is `async` so that Tauri runs it off the main thread and
//! a slow disk never freezes the window. Arguments are named in snake_case,
//! like the frontend's Rust structs. Errors reach the frontend as the
//! message of the whole error chain. Copies report their progress through
//! a `Channel` the frontend passes in (`progress`).

use crate::progress;
use crate::state::{self, AppState, message};
use samml_manifest::{
    AppConfig, ConfigProblem, ConfigStatus, ConfigSuggestion, ConflictPolicy, DeployPlan,
    DeployedInfo, FileEntry, FileRule, ImportPreview, ImportProgress, ImportReport, ImportSource,
    KeptReport, LeftOutItem, LibraryMod, Placement, PlayStatus, ProfileInfo, ProfileSaves,
    RepairReport, SetupExport, SetupImport, WebPage,
};
use std::path::PathBuf;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

// --- Setup -------------------------------------------------------------------

/// Where the config file stands, so the frontend can choose between setup
/// and the main screens.
#[tauri::command(async, rename_all = "snake_case")]
pub fn config_status(state: State<'_, AppState>) -> Result<ConfigStatus, String> {
    Ok(state.config_status())
}

/// Starting values for the setup form.
#[tauri::command(async, rename_all = "snake_case")]
pub fn suggest_config(state: State<'_, AppState>) -> Result<ConfigSuggestion, String> {
    Ok(state.suggest_config())
}

/// Everything wrong with the setup form's paths, by setting.
#[tauri::command(async, rename_all = "snake_case")]
pub fn check_config(config: AppConfig) -> Result<Vec<ConfigProblem>, String> {
    Ok(state::check_config(&config))
}

/// Saves the setup or settings form, refusing a config with problems. Once
/// SAMML is running, this switches it to the new folders, or says why it
/// can't yet.
#[tauri::command(async, rename_all = "snake_case")]
pub fn save_config(state: State<'_, AppState>, config: AppConfig) -> Result<(), String> {
    state.save_config(&config)
}

/// Why the settings screen can't change the folders right now, such as a
/// profile in the game, or `None` if it can.
#[tauri::command(async, rename_all = "snake_case")]
pub fn why_folders_cant_change(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state.why_folders_cant_change()
}

/// Asks the player for a folder with the system's folder picker, starting
/// at `start` (or the folder it is in) if it exists. `None` if they cancel.
#[tauri::command(async, rename_all = "snake_case")]
pub fn pick_folder(
    app: AppHandle,
    title: String,
    start: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(start) = start.and_then(|p| p.ancestors().find(|a| a.is_dir()).map(PathBuf::from)) {
        dialog = dialog.set_directory(start);
    }
    let picked = dialog.blocking_pick_folder();
    picked
        .map(|path| path.into_path().map_err(|e| message(e.into())))
        .transpose()
}

// --- The whole setup ---------------------------------------------------------

/// Asks the player where to save a setup zip, with the system's save
/// dialog, starting in their home folder and suggesting `file_name`.
/// `None` if they cancel.
#[tauri::command(async, rename_all = "snake_case")]
pub fn pick_export_file(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
    file_name: String,
) -> Result<Option<PathBuf>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title(title)
        .set_directory(state.home())
        .add_filter("Zip archive", &["zip"])
        .set_file_name(file_name)
        .blocking_save_file();
    picked
        .map(|path| path.into_path().map_err(|e| message(e.into())))
        .transpose()
}

/// Asks the player for a setup zip to import, with the system's file
/// picker. `None` if they cancel.
#[tauri::command(async, rename_all = "snake_case")]
pub fn pick_setup_zip(app: AppHandle, title: String) -> Result<Option<PathBuf>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title(title)
        .add_filter("Zip archive", &["zip"])
        .blocking_pick_file();
    picked
        .map(|path| path.into_path().map_err(|e| message(e.into())))
        .transpose()
}

/// Writes the whole setup into a zip at `dest`, taking a profile in the
/// game out first and putting it back after. How far it has got goes to
/// `on_progress` while it runs.
#[tauri::command(async, rename_all = "snake_case")]
pub fn export_setup(
    state: State<'_, AppState>,
    dest: PathBuf,
    on_progress: Channel<ImportProgress>,
) -> Result<SetupExport, String> {
    let progress = progress::to_channel(on_progress);
    state
        .manager()?
        .export_setup(&dest, progress)
        .map_err(message)
}

/// Unpacks the setup zip at `zip` into `target`, a new or empty folder,
/// and switches SAMML to it. How far it has got goes to `on_progress`
/// while it runs.
#[tauri::command(async, rename_all = "snake_case")]
pub fn import_setup(
    state: State<'_, AppState>,
    zip: PathBuf,
    target: PathBuf,
    on_progress: Channel<ImportProgress>,
) -> Result<SetupImport, String> {
    state.import_setup(&zip, &target, progress::to_channel(on_progress))
}

/// Sets SAMML up from the setup zip at `zip`, from the setup screen:
/// unpacks it into `config`'s SAMML folder and saves `config`. How far it
/// has got goes to `on_progress` while it runs.
#[tauri::command(async, rename_all = "snake_case")]
pub fn import_first_setup(
    state: State<'_, AppState>,
    config: AppConfig,
    zip: PathBuf,
    on_progress: Channel<ImportProgress>,
) -> Result<SetupImport, String> {
    state.import_first_setup(config, &zip, progress::to_channel(on_progress))
}

// --- Profiles ----------------------------------------------------------------

/// Every profile's slug and name.
#[tauri::command(async, rename_all = "snake_case")]
pub fn list_profiles(state: State<'_, AppState>) -> Result<Vec<ProfileInfo>, String> {
    state.manager()?.list_profiles().map_err(message)
}

/// Creates an empty profile.
#[tauri::command(async, rename_all = "snake_case")]
pub fn create_profile(state: State<'_, AppState>, name: String) -> Result<ProfileInfo, String> {
    state.manager()?.create_profile(&name).map_err(message)
}

/// Renames a profile; its slug stays the same.
#[tauri::command(async, rename_all = "snake_case")]
pub fn rename_profile(
    state: State<'_, AppState>,
    slug: String,
    new_name: String,
) -> Result<(), String> {
    state
        .manager()?
        .rename_profile(&slug, &new_name)
        .map_err(message)
}

/// Copies a profile's mod list under a new name.
#[tauri::command(async, rename_all = "snake_case")]
pub fn duplicate_profile(
    state: State<'_, AppState>,
    slug: String,
    new_name: String,
) -> Result<ProfileInfo, String> {
    state
        .manager()?
        .duplicate_profile(&slug, &new_name)
        .map_err(message)
}

/// Deletes a profile file. A deployed profile stays deployed.
#[tauri::command(async, rename_all = "snake_case")]
pub fn delete_profile(state: State<'_, AppState>, slug: String) -> Result<(), String> {
    state.manager()?.delete_profile(&slug).map_err(message)
}

/// The profile deployed in the game folder right now, if any.
#[tauri::command(async, rename_all = "snake_case")]
pub fn deployed(state: State<'_, AppState>) -> Result<Option<DeployedInfo>, String> {
    state.manager()?.deployed().map_err(message)
}

/// Adds a library mod to the end of the profile, active.
#[tauri::command(async, rename_all = "snake_case")]
pub fn add_mod_to_profile(
    state: State<'_, AppState>,
    slug: String,
    id: String,
) -> Result<(), String> {
    state
        .manager()?
        .add_mod_to_profile(&slug, &id)
        .map_err(message)
}

/// Takes a mod out of the profile; it stays in the library.
#[tauri::command(async, rename_all = "snake_case")]
pub fn remove_mod_from_profile(
    state: State<'_, AppState>,
    slug: String,
    id: String,
) -> Result<(), String> {
    state
        .manager()?
        .remove_mod_from_profile(&slug, &id)
        .map_err(message)
}

/// Turns a mod on or off in the profile.
#[tauri::command(async, rename_all = "snake_case")]
pub fn set_profile_mod_active(
    state: State<'_, AppState>,
    slug: String,
    id: String,
    active: bool,
) -> Result<(), String> {
    state
        .manager()?
        .set_profile_mod_active(&slug, &id, active)
        .map_err(message)
}

/// Moves a mod to `new_index` in the profile's deploy order.
#[tauri::command(async, rename_all = "snake_case")]
pub fn move_profile_mod(
    state: State<'_, AppState>,
    slug: String,
    id: String,
    new_index: usize,
) -> Result<(), String> {
    state
        .manager()?
        .move_profile_mod(&slug, &id, new_index)
        .map_err(message)
}

/// What deploying the profile would do, and whether the game matches it.
#[tauri::command(async, rename_all = "snake_case")]
pub fn plan(state: State<'_, AppState>, slug: String) -> Result<DeployPlan, String> {
    state.manager()?.plan(&slug).map_err(message)
}

/// The profile's game saves by slot; while it is deployed, the ones in the
/// game.
#[tauri::command(async, rename_all = "snake_case")]
pub fn profile_saves(state: State<'_, AppState>, slug: String) -> Result<ProfileSaves, String> {
    state.manager()?.profile_saves(&slug).map_err(message)
}

/// Removes everything deployed and puts back the game files it replaced,
/// keeping what was made while playing for the deployed profile.
#[tauri::command(async, rename_all = "snake_case")]
pub fn clean(state: State<'_, AppState>) -> Result<Option<KeptReport>, String> {
    state.manager()?.clean().map_err(message)
}

/// Puts the game folder back when the record of the last deploy can't be
/// trusted.
#[tauri::command(async, rename_all = "snake_case")]
pub fn repair(state: State<'_, AppState>) -> Result<RepairReport, String> {
    state.manager()?.repair().map_err(message)
}

/// Puts the profile in the game and starts it through Steam; a watcher
/// takes the mods out once the game has started and closed.
#[tauri::command(async, rename_all = "snake_case")]
pub fn play(state: State<'_, AppState>, slug: String) -> Result<(), String> {
    state.play(&slug)
}

/// Takes the mods out while the game Play started is still starting.
#[tauri::command(async, rename_all = "snake_case")]
pub fn cancel_play(state: State<'_, AppState>) -> Result<(), String> {
    state.manager()?.cancel_play().map_err(message)
}

/// What playing is doing, and how the last game ended.
#[tauri::command(async, rename_all = "snake_case")]
pub fn play_status(state: State<'_, AppState>) -> Result<PlayStatus, String> {
    state.manager()?.play_status().map_err(message)
}

// --- Library -----------------------------------------------------------------

/// Every mod in the library. Folders dropped into it get their id here.
#[tauri::command(async, rename_all = "snake_case")]
pub fn list_mods(state: State<'_, AppState>) -> Result<Vec<LibraryMod>, String> {
    state.manager()?.list_mods().map_err(message)
}

/// The profiles that use the mod.
#[tauri::command(async, rename_all = "snake_case")]
pub fn profiles_using_mod(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<ProfileInfo>, String> {
    state.manager()?.profiles_using_mod(&id).map_err(message)
}

/// Renames the mod and its folder.
#[tauri::command(async, rename_all = "snake_case")]
pub fn rename_mod(state: State<'_, AppState>, id: String, new_name: String) -> Result<(), String> {
    state.manager()?.rename_mod(&id, &new_name).map_err(message)
}

/// Sets where the mod's files go; `None` or no rules means modloader.
#[tauri::command(async, rename_all = "snake_case")]
pub fn set_mod_files(
    state: State<'_, AppState>,
    id: String,
    files: Option<Vec<FileRule>>,
) -> Result<(), String> {
    state.manager()?.set_mod_files(&id, files).map_err(message)
}

/// Dismisses the warning that adding files to the mod didn't finish.
#[tauri::command(async, rename_all = "snake_case")]
pub fn dismiss_mod_warning(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.manager()?.dismiss_mod_warning(&id).map_err(message)
}

/// The mods whose folder a mod with a missing folder can be relinked to.
#[tauri::command(async, rename_all = "snake_case")]
pub fn relink_choices(state: State<'_, AppState>) -> Result<Vec<LibraryMod>, String> {
    state.manager()?.relink_choices().map_err(message)
}

/// Gives the mod, whose folder is missing, the folder of the mod `folder_id`.
#[tauri::command(async, rename_all = "snake_case")]
pub fn relink_mod(state: State<'_, AppState>, id: String, folder_id: String) -> Result<(), String> {
    state
        .manager()?
        .relink_mod(&id, &folder_id)
        .map_err(message)
}

/// Deletes the mod and removes it from every profile, returning those
/// profiles.
#[tauri::command(async, rename_all = "snake_case")]
pub fn delete_mod(state: State<'_, AppState>, id: String) -> Result<Vec<ProfileInfo>, String> {
    state.manager()?.delete_mod(&id).map_err(message)
}

/// What is directly inside a folder of the mod (`""` for its root).
#[tauri::command(async, rename_all = "snake_case")]
pub fn list_mod_files(
    state: State<'_, AppState>,
    id: String,
    relative: String,
) -> Result<Vec<FileEntry>, String> {
    state
        .manager()?
        .list_mod_files(&id, &relative)
        .map_err(message)
}

// --- Importing ---------------------------------------------------------------

/// Asks the player for files (or, with `folders`, folders) to import, with
/// the system's picker. `None` if they cancel.
#[tauri::command(async, rename_all = "snake_case")]
pub fn pick_sources(
    app: AppHandle,
    title: String,
    folders: bool,
) -> Result<Option<Vec<PathBuf>>, String> {
    let dialog = app.dialog().file().set_title(title);
    let picked = if folders {
        dialog.blocking_pick_folders()
    } else {
        dialog.blocking_pick_files()
    };
    picked
        .map(|paths| {
            paths
                .into_iter()
                .map(|path| path.into_path().map_err(|e| message(e.into())))
                .collect()
        })
        .transpose()
}

/// What is directly inside a folder (`""` for its root) of a mod not added
/// yet, made of `sources` imported with `placement`.
#[tauri::command(async, rename_all = "snake_case")]
pub fn list_source_files(
    state: State<'_, AppState>,
    sources: Vec<PathBuf>,
    placement: Placement,
    relative: String,
) -> Result<Vec<FileEntry>, String> {
    state
        .manager()?
        .list_source_files(&sources, placement, &relative)
        .map_err(message)
}

/// Which of `items` a mod made of `sources` imported with `placement` would
/// not hold.
#[tauri::command(async, rename_all = "snake_case")]
pub fn missing_from_sources(
    state: State<'_, AppState>,
    sources: Vec<PathBuf>,
    placement: Placement,
    items: Vec<String>,
) -> Result<Vec<String>, String> {
    state
        .manager()?
        .missing_from_sources(&sources, placement, &items)
        .map_err(message)
}

/// What in the mod's folder the rules `files` would leave out of the game.
#[tauri::command(async, rename_all = "snake_case")]
pub fn left_out_of_mod(
    state: State<'_, AppState>,
    id: String,
    files: Option<Vec<FileRule>>,
) -> Result<Vec<LeftOutItem>, String> {
    state
        .manager()?
        .left_out_of_mod(&id, files.as_deref())
        .map_err(message)
}

/// What the rules `files` would leave out of a mod made of `sources`
/// imported with `placement`.
#[tauri::command(async, rename_all = "snake_case")]
pub fn left_out_of_sources(
    state: State<'_, AppState>,
    sources: Vec<PathBuf>,
    placement: Placement,
    files: Option<Vec<FileRule>>,
) -> Result<Vec<LeftOutItem>, String> {
    state
        .manager()?
        .left_out_of_sources(&sources, placement, files.as_deref())
        .map_err(message)
}

/// Why each of `names`, for mods about to be added together, can't be
/// used, or `None` where it can.
#[tauri::command(async, rename_all = "snake_case")]
pub fn check_new_mod_names(
    state: State<'_, AppState>,
    names: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    state
        .manager()?
        .check_new_mod_names(&names)
        .map_err(message)
}

/// What each chosen file or folder is and holds.
#[tauri::command(async, rename_all = "snake_case")]
pub fn describe_sources(
    state: State<'_, AppState>,
    sources: Vec<PathBuf>,
) -> Result<Vec<ImportSource>, String> {
    state.manager()?.describe_sources(&sources).map_err(message)
}

/// Unpacks the mod's archive (a zip, `.7z` or `.rar`) at `archive` to
/// import from like a folder, and says what it holds. How far it has got
/// goes to `on_progress` while it runs.
#[tauri::command(async, rename_all = "snake_case")]
pub fn unpack_archive(
    state: State<'_, AppState>,
    archive: PathBuf,
    on_progress: Channel<ImportProgress>,
) -> Result<ImportSource, String> {
    state
        .manager()?
        .unpack_archive(&archive, progress::to_channel(on_progress))
        .map_err(message)
}

/// Removes what was unpacked from archives for those of `sources` that are
/// such folders, once the player no longer wants them.
#[tauri::command(async, rename_all = "snake_case")]
pub fn discard_unpacked(state: State<'_, AppState>, sources: Vec<PathBuf>) -> Result<(), String> {
    state.manager()?.discard_unpacked(&sources);
    Ok(())
}

/// Adds a mod called `name` and copies `sources` into it, returning its id.
/// How far the copy has got goes to `on_progress` while it runs.
#[tauri::command(async, rename_all = "snake_case")]
pub fn create_mod(
    state: State<'_, AppState>,
    name: String,
    files: Option<Vec<FileRule>>,
    sources: Vec<PathBuf>,
    placement: Placement,
    on_progress: Channel<ImportProgress>,
) -> Result<String, String> {
    state
        .manager()?
        .create_mod(
            &name,
            files,
            &sources,
            placement,
            progress::to_channel(on_progress),
        )
        .map_err(message)
}

/// What copying `sources` into the mod would do, including the files it
/// would replace. Changes nothing.
#[tauri::command(async, rename_all = "snake_case")]
pub fn preview_import(
    state: State<'_, AppState>,
    id: String,
    sources: Vec<PathBuf>,
    placement: Placement,
) -> Result<ImportPreview, String> {
    state
        .manager()?
        .preview_import(&id, &sources, placement)
        .map_err(message)
}

/// Copies `sources` into the mod; `policy` says whether existing files may
/// be replaced. How far the copy has got goes to `on_progress` while it
/// runs.
#[tauri::command(async, rename_all = "snake_case")]
pub fn import_into_mod(
    state: State<'_, AppState>,
    id: String,
    sources: Vec<PathBuf>,
    placement: Placement,
    policy: ConflictPolicy,
    on_progress: Channel<ImportProgress>,
) -> Result<ImportReport, String> {
    let progress = progress::to_channel(on_progress);
    state
        .manager()?
        .import_into_mod(&id, &sources, placement, policy, progress)
        .map_err(message)
}

// --- About -------------------------------------------------------------------

/// Opens one of SAMML's pages on the web in the player's browser.
#[tauri::command(async, rename_all = "snake_case")]
pub fn open_web_page(page: WebPage) -> Result<(), String> {
    samml_core::web::open(page).map_err(message)
}
