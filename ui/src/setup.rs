//! The setup screen: choosing the game folder and the SAMML folder, on
//! first run or when the config can't be used. Its form is also the
//! settings screen's (`settings`).
//!
//! The form starts from the config if there is a readable one, or else
//! from the backend's suggestion (the game found in a Steam library, and
//! the standard SAMML folder). Problems are checked by the backend as the
//! player types and shown next to the field they are about; saving is
//! refused while there are any. On first run, the form also offers to set
//! SAMML up from an exported setup zip (`setup_zip::FirstImport`), into
//! the SAMML folder chosen in it.

use crate::api;
use crate::setup_zip::FirstImport;
use crate::widgets::PageHeader;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{AppConfig, ConfigField, ConfigProblem, ConfigStatus, ConfigSuggestion};
use std::path::PathBuf;

/// The setup form's values, as the player edits them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupForm {
    game_dir: String,
    samml_dir: String,
    steam_app_id: Option<u32>,
    /// Why setup is shown, if it isn't the first run.
    notice: Option<String>,
}

/// The setup screen. `on_saved` runs once the config is saved.
#[component]
pub fn Setup(status: ConfigStatus, on_saved: Callback<()>) -> impl IntoView {
    let suggestion = LocalResource::new(api::suggest_config);
    view! {
        <section>
            <PageHeader title="Set up SAMML" />
            <Transition fallback=|| view! { <p class="muted">"Looking for the game…"</p> }>
                {move || {
                    let status = status.clone();
                    suggestion
                        .get()
                        .map(move |result| match result {
                            Ok(suggestion) => {
                                let form = initial_form(&status, &suggestion);
                                let found = suggestion.found_game_dirs;
                                view! {
                                    <FolderForm form found submit_label="Save and continue" current=None on_saved />
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
        </section>
    }
}

/// The form itself, once its starting values are known. `current` is the
/// config SAMML runs with, if it is running: saving that again would change
/// nothing, so the button waits for a change. While `blocked` gives a
/// reason, it is shown and saving waits.
#[component]
pub fn FolderForm(
    form: SetupForm,
    found: Vec<PathBuf>,
    submit_label: &'static str,
    current: Option<AppConfig>,
    #[prop(into, optional)] blocked: MaybeProp<String>,
    on_saved: Callback<()>,
) -> impl IntoView {
    let game_dir = RwSignal::new(form.game_dir);
    let samml_dir = RwSignal::new(form.samml_dir);
    let steam_app_id = form.steam_app_id;
    let config = move || to_config(&game_dir.get(), &samml_dir.get(), steam_app_id);
    // Checked again on every change. Not a resource, so that checking never
    // suspends the form (which would take the focus from the text box), and
    // numbered, so that a slow answer can't replace a newer one.
    let problems = RwSignal::new(None::<Vec<ConfigProblem>>);
    let checks = StoredValue::new(0_u64);
    Effect::new(move |_| {
        let config = config();
        checks.update_value(|n| *n += 1);
        let this_check = checks.get_value();
        spawn_local(async move {
            let found = api::check_config(&config).await;
            if checks.get_value() == this_check {
                // If the check itself fails, saving reports why.
                problems.set(Some(found.unwrap_or_default()));
            }
        });
    });
    let checked = move || problems.with(Option::is_some);
    let current_problems = move || problems.get().unwrap_or_default();
    let first_run = current.is_none();
    let unchanged = move || current.as_ref() == Some(&config());
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let config = config();
        saving.set(true);
        spawn_local(async move {
            match api::save_config(&config).await {
                Ok(()) => {
                    error.set(None);
                    // The form may be gone by now (another tab was chosen).
                    on_saved.try_run(());
                }
                Err(message) => error.set(Some(message)),
            }
            saving.set(false);
        });
    };

    let found_note = match found.len() {
        0 => Some(view! {
            <p class="muted">
                "GTA: San Andreas wasn't found in your Steam libraries. Choose the folder it is installed in."
            </p>
        }
            .into_any()),
        1 => None,
        _ => Some(view! {
            <div class="choices">
                <p class="muted">"More than one copy was found. Choose one:"</p>
                {found
                    .into_iter()
                    .map(|dir| {
                        let dir = dir.display().to_string();
                        let chosen = dir.clone();
                        view! {
                            <button type="button" class="link" on:click=move |_| game_dir.set(chosen.clone())>
                                {dir}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        }
            .into_any()),
    };

    view! {
        <form class="setup" on:submit=save>
            {form.notice.map(|notice| view! { <p class="notice">{notice}</p> })}
            {move || blocked.get().map(|reason| view! { <p class="notice">{reason}</p> })}
            <FolderField
                label="Game folder"
                help="The folder GTA: San Andreas is installed in, which holds gta-sa.exe."
                picker_title="Choose the GTA: San Andreas folder"
                value=game_dir
                problems=Signal::derive(move || messages_for(&current_problems(), ConfigField::GameDir))
            />
            {found_note}
            <FolderField
                label="SAMML folder"
                help="Where SAMML keeps your mods and profiles. Back up this one folder to keep everything. It is created if it doesn't exist."
                picker_title="Choose the folder for SAMML's mods and profiles"
                value=samml_dir
                problems=Signal::derive(move || messages_for(&current_problems(), ConfigField::SammlDir))
            />
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <button
                type="submit"
                disabled=move || {
                    saving.get() || !checked() || !current_problems().is_empty()
                        || blocked.get().is_some() || unchanged()
                }
            >
                {submit_label}
            </button>
        </form>
        {first_run
            .then(|| {
                view! {
                    <FirstImport
                        config=Signal::derive(config)
                        ready=Signal::derive(move || {
                            checked() && current_problems().is_empty() && !saving.get()
                        })
                        on_imported=on_saved
                    />
                }
            })}
    }
}

/// A folder setting: a text box, a button that opens the folder picker,
/// and the setting's problems.
#[component]
fn FolderField(
    label: &'static str,
    help: &'static str,
    picker_title: &'static str,
    value: RwSignal<String>,
    problems: Signal<Vec<String>>,
) -> impl IntoView {
    let browse_error = RwSignal::new(None::<String>);
    let browse = move |_| {
        let start = value.get_untracked();
        spawn_local(async move {
            match api::pick_folder(picker_title, &start).await {
                Ok(Some(dir)) => value.set(dir.display().to_string()),
                Ok(None) => {}
                Err(error) => browse_error.set(Some(error)),
            }
        });
    };
    view! {
        <div class="field">
            <label>
                <span class="label">{label}</span>
                <span class="help">{help}</span>
                <span class="row">
                    <input
                        type="text"
                        spellcheck="false"
                        prop:value=move || value.get()
                        on:input=move |event| value.set(event_target_value(&event))
                    />
                    <button type="button" on:click=browse>
                        "Browse…"
                    </button>
                </span>
            </label>
            <ul class="problems">
                {move || {
                    problems
                        .get()
                        .into_iter()
                        .chain(browse_error.get())
                        .map(|problem| view! { <li>{problem}</li> })
                        .collect_view()
                }}
            </ul>
        </div>
    }
}

/// The form's starting values: the existing config if it can be read, or
/// else the suggestion.
pub fn initial_form(status: &ConfigStatus, suggestion: &ConfigSuggestion) -> SetupForm {
    let from_suggestion = |notice| SetupForm {
        game_dir: suggestion
            .game_dir
            .as_ref()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default(),
        samml_dir: suggestion.samml_dir.display().to_string(),
        steam_app_id: Some(suggestion.steam_app_id),
        notice,
    };
    let from_config = |config: &AppConfig, notice| SetupForm {
        game_dir: config.game_dir.display().to_string(),
        samml_dir: config.samml_dir.display().to_string(),
        steam_app_id: config.steam_app_id,
        notice,
    };
    match status {
        ConfigStatus::Missing => from_suggestion(None),
        ConfigStatus::Broken { reason } => from_suggestion(Some(format!(
            "The config file can't be used, so SAMML needs setting up again. Saving replaces it. ({reason})"
        ))),
        ConfigStatus::NeedsAttention { config, .. } => from_config(
            config,
            Some("Some of SAMML's folders can't be used any more. Fix them to carry on.".into()),
        ),
        ConfigStatus::Ready { config } => from_config(config, None),
    }
}

/// The config the form describes. Surrounding spaces are ignored.
fn to_config(game_dir: &str, samml_dir: &str, steam_app_id: Option<u32>) -> AppConfig {
    AppConfig {
        game_dir: game_dir.trim().into(),
        samml_dir: samml_dir.trim().into(),
        steam_app_id,
    }
}

/// The messages of the problems about `field`.
fn messages_for(problems: &[ConfigProblem], field: ConfigField) -> Vec<String> {
    problems
        .iter()
        .filter(|problem| problem.field == field)
        .map(|problem| problem.message.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suggestion(game_dir: Option<&str>) -> ConfigSuggestion {
        ConfigSuggestion {
            game_dir: game_dir.map(PathBuf::from),
            found_game_dirs: game_dir.into_iter().map(PathBuf::from).collect(),
            samml_dir: "/home/player/.local/share/samml".into(),
            steam_app_id: 12120,
        }
    }

    fn config() -> AppConfig {
        AppConfig {
            game_dir: "/games/gta".into(),
            samml_dir: "/data/samml".into(),
            steam_app_id: None,
        }
    }

    #[test]
    fn the_first_run_starts_from_the_suggestion() {
        let form = initial_form(&ConfigStatus::Missing, &suggestion(Some("/steam/gta")));

        assert_eq!(
            form,
            SetupForm {
                game_dir: "/steam/gta".into(),
                samml_dir: "/home/player/.local/share/samml".into(),
                steam_app_id: Some(12120),
                notice: None,
            }
        );
    }

    #[test]
    fn a_game_that_was_not_found_leaves_the_field_empty() {
        let form = initial_form(&ConfigStatus::Missing, &suggestion(None));
        assert_eq!(form.game_dir, "");
    }

    #[test]
    fn a_broken_config_starts_from_the_suggestion_and_says_why() {
        let status = ConfigStatus::Broken {
            reason: "not JSON".into(),
        };

        let form = initial_form(&status, &suggestion(Some("/steam/gta")));

        assert_eq!(form.game_dir, "/steam/gta");
        assert!(form.notice.unwrap().contains("not JSON"));
    }

    #[test]
    fn a_config_needing_attention_keeps_its_values() {
        let status = ConfigStatus::NeedsAttention {
            config: config(),
            problems: vec![],
        };

        let form = initial_form(&status, &suggestion(Some("/steam/gta")));

        assert_eq!(form.game_dir, "/games/gta");
        assert_eq!(form.samml_dir, "/data/samml");
        assert_eq!(form.steam_app_id, None);
        assert!(form.notice.is_some());
    }

    #[test]
    fn the_config_ignores_surrounding_spaces() {
        let config = to_config("  /games/gta ", "/data/samml\n", Some(12120));

        assert_eq!(config.game_dir, PathBuf::from("/games/gta"));
        assert_eq!(config.samml_dir, PathBuf::from("/data/samml"));
        assert_eq!(config.steam_app_id, Some(12120));
    }

    #[test]
    fn problems_are_shown_with_their_setting() {
        let problems = [
            ConfigProblem {
                field: ConfigField::GameDir,
                message: "not found".into(),
            },
            ConfigProblem {
                field: ConfigField::SammlDir,
                message: "inside the game folder".into(),
            },
        ];

        assert_eq!(messages_for(&problems, ConfigField::GameDir), ["not found"]);
        assert_eq!(
            messages_for(&problems, ConfigField::SammlDir),
            ["inside the game folder"]
        );
    }
}
