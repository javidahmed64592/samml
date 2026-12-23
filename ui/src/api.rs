//! Calls to the backend's Tauri commands, one typed function per command.
//!
//! Each returns the command's result, or its error message in words the
//! player can act on. Arguments are sent as structs, whose field names are
//! the commands' snake_case argument names.

use samml_manifest::{
    AppConfig, ConfigProblem, ConfigStatus, ConfigSuggestion, ConflictPolicy, DeployPlan,
    DeployedInfo, FileEntry, FileRule, ImportPreview, ImportProgress, ImportReport, ImportSource,
    KeptReport, LeftOutItem, LibraryMod, Placement, PlayStatus, ProfileInfo, ProfileSaves,
    RepairReport, SetupExport, SetupImport, WebPage,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// Tauri's `invoke`, which the window provides as `window.__TAURI__`
    /// (`withGlobalTauri` in `tauri.conf.json`).
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;

    /// Tauri's `Channel`, through which a command sends messages back while
    /// it runs.
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = Channel)]
    type TauriChannel;

    #[wasm_bindgen(constructor, js_namespace = ["window", "__TAURI__", "core"], js_class = Channel, catch)]
    fn new() -> Result<TauriChannel, JsValue>;

    #[wasm_bindgen(method, setter = onmessage)]
    fn set_onmessage(this: &TauriChannel, handler: &JsValue);
}

/// A channel for a copy's progress, calling `on_progress` with each report.
/// The handler is handed to the JavaScript side, so a report that arrives
/// after the command has answered still finds it. Outside the app (e.g. in
/// a browser), where there are no channels, it is `undefined`, and the
/// command fails as any other does there.
fn progress_channel(on_progress: impl Fn(ImportProgress) + 'static) -> JsValue {
    let Ok(channel) = TauriChannel::new() else {
        return JsValue::UNDEFINED;
    };
    let handler = Closure::<dyn Fn(JsValue)>::new(move |value: JsValue| {
        if let Ok(progress) = serde_wasm_bindgen::from_value(value) {
            on_progress(progress);
        }
    });
    channel.set_onmessage(&handler.into_js_value());
    channel.into()
}

/// Calls `command` with `args` and reads its result.
async fn invoke<T: DeserializeOwned>(command: &str, args: impl Serialize) -> Result<T, String> {
    let args = serde_wasm_bindgen::to_value(&args)
        .map_err(|error| format!("couldn't send {command} to the app: {error}"))?;
    let value = tauri_invoke(command, args)
        .await
        .map_err(|error| error.as_string().unwrap_or_else(|| format!("{error:?}")))?;
    serde_wasm_bindgen::from_value(value)
        .map_err(|error| format!("the app sent an unexpected answer to {command}: {error}"))
}

/// For commands without arguments.
#[derive(Serialize)]
struct NoArgs {}

#[derive(Serialize)]
struct ConfigArgs<'a> {
    config: &'a AppConfig,
}

#[derive(Serialize)]
struct PickFolderArgs<'a> {
    title: &'a str,
    start: Option<&'a str>,
}

#[derive(Serialize)]
struct NameArgs<'a> {
    name: &'a str,
}

#[derive(Serialize)]
struct SlugArgs<'a> {
    slug: &'a str,
}

#[derive(Serialize)]
struct SlugNameArgs<'a> {
    slug: &'a str,
    new_name: &'a str,
}

#[derive(Serialize)]
struct SlugIdArgs<'a> {
    slug: &'a str,
    id: &'a str,
}

#[derive(Serialize)]
struct ActiveArgs<'a> {
    slug: &'a str,
    id: &'a str,
    active: bool,
}

#[derive(Serialize)]
struct MoveArgs<'a> {
    slug: &'a str,
    id: &'a str,
    new_index: usize,
}

#[derive(Serialize)]
struct IdArgs<'a> {
    id: &'a str,
}

#[derive(Serialize)]
struct RelinkArgs<'a> {
    id: &'a str,
    folder_id: &'a str,
}

#[derive(Serialize)]
struct IdNameArgs<'a> {
    id: &'a str,
    new_name: &'a str,
}

#[derive(Serialize)]
struct ModFilesArgs<'a> {
    id: &'a str,
    files: Option<&'a [FileRule]>,
}

