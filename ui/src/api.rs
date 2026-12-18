//! Calls to the backend's Tauri commands, one typed function per command.
//!
//! Each returns the command's result, or its error message in words the
//! player can act on. Arguments are sent as structs, whose field names are
//! the commands' snake_case argument names.

use samml_manifest::{
    AppConfig, ConfigProblem, ConfigStatus, ConfigSuggestion, DeployedInfo, ProfileInfo,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::PathBuf;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// Tauri's `invoke`, which the window provides as `window.__TAURI__`
    /// (`withGlobalTauri` in `tauri.conf.json`).
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;
}

/// Calls `command` with `args` and reads its result.
async fn invoke<T: DeserializeOwned>(command: &str, args: impl Serialize) -> Result<T, String> {
    let args = serde_wasm_bindgen::to_value(&args)
        .map_err(|error| format!("could not send {command} to the app: {error}"))?;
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

/// Saves `config`, refusing one with problems.
pub async fn save_config(config: &AppConfig) -> Result<(), String> {
    invoke("save_config", ConfigArgs { config }).await
}

/// Asks the player for a folder, starting near `start`. `None` if they cancel.
pub async fn pick_folder(title: &str, start: &str) -> Result<Option<PathBuf>, String> {
    let start = Some(start).filter(|s| !s.trim().is_empty());
    invoke("pick_folder", PickFolderArgs { title, start }).await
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
