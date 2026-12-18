//! What the app holds while it runs: where SAMML's files go on this system,
//! and the `Manager` once there is a config it can use.
//!
//! The manager is opened on first use rather than at start-up, so a
//! missing or broken config never stops the window from opening: the
//! frontend asks for `config_status` first and shows setup instead. Setup
//! saves the config, and the next command that needs the manager opens it.

use samml_core::config;
use samml_core::manager::Manager;
use samml_core::platform::PlatformDirs;
use samml_manifest::{AppConfig, ConfigProblem, ConfigStatus, ConfigSuggestion};
use std::path::PathBuf;
use std::sync::OnceLock;

/// The app's shared state, held by Tauri for every command.
pub struct AppState {
    dirs: PlatformDirs,
    config_path: PathBuf,
    manager: OnceLock<Manager>,
}

impl AppState {
    /// State for this system's folders. The config file may not exist yet.
    pub fn new(dirs: PlatformDirs) -> Self {
        AppState {
            config_path: dirs.config_file(),
            dirs,
            manager: OnceLock::new(),
        }
    }

    /// Where the config file stands.
    pub fn config_status(&self) -> ConfigStatus {
        config::config_status(&self.config_path)
    }

    /// Starting values for the setup screen: the game if it can be found
    /// in a Steam library, and the standard SAMML folder.
    pub fn suggest_config(&self) -> ConfigSuggestion {
        config::suggest_config(&self.dirs)
    }

    /// Saves the config from the setup screen, refusing one with problems.
    /// Only for setting up: once the manager is open, its folders can't
    /// change while the app runs.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), String> {
        if self.manager.get().is_some() {
            return Err("SAMML is already set up and running with its folders".into());
        }
        config::save_config(&self.config_path, config).map_err(message)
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

/// Everything wrong with a config's paths, by setting, for showing next to
/// the setup form's fields as the player fills them in.
pub fn check_config(config: &AppConfig) -> Vec<ConfigProblem> {
    config::check_config(config)
}

/// An error as the frontend shows it: the whole chain, outermost first.
pub fn message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_core::platform::{GAME_EXECUTABLE, GAME_FOLDER_NAME};
    use samml_manifest::ConfigField;
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    /// A temporary home with GTA: San Andreas in its Steam library.
    struct Env {
        root: TempDir,
        game_dir: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let game_dir = root
                .path()
                .join("home/.local/share/Steam/steamapps/common")
                .join(GAME_FOLDER_NAME);
            fs::create_dir_all(&game_dir).unwrap();
            fs::write(game_dir.join(GAME_EXECUTABLE), "").unwrap();
            Env { root, game_dir }
        }

        fn home(&self) -> PathBuf {
            self.root.path().join("home")
        }

        fn state(&self) -> AppState {
            AppState::new(PlatformDirs::new(self.home(), None, None))
        }

        fn config(&self) -> AppConfig {
            AppConfig {
                game_dir: self.game_dir.clone(),
                samml_dir: self.root.path().join("samml"),
                steam_app_id: None,
            }
        }

        fn config_path(&self) -> PathBuf {
            self.home().join(".config/samml/config.json")
        }
    }

    #[test]
    fn without_a_config_the_status_is_missing_and_there_is_no_manager() {
        let env = Env::new();
        let state = env.state();

        assert_eq!(state.config_status(), ConfigStatus::Missing);
        let error = state.manager().err().unwrap();
        assert!(error.contains("config"), "{error}");
    }

    #[test]
    fn the_suggestion_finds_the_game_and_uses_the_standard_samml_folder() {
        let env = Env::new();

        let suggestion = env.state().suggest_config();

        assert_eq!(suggestion.game_dir, Some(env.game_dir.clone()));
        assert_eq!(
            suggestion.found_game_dirs,
            std::slice::from_ref(&env.game_dir)
        );
        assert_eq!(suggestion.samml_dir, env.home().join(".local/share/samml"));
    }

    #[test]
    fn saving_from_setup_writes_the_config_and_opens_the_manager() {
        let env = Env::new();
        let state = env.state();

        state.save_config(&env.config()).unwrap();

        assert!(env.config_path().is_file());
        assert!(matches!(state.config_status(), ConfigStatus::Ready { .. }));
        let manager = state.manager().unwrap();
        manager.create_profile("Vanilla Plus").unwrap();
        let names: Vec<_> = manager
            .list_profiles()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Vanilla Plus"]);
    }

    #[test]
    fn a_config_with_problems_is_not_saved() {
        let env = Env::new();
        let state = env.state();
        let config = AppConfig {
            game_dir: env.root.path().join("nowhere"),
            ..env.config()
        };

        let error = state.save_config(&config).unwrap_err();

        assert!(error.contains("not usable"), "{error}");
        assert!(!env.config_path().exists());
        assert_eq!(state.config_status(), ConfigStatus::Missing);
    }

    #[test]
    fn the_config_cannot_change_once_the_manager_is_open() {
        let env = Env::new();
        let state = env.state();
        state.save_config(&env.config()).unwrap();
        let manager = state.manager().unwrap();
        let moved = AppConfig {
            samml_dir: env.root.path().join("elsewhere"),
            ..env.config()
        };

        assert!(state.save_config(&moved).is_err());

        assert_eq!(manager.config(), &env.config());
        let status = state.config_status();
        assert_eq!(
            status,
            ConfigStatus::Ready {
                config: env.config()
            }
        );
    }

    #[test]
    fn problems_are_reported_by_setting() {
        let env = Env::new();
        let config = AppConfig {
            game_dir: env.root.path().join("nowhere"),
            samml_dir: Path::new("relative").into(),
            steam_app_id: None,
        };

        let fields: Vec<_> = check_config(&config).iter().map(|p| p.field).collect();

        assert_eq!(fields, [ConfigField::GameDir, ConfigField::SammlDir]);
    }

    #[test]
    fn messages_include_the_whole_chain() {
        let error = anyhow::anyhow!("inner").context("outer");
        assert_eq!(message(error), "outer: inner");
    }
}