#[derive(Serialize)]
struct ModFolderArgs<'a> {
    id: &'a str,
    relative: &'a str,
}

#[derive(Serialize)]
struct SourceFolderArgs<'a> {
    sources: &'a [PathBuf],
    placement: Placement,
    relative: &'a str,
}

#[derive(Serialize)]
struct MissingFromSourcesArgs<'a> {
    sources: &'a [PathBuf],
    placement: Placement,
    items: &'a [String],
}

#[derive(Serialize)]
struct LeftOutOfSourcesArgs<'a> {
    sources: &'a [PathBuf],
    placement: Placement,
    files: Option<&'a [FileRule]>,
}

#[derive(Serialize)]
struct NamesArgs<'a> {
    names: &'a [String],
}

#[derive(Serialize)]
struct PickSourcesArgs<'a> {
    title: &'a str,
    folders: bool,
}

#[derive(Serialize)]
struct SourcesArgs<'a> {
    sources: &'a [PathBuf],
}

#[derive(Serialize)]
struct UnpackArchiveArgs<'a> {
    archive: &'a Path,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    on_progress: JsValue,
}

#[derive(Serialize)]
struct CreateModArgs<'a> {
    name: &'a str,
    files: Option<&'a [FileRule]>,
    sources: &'a [PathBuf],
    placement: Placement,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    on_progress: JsValue,
}

#[derive(Serialize)]
struct PreviewArgs<'a> {
    id: &'a str,
    sources: &'a [PathBuf],
    placement: Placement,
}

#[derive(Serialize)]
struct ImportArgs<'a> {
    id: &'a str,
    sources: &'a [PathBuf],
    placement: Placement,
    policy: ConflictPolicy,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    on_progress: JsValue,
}

// --- Setup ---------------------------------------------------------------

/// Where the config file stands.
pub async fn config_status() -> Result<ConfigStatus, String> {
    invoke("config_status", NoArgs {}).await
}

/// Starting values for the setup form.
pub async fn suggest_config() -> Result<ConfigSuggestion, String> {
    invoke("suggest_config", NoArgs {}).await
}

/// Everything wrong with `config`'s paths, by setting.
pub async fn check_config(config: &AppConfig) -> Result<Vec<ConfigProblem>, String> {
    invoke("check_config", ConfigArgs { config }).await
}

/// Saves `config`, refusing one with problems. Once SAMML is running, this
/// switches it to the new folders, or says why it can't yet.
pub async fn save_config(config: &AppConfig) -> Result<(), String> {
    invoke("save_config", ConfigArgs { config }).await
}

/// Why the folders can't be changed right now, or `None` if they can.
pub async fn why_folders_cant_change() -> Result<Option<String>, String> {
    invoke("why_folders_cant_change", NoArgs {}).await
}

/// Asks the player for a folder, starting near `start`. `None` if they cancel.
pub async fn pick_folder(title: &str, start: &str) -> Result<Option<PathBuf>, String> {
    let start = Some(start).filter(|s| !s.trim().is_empty());
    invoke("pick_folder", PickFolderArgs { title, start }).await
}

// --- The whole setup -----------------------------------------------------

#[derive(Serialize)]
struct PickExportArgs<'a> {
    title: &'a str,
    file_name: &'a str,
}

#[derive(Serialize)]
struct TitleArgs<'a> {
    title: &'a str,
}

#[derive(Serialize)]
struct ExportArgs<'a> {
    dest: &'a std::path::Path,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    on_progress: JsValue,
}

#[derive(Serialize)]
struct ImportSetupArgs<'a> {
    zip: &'a std::path::Path,
    target: &'a std::path::Path,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    on_progress: JsValue,
}

/// Asks the player where to save a setup zip, suggesting `file_name`.
/// `None` if they cancel.
pub async fn pick_export_file(title: &str, file_name: &str) -> Result<Option<PathBuf>, String> {
    invoke("pick_export_file", PickExportArgs { title, file_name }).await
}

/// Asks the player for a setup zip to import. `None` if they cancel.
pub async fn pick_setup_zip(title: &str) -> Result<Option<PathBuf>, String> {
    invoke("pick_setup_zip", TitleArgs { title }).await
}

