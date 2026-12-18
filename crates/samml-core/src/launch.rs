//! Starting the game through Steam.

use crate::manifest::AppConfig;
use anyhow::{Context, Result};
use std::process::Command;

/// Asks Steam to start the game, without waiting for it. Fails if the config has no
/// `steam_app_id` or `steam` isn't on `PATH`.
pub fn launch(app: &AppConfig) -> Result<()> {
    let app_id = app
        .steam_app_id
        .context("steam_app_id is not set in the config")?;
    Command::new("steam")
        .arg("-applaunch")
        .arg(app_id.to_string())
        .spawn()
        .context("failed to run 'steam' - is it on PATH?")?;
    Ok(())
}
