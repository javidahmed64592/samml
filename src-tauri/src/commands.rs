//! The commands the frontend can call, each a one-line call into
//! [`AppState`] or the `Manager` it holds.
//!
//! Every command is `async` so that Tauri runs it off the main thread and
//! a slow disk never freezes the window. Errors reach the frontend as the
//! message of the whole error chain.

use crate::state::{AppState, message};
use samml_manifest::{ConfigStatus, ProfileInfo};
use tauri::State;

/// Where the config file stands, so the frontend can choose between setup
/// and the main screens.
#[tauri::command(async)]
pub fn config_status(state: State<'_, AppState>) -> Result<ConfigStatus, String> {
    Ok(state.config_status())
}

/// Every profile's slug and name.
#[tauri::command(async)]
pub fn list_profiles(state: State<'_, AppState>) -> Result<Vec<ProfileInfo>, String> {
    state.manager()?.list_profiles().map_err(message)
}