/// Writes the whole setup into a zip at `dest`, calling `on_progress` now
/// and then while it writes.
pub async fn export_setup(
    dest: &std::path::Path,
    on_progress: impl Fn(ImportProgress) + 'static,
) -> Result<SetupExport, String> {
    let args = ExportArgs {
        dest,
        on_progress: progress_channel(on_progress),
    };
    invoke("export_setup", args).await
}

/// Unpacks the setup zip at `zip` into `target` and switches SAMML to it,
/// calling `on_progress` now and then while it unpacks.
pub async fn import_setup(
    zip: &std::path::Path,
    target: &std::path::Path,
    on_progress: impl Fn(ImportProgress) + 'static,
) -> Result<SetupImport, String> {
    let args = ImportSetupArgs {
        zip,
        target,
        on_progress: progress_channel(on_progress),
    };
    invoke("import_setup", args).await
}

#[derive(Serialize)]
struct ImportFirstArgs<'a> {
    config: &'a AppConfig,
    zip: &'a std::path::Path,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    on_progress: JsValue,
}

/// Sets SAMML up from the setup zip at `zip`, unpacking it into `config`'s
/// SAMML folder and saving `config`, calling `on_progress` now and then
/// while it unpacks.
pub async fn import_first_setup(
    config: &AppConfig,
    zip: &std::path::Path,
    on_progress: impl Fn(ImportProgress) + 'static,
) -> Result<SetupImport, String> {
    let args = ImportFirstArgs {
        config,
        zip,
        on_progress: progress_channel(on_progress),
    };
    invoke("import_first_setup", args).await
}

// --- Profiles ------------------------------------------------------------

/// Every profile's slug and name.
pub async fn list_profiles() -> Result<Vec<ProfileInfo>, String> {
    invoke("list_profiles", NoArgs {}).await
}

/// Creates an empty profile called `name`.
pub async fn create_profile(name: &str) -> Result<ProfileInfo, String> {
    invoke("create_profile", NameArgs { name }).await
}

/// Renames the profile `slug`.
pub async fn rename_profile(slug: &str, new_name: &str) -> Result<(), String> {
    invoke("rename_profile", SlugNameArgs { slug, new_name }).await
}

/// Copies the profile `slug` under a new name.
pub async fn duplicate_profile(slug: &str, new_name: &str) -> Result<ProfileInfo, String> {
    invoke("duplicate_profile", SlugNameArgs { slug, new_name }).await
}

/// Deletes the profile `slug`.
pub async fn delete_profile(slug: &str) -> Result<(), String> {
    invoke("delete_profile", SlugArgs { slug }).await
}

/// The profile deployed in the game folder right now, if any.
pub async fn deployed() -> Result<Option<DeployedInfo>, String> {
    invoke("deployed", NoArgs {}).await
}

/// Adds the library mod `id` to the end of the profile `slug`, active.
pub async fn add_mod_to_profile(slug: &str, id: &str) -> Result<(), String> {
    invoke("add_mod_to_profile", SlugIdArgs { slug, id }).await
}

/// Takes the mod `id` out of the profile `slug`; it stays in the library.
pub async fn remove_mod_from_profile(slug: &str, id: &str) -> Result<(), String> {
    invoke("remove_mod_from_profile", SlugIdArgs { slug, id }).await
}

/// Turns the mod `id` on or off in the profile `slug`.
pub async fn set_profile_mod_active(slug: &str, id: &str, active: bool) -> Result<(), String> {
    invoke("set_profile_mod_active", ActiveArgs { slug, id, active }).await
}

/// Moves the mod `id` to `new_index` in the profile's deploy order.
pub async fn move_profile_mod(slug: &str, id: &str, new_index: usize) -> Result<(), String> {
    invoke(
        "move_profile_mod",
        MoveArgs {
            slug,
            id,
            new_index,
        },
    )
    .await
}

/// What deploying the profile `slug` would do, and whether the game matches it.
pub async fn plan(slug: &str) -> Result<DeployPlan, String> {
    invoke("plan", SlugArgs { slug }).await
}

/// The game saves of the profile `slug` by slot; while it is deployed, the
/// ones in the game.
pub async fn profile_saves(slug: &str) -> Result<ProfileSaves, String> {
    invoke("profile_saves", SlugArgs { slug }).await
}

