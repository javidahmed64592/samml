//! Calls to the backend's Tauri commands, one typed function per command.
//!
//! Each returns the command's result, or its error message in words the
//! player can act on.

use samml_manifest::{ConfigStatus, ProfileInfo};
use serde::de::DeserializeOwned;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// Tauri's `invoke`, which the window provides as `window.__TAURI__`
    /// (`withGlobalTauri` in `tauri.conf.json`).
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;
}

/// Calls `command` with no arguments and reads its result.
async fn invoke<T: DeserializeOwned>(command: &str) -> Result<T, String> {
    let value = tauri_invoke(command, JsValue::UNDEFINED)
        .await
        .map_err(|error| error.as_string().unwrap_or_else(|| format!("{error:?}")))?;
    serde_wasm_bindgen::from_value(value)
        .map_err(|error| format!("the app sent an unexpected answer to {command}: {error}"))
}

/// Where the config file stands.
pub async fn config_status() -> Result<ConfigStatus, String> {
    invoke("config_status").await
}

/// Every profile's slug and name.
pub async fn list_profiles() -> Result<Vec<ProfileInfo>, String> {
    invoke("list_profiles").await
}
