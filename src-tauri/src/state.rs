//! What the app holds while it runs: where SAMML's files go on this system,
//! and the `Manager` once there is a config it can use.
//!
//! The manager is opened on first use rather than at start-up, so a
//! missing or broken config never stops the window from opening: the
//! frontend asks for `config_status` first and shows setup instead. Setup
//! saves the config, and the next command that needs the manager opens it.
//!
//! Saving a config once the manager is open is changing the folders (the
//! settings screen): a manager for the new config replaces the old one,
//! which `Manager::hand_over` refuses while switching would leave anything
//! behind. Commands that got the old manager just before see their changes
//! refused, and the frontend reloads everything after saving.
//!
//! Playing runs a watcher thread (`Manager::watch`) that takes the mods out
//! once the game closes. One starts after Play, and one whenever a manager
//! comes into use and finds the game still running with a profile in it
//! (`Manager::resume`, which takes out a profile left in otherwise).

use samml_core::config;
use samml_core::manager::Manager;
use samml_core::platform::PlatformDirs;
use samml_manifest::{
    AppConfig, ConfigProblem, ConfigStatus, ConfigSuggestion, ImportProgress, SetupImport,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

/// The app's shared state, held by Tauri for every command.
pub struct AppState {
    dirs: PlatformDirs,
    config_path: PathBuf,
    /// The manager for the saved config, once opened.
    manager: RwLock<Option<Arc<Manager>>>,
    /// Held while saving a config, so two saves can't cross.
    saving: Mutex<()>,
}

impl AppState {
    /// State for this system's folders. The config file may not exist yet.
    pub fn new(dirs: PlatformDirs) -> Self {
        AppState {
            config_path: dirs.config_file(),
            dirs,
            manager: RwLock::new(None),
            saving: Mutex::new(()),
        }
    }

    /// The player's home folder, where file dialogs that save start.
    pub fn home(&self) -> &Path {
        &self.dirs.home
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

    /// Saves the config from setup or the settings screen, refusing one
    /// with problems. Once the manager is open, the app switches to the new
    /// folders: refused, with the reason, while that would leave anything
    /// behind (see `Manager::why_folders_cant_change`). Saving the config
    /// it already uses changes nothing.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), String> {
        let _saving = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(current) = self.open_manager() else {
            return config::save_config(&self.config_path, config).map_err(message);
        };
        if current.config() == config {
            return Ok(());
        }
        current
            .hand_over(|| self.switch_to(config))
            .map_err(message)
    }

    /// Unpacks the setup zip at `zip` into `target`, a new or empty folder,
    /// and switches SAMML to it, reporting each file to `progress`. Refused,
    /// with the reason, for the same reasons as changing the folders.
    pub fn import_setup(
        &self,
        zip: &Path,
        target: &Path,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<SetupImport, String> {
        let _saving = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        self.manager()?
            .import_setup(zip, target, progress, |config| self.switch_to(&config))
            .map_err(message)
    }

    /// Sets SAMML up from the setup zip at `zip`, from the setup screen:
    /// unpacks it into `config`'s SAMML folder (missing or empty), saves
    /// the config and opens the manager, reporting each file to `progress`.
    /// Refused once SAMML is running: then importing is in the settings.
    pub fn import_first_setup(
        &self,
        config: AppConfig,
        zip: &Path,
        progress: impl FnMut(&ImportProgress),
    ) -> Result<SetupImport, String> {
        let _saving = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        if self.open_manager().is_some() {
            return Err("SAMML is already set up; import a setup from the settings".into());
        }
        let mut opened = None;
        let imported = Manager::import_first(config, zip, progress, |manager| {
            config::save_config(&self.config_path, manager.config())?;
            let manager = Arc::new(manager);
            *self.manager.write().unwrap_or_else(PoisonError::into_inner) =
                Some(Arc::clone(&manager));
            opened = Some(manager);
            Ok(())
        })
        .map_err(message)?;
        if let Some(manager) = opened {
            resume(manager);
        }
        Ok(imported)
    }

    /// Opens a manager for `config`, saves the config, and puts the manager
    /// in place of the old one, for `Manager::hand_over`.
    fn switch_to(&self, config: &AppConfig) -> anyhow::Result<()> {
        let next = Arc::new(Manager::checked(config.clone())?);
        config::save_config(&self.config_path, config)?;
        *self.manager.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&next));
        // On its own thread, so saving doesn't wait while a profile left in
        // the new game folder is taken out.
        std::thread::spawn(move || resume(next));
        Ok(())
    }

    /// Puts the profile `slug` in the game and starts it, with a watcher
    /// that takes it out once the game closes.
    pub fn play(&self, slug: &str) -> Result<(), String> {
        let manager = self.manager()?;
        manager.play(slug).map_err(message)?;
        watch(manager);
        Ok(())
    }

    /// Why the folders can't be changed right now, or `None` if they can
    /// (or SAMML isn't set up yet).
    pub fn why_folders_cant_change(&self) -> Result<Option<String>, String> {
        match self.open_manager() {
            Some(manager) => manager.why_folders_cant_change().map_err(message),
            None => Ok(None),
        }
    }

    /// The manager, opening it from the config file the first time.
    pub fn manager(&self) -> Result<Arc<Manager>, String> {
        if let Some(manager) = self.open_manager() {
            return Ok(manager);
        }
        let opened = Arc::new(Manager::open(&self.config_path).map_err(message)?);
        // If another command opened it meanwhile, theirs is kept; both came
        // from the same file. A new one picks up a profile left in the game
        // before anyone else gets it, so no command sees the game folder
        // halfway.
        let mut slot = self.manager.write().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            resume(Arc::clone(&opened));
            *slot = Some(opened);
        }
        Ok(Arc::clone(slot.as_ref().expect("just filled")))
    }

    /// The manager, if it is open.
    fn open_manager(&self) -> Option<Arc<Manager>> {
        self.manager
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Picks up a profile left in the game by `manager`'s folders: takes it out,
/// or watches the game if it still runs.
fn resume(manager: Arc<Manager>) {
    if manager.resume() {
        watch(manager);
    }
}

/// Waits on a thread of its own for the game Play started to close, and
/// takes its mods out.
fn watch(manager: Arc<Manager>) {
    std::thread::spawn(move || manager.watch());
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
    fn saving_other_folders_switches_the_manager_to_them() {
        let env = Env::new();
        let state = env.state();
        state.save_config(&env.config()).unwrap();
        let old = state.manager().unwrap();
        old.create_profile("Vanilla Plus").unwrap();
        let moved = AppConfig {
            samml_dir: env.root.path().join("elsewhere"),
            ..env.config()
        };

        state.save_config(&moved).unwrap();

        assert_eq!(
            state.config_status(),
            ConfigStatus::Ready {
                config: moved.clone()
            }
        );
        let manager = state.manager().unwrap();
        assert_eq!(manager.config(), &moved);
        assert!(manager.list_profiles().unwrap().is_empty());
        assert!(moved.staging_dir().is_dir());
        assert!(
            old.create_profile("Late").is_err(),
            "the old one is retired"
        );
        assert!(
            env.root
                .path()
                .join("samml/profiles/vanilla_plus.json")
                .is_file(),
            "the old folder is left as it was"
        );

        state.save_config(&env.config()).unwrap();
        let back = state.manager().unwrap().list_profiles().unwrap();
        assert_eq!(
            back.len(),
            1,
            "switching back finds the old folder's profiles"
        );
    }

    #[test]
    fn importing_a_setup_switches_to_the_folder_it_was_unpacked_into() {
        let env = Env::new();
        let state = env.state();
        state.save_config(&env.config()).unwrap();
        let old = state.manager().unwrap();
        old.create_profile("Vanilla Plus").unwrap();
        let zip = env.root.path().join("setup.zip");
        old.export_setup(&zip, |_| {}).unwrap();
        let target = env.root.path().join("restored");

        let report = state.import_setup(&zip, &target, |_| {}).unwrap();

        assert_eq!(report.samml_dir, target);
        let moved = AppConfig {
            samml_dir: target,
            ..env.config()
        };
        assert_eq!(
            state.config_status(),
            ConfigStatus::Ready {
                config: moved.clone()
            }
        );
        let manager = state.manager().unwrap();
        assert_eq!(manager.config(), &moved);
        assert_eq!(manager.list_profiles().unwrap()[0].name, "Vanilla Plus");
        assert!(
            old.create_profile("Late").is_err(),
            "the old one is retired"
        );
    }

    #[test]
    fn setup_can_import_a_setup_and_opens_it() {
        let env = Env::new();
        let zip = env.root.path().join("setup.zip");
        {
            let elsewhere = Manager::checked(env.config()).unwrap();
            elsewhere.create_profile("Vanilla Plus").unwrap();
            elsewhere.export_setup(&zip, |_| {}).unwrap();
        }
        let state = env.state();
        let config = AppConfig {
            samml_dir: env.root.path().join("restored"),
            ..env.config()
        };

        let report = state
            .import_first_setup(config.clone(), &zip, |_| {})
            .unwrap();

        assert_eq!(report.profiles, 1);
        assert_eq!(
            state.config_status(),
            ConfigStatus::Ready {
                config: config.clone()
            }
        );
        let manager = state.manager().unwrap();
        assert_eq!(manager.list_profiles().unwrap()[0].name, "Vanilla Plus");
        let again = state.import_first_setup(config, &zip, |_| {}).unwrap_err();
        assert!(again.contains("already set up"), "{again}");
    }

    #[test]
    fn saving_the_same_folders_keeps_the_manager() {
        let env = Env::new();
        let state = env.state();
        state.save_config(&env.config()).unwrap();
        let manager = state.manager().unwrap();

        state.save_config(&env.config()).unwrap();

        assert!(Arc::ptr_eq(&manager, &state.manager().unwrap()));
        manager.create_profile("Still Working").unwrap();
    }

    #[test]
    fn the_folders_cannot_change_while_a_profile_is_in_the_game() {
        let env = Env::new();
        let state = env.state();
        state.save_config(&env.config()).unwrap();
        let manager = state.manager().unwrap();
        let slug = manager.create_profile("Vanilla Plus").unwrap().slug;
        manager.deploy(&slug).unwrap();
        let moved = AppConfig {
            samml_dir: env.root.path().join("elsewhere"),
            ..env.config()
        };

        let reason = state.why_folders_cant_change().unwrap().unwrap();
        let error = state.save_config(&moved).unwrap_err();

        assert_eq!(error, reason);
        assert!(error.contains("Take its mods out"), "{error}");
        assert_eq!(
            state.config_status(),
            ConfigStatus::Ready {
                config: env.config()
            }
        );
        assert!(Arc::ptr_eq(&manager, &state.manager().unwrap()));
        assert!(!moved.samml_dir.exists());
        manager.clean().unwrap();
        state.save_config(&moved).unwrap();
    }

    #[test]
    fn other_folders_with_problems_are_refused_and_change_nothing() {
        let env = Env::new();
        let state = env.state();
        state.save_config(&env.config()).unwrap();
        let manager = state.manager().unwrap();
        let broken = AppConfig {
            game_dir: env.root.path().join("nowhere"),
            ..env.config()
        };

        let error = state.save_config(&broken).unwrap_err();

        assert!(error.contains("not usable"), "{error}");
        assert!(Arc::ptr_eq(&manager, &state.manager().unwrap()));
        manager.create_profile("Still Working").unwrap();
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
