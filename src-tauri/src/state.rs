//! What the app holds while it runs: where the config file is, and the
//! `Manager` once there is a config it can use.
//!
//! The manager is opened on first use rather than at start-up, so a
//! missing or broken config never stops the window from opening: the
//! frontend asks for `config_status` first and shows setup instead.

use samml_core::config;
use samml_core::manager::Manager;
use samml_manifest::ConfigStatus;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The app's shared state, held by Tauri for every command.
pub struct AppState {
    config_path: PathBuf,
    manager: OnceLock<Manager>,
}

impl AppState {
    /// State for the config file at `config_path`, which may not exist yet.
    pub fn new(config_path: PathBuf) -> Self {
        AppState {
            config_path,
            manager: OnceLock::new(),
        }
    }

    /// Where the config file stands.
    pub fn config_status(&self) -> ConfigStatus {
        config::config_status(&self.config_path)
    }

    /// The manager, opening it from the config file the first time.
    pub fn manager(&self) -> Result<&Manager, String> {
        if let Some(manager) = self.manager.get() {
            return Ok(manager);
        }
        let opened = Manager::open(&self.config_path).map_err(message)?;
        // If another command opened it meanwhile, theirs is kept; both came
        // from the same file.
        Ok(self.manager.get_or_init(|| opened))
    }
}

/// An error as the frontend shows it: the whole chain, outermost first.
pub fn message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_core::platform::GAME_EXECUTABLE;
    use samml_manifest::AppConfig;
    use std::fs;
    use tempfile::TempDir;

    /// A temporary home with a stand-in game folder, and where the config
    /// file would go.
    struct Env {
        _root: TempDir,
        config_path: PathBuf,
        config: AppConfig,
    }

    fn env() -> Env {
        let root = TempDir::new().unwrap();
        let game_dir = root.path().join("game");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join(GAME_EXECUTABLE), "").unwrap();
        Env {
            config_path: root.path().join("config").join("config.json"),
            config: AppConfig {
                game_dir,
                samml_dir: root.path().join("samml"),
                steam_app_id: None,
            },
            _root: root,
        }
    }

    #[test]
    fn without_a_config_the_status_is_missing_and_there_is_no_manager() {
        let env = env();
        let state = AppState::new(env.config_path.clone());

        assert_eq!(state.config_status(), ConfigStatus::Missing);
        let error = state.manager().err().unwrap();
        assert!(error.contains("config"), "{error}");
    }

    #[test]
    fn with_a_usable_config_the_manager_lists_profiles() {
        let env = env();
        config::save_config(&env.config_path, &env.config).unwrap();
        let state = AppState::new(env.config_path.clone());

        assert!(matches!(state.config_status(), ConfigStatus::Ready { .. }));
        let manager = state.manager().unwrap();
        manager.create_profile("Vanilla Plus").unwrap();
        let names: Vec<_> = state
            .manager()
            .unwrap()
            .list_profiles()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Vanilla Plus"]);
    }

    #[test]
    fn the_manager_opens_once_the_config_is_saved() {
        let env = env();
        let state = AppState::new(env.config_path.clone());
        assert!(state.manager().is_err());

        config::save_config(&env.config_path, &env.config).unwrap();

        assert!(state.manager().is_ok());
    }

    #[test]
    fn messages_include_the_whole_chain() {
        let error = anyhow::anyhow!("inner").context("outer");
        assert_eq!(message(error), "outer: inner");
    }
}
