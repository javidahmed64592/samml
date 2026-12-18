//! SAMML's desktop app: a Tauri window around the Leptos frontend in `ui/`.
//!
//! The backend adds no logic of its own. `state` holds the `Manager`, and
//! each command in `commands` is a one-line call into it, so the app does
//! exactly what the `samml` command does.

mod commands;
mod state;

use anyhow::Context;
use samml_core::platform::PlatformDirs;
use state::AppState;

fn main() -> anyhow::Result<()> {
    let dirs = PlatformDirs::from_env()?;
    tauri::Builder::default()
        .manage(AppState::new(dirs.config_file()))
        .invoke_handler(tauri::generate_handler![
            commands::config_status,
            commands::list_profiles,
        ])
        .run(tauri::generate_context!())
        .context("running the SAMML window")
}