/// Takes out the mods a game left in (when taking them out after playing
/// didn't finish), putting back the game files they replaced and keeping
/// what was made while playing. `None` if nothing was in.
pub async fn clean() -> Result<Option<KeptReport>, String> {
    invoke("clean", NoArgs {}).await
}

/// Puts the game folder back when the record of the last deploy can't be
/// trusted.
pub async fn repair() -> Result<RepairReport, String> {
    invoke("repair", NoArgs {}).await
}

/// Puts the profile `slug` in the game and starts it through Steam; the
/// backend takes the mods out once the game closes.
pub async fn play(slug: &str) -> Result<(), String> {
    invoke("play", SlugArgs { slug }).await
}

/// Takes the mods out while the game is still starting.
pub async fn cancel_play() -> Result<(), String> {
    invoke("cancel_play", NoArgs {}).await
}

/// What playing is doing, and how the last game ended.
pub async fn play_status() -> Result<PlayStatus, String> {
    invoke("play_status", NoArgs {}).await
}

// --- Library -------------------------------------------------------------

/// Every mod in the library.
pub async fn list_mods() -> Result<Vec<LibraryMod>, String> {
    invoke("list_mods", NoArgs {}).await
}

/// The profiles that use the mod `id`.
pub async fn profiles_using_mod(id: &str) -> Result<Vec<ProfileInfo>, String> {
    invoke("profiles_using_mod", IdArgs { id }).await
}

/// Renames the mod `id` and its folder.
pub async fn rename_mod(id: &str, new_name: &str) -> Result<(), String> {
    invoke("rename_mod", IdNameArgs { id, new_name }).await
}

/// Sets where the mod's files go; `None` means modloader.
pub async fn set_mod_files(id: &str, files: Option<&[FileRule]>) -> Result<(), String> {
    invoke("set_mod_files", ModFilesArgs { id, files }).await
}

/// Dismisses the warning that adding files to the mod `id` didn't finish.
pub async fn dismiss_mod_warning(id: &str) -> Result<(), String> {
    invoke("dismiss_mod_warning", IdArgs { id }).await
}

/// The mods whose folder a mod with a missing folder can be relinked to.
pub async fn relink_choices() -> Result<Vec<LibraryMod>, String> {
    invoke("relink_choices", NoArgs {}).await
}

/// Gives the mod `id`, whose folder is missing, the folder of the mod
/// `folder_id`, whose entry is removed.
pub async fn relink_mod(id: &str, folder_id: &str) -> Result<(), String> {
    invoke("relink_mod", RelinkArgs { id, folder_id }).await
}

/// Deletes the mod `id` from the library and every profile.
pub async fn delete_mod(id: &str) -> Result<Vec<ProfileInfo>, String> {
    invoke("delete_mod", IdArgs { id }).await
}

/// What is directly inside the folder `relative` of the mod (`""` for its root).
pub async fn list_mod_files(id: &str, relative: &str) -> Result<Vec<FileEntry>, String> {
    invoke("list_mod_files", ModFolderArgs { id, relative }).await
}

// --- Importing -----------------------------------------------------------

/// Asks the player for files, or with `folders` for folders, to import.
/// `None` if they cancel.
pub async fn pick_sources(title: &str, folders: bool) -> Result<Option<Vec<PathBuf>>, String> {
    invoke("pick_sources", PickSourcesArgs { title, folders }).await
}

/// What is directly inside the folder `relative` (`""` for its root) of a
/// mod not added yet, made of `sources` imported with `placement`.
pub async fn list_source_files(
    sources: &[PathBuf],
    placement: Placement,
    relative: &str,
) -> Result<Vec<FileEntry>, String> {
    invoke(
        "list_source_files",
        SourceFolderArgs {
            sources,
            placement,
            relative,
        },
    )
    .await
}

/// Which of `items` a mod made of `sources` imported with `placement` would
/// not hold.
pub async fn missing_from_sources(
    sources: &[PathBuf],
    placement: Placement,
    items: &[String],
) -> Result<Vec<String>, String> {
    invoke(
        "missing_from_sources",
        MissingFromSourcesArgs {
            sources,
            placement,
            items,
        },
    )
    .await
}

/// What in the mod `id`'s folder the rules `files` would leave out of the game.
pub async fn left_out_of_mod(
    id: &str,
    files: Option<&[FileRule]>,
) -> Result<Vec<LeftOutItem>, String> {
    invoke("left_out_of_mod", ModFilesArgs { id, files }).await
}

/// What the rules `files` would leave out of a mod made of `sources`
/// imported with `placement`.
pub async fn left_out_of_sources(
    sources: &[PathBuf],
    placement: Placement,
    files: Option<&[FileRule]>,
) -> Result<Vec<LeftOutItem>, String> {
    invoke(
        "left_out_of_sources",
        LeftOutOfSourcesArgs {
            sources,
            placement,
            files,
        },
    )
    .await
}

/// Why each of `names`, for mods about to be added together, can't be
/// used, or `None` where it can.
pub async fn check_new_mod_names(names: &[String]) -> Result<Vec<Option<String>>, String> {
    invoke("check_new_mod_names", NamesArgs { names }).await
}

/// What each of `sources` is and holds.
pub async fn describe_sources(sources: &[PathBuf]) -> Result<Vec<ImportSource>, String> {
    invoke("describe_sources", SourcesArgs { sources }).await
}

/// The extensions of the archives a mod is unpacked from, ignoring case
/// (the app's `unzip::is_mod_archive`).
const ARCHIVES: [&str; 3] = ["zip", "7z", "rar"];

/// True if `path` is named like a zip, `.7z` or `.rar`, which is unpacked
/// to import it.
pub fn is_archive(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ARCHIVES
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// Unpacks the mod's archive (a zip, `.7z` or `.rar`) at `archive`, to
/// import from like a folder, calling `on_progress` now and then while it
/// unpacks. Says what it holds.
pub async fn unpack_archive(
    archive: &Path,
    on_progress: impl Fn(ImportProgress) + 'static,
) -> Result<ImportSource, String> {
    let args = UnpackArchiveArgs {
        archive,
        on_progress: progress_channel(on_progress),
    };
    invoke("unpack_archive", args).await
}

/// Removes what was unpacked from archives for those of `sources` that are
/// such folders, once they are no longer wanted.
pub async fn discard_unpacked(sources: &[PathBuf]) -> Result<(), String> {
    invoke("discard_unpacked", SourcesArgs { sources }).await
}

/// Adds a mod called `name`, going where `files` says, and copies
/// `sources` into it, calling `on_progress` now and then while it copies.
/// Returns its id.
pub async fn create_mod(
    name: &str,
    files: Option<&[FileRule]>,
    sources: &[PathBuf],
    placement: Placement,
    on_progress: impl Fn(ImportProgress) + 'static,
) -> Result<String, String> {
    let args = CreateModArgs {
        name,
        files,
        sources,
        placement,
        on_progress: progress_channel(on_progress),
    };
    invoke("create_mod", args).await
}

/// What copying `sources` into the mod `id` would do. Changes nothing.
pub async fn preview_import(
    id: &str,
    sources: &[PathBuf],
    placement: Placement,
) -> Result<ImportPreview, String> {
    let args = PreviewArgs {
        id,
        sources,
        placement,
    };
    invoke("preview_import", args).await
}

/// Copies `sources` into the mod `id`, replacing files only with
/// `ConflictPolicy::Overwrite`, and calling `on_progress` now and then
/// while it copies.
pub async fn import_into_mod(
    id: &str,
    sources: &[PathBuf],
    placement: Placement,
    policy: ConflictPolicy,
    on_progress: impl Fn(ImportProgress) + 'static,
) -> Result<ImportReport, String> {
    let args = ImportArgs {
        id,
        sources,
        placement,
        policy,
        on_progress: progress_channel(on_progress),
    };
    invoke("import_into_mod", args).await
}

// --- About -------------------------------------------------------------------

#[derive(Serialize)]
struct PageArgs {
    page: WebPage,
}

/// Opens one of SAMML's pages on the web in the player's browser.
pub async fn open_web_page(page: WebPage) -> Result<(), String> {
    invoke("open_web_page", PageArgs { page }).await
}
