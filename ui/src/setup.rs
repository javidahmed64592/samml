//! The setup screen: choosing the game folder and the SAMML folder, on
//! first run or when the config can't be used. It is the first thing a new
//! player sees, so it stands on its own, without the side menu: SAMML's
//! mark and name and one line on what it does, above the form. The form is
//! also the settings screen's (`settings`).
//!
//! Each folder is a row that shows the folder, with a tick once it is
//! checked and fine, and a Change button that opens a text box and the
//! folder picker. A game found in a Steam library reads as found; several
//! copies are offered as choices. A folder that is empty or has a problem
//! opens by itself.
//!
//! The form starts from the config if there is a readable one, or else
//! from the backend's suggestion (the game found in a Steam library, and
//! the standard SAMML folder). Problems are checked by the backend as the
//! player types and shown next to the field they are about; saving is
//! refused while there are any. On first run, the form also offers to set
//! SAMML up from an exported setup zip (`setup_zip::FirstImport`), into
//! the SAMML folder chosen in it, as a quieter choice under the main one.

use crate::api;
use crate::icons::{Icon, icon};
use crate::setup_zip::FirstImport;
use crate::widgets::Hint;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{AppConfig, ConfigField, ConfigProblem, ConfigStatus, ConfigSuggestion};
use std::path::PathBuf;

/// What SAMML does, in one line, under its name on the setup screen.
const TAGLINE: &str =
    "Your GTA: San Andreas mods in one library, and profiles that choose which go into the game.";

/// What the game folder is.
const GAME_HELP: &str = "The folder GTA: San Andreas is installed in, which holds gta-sa.exe.";

/// What the SAMML folder is.
const SAMML_HELP: &str = "Where SAMML keeps your mods and profiles. Back up this one folder to keep everything. It is created if it doesn't exist.";

/// Said when the game wasn't found in any Steam library.
const NOT_FOUND: &str =
    "GTA: San Andreas wasn't found in your Steam libraries. Choose the folder it is installed in.";

/// The setup form's values, as the player edits them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupForm {
    game_dir: String,
    samml_dir: String,
    steam_app_id: Option<u32>,
    /// Why setup is shown, if it isn't the first run.
    notice: Option<String>,
}

/// The setup screen, the first thing a new player sees: SAMML's mark and
/// name, what it does, and its two folders. `on_saved` runs once the
/// config is saved.
#[component]
pub fn Setup(status: ConfigStatus, on_saved: Callback<()>) -> impl IntoView {
    let suggestion = LocalResource::new(api::suggest_config);
    let submit_label = submit_label(&status);
    view! {
        <div class="welcome">
            <header class="page-header welcome-header">
                <div class="page-title">
                    <h1 class="welcome-brand">
                        <span class="brand-mark" aria-hidden="true">
                            "SA"
                        </span>
                        "SAMML"
                    </h1>
                </div>
                <div class="page-art" aria-hidden="true"></div>
            </header>
            <main class="welcome-body">
                <p class="tagline">{TAGLINE}</p>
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
                                        <FolderForm form found submit_label current=None on_saved />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                            })
                    }}
                </Transition>
            </main>
        </div>
    }
}

/// The form itself, once its starting values are known: one row per
/// folder, showing it with a Change button until it is changed or has a
/// problem. On first run, a game found in a Steam library reads as found,
/// and several copies are offered as choices. `current` is the config SAMML runs with, if it is running:
/// then Save and Cancel show only once something has changed, and Cancel
/// puts the folders back. While `blocked` gives a reason, it is shown and
/// saving waits.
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
            if checks.try_get_value() == Some(this_check) {
                // If the check itself fails, saving reports why.
                problems.try_set(Some(found.unwrap_or_default()));
            }
        });
    });
    let checked = Signal::derive(move || problems.with(Option::is_some));
    let current_problems = move || problems.get().unwrap_or_default();
    let first_run = current.is_none();
    let current = StoredValue::new(current);
    let unchanged = move || current.with_value(|current| current.as_ref() == Some(&config()));
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let editing_game = RwSignal::new(false);
    let editing_samml = RwSignal::new(false);

    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let config = config();
        saving.set(true);
        spawn_local(async move {
            match api::save_config(&config).await {
                Ok(()) => {
                    error.try_set(None);
                    // The form may be gone by now (another tab was chosen).
                    on_saved.try_run(());
                }
                Err(message) => {
                    error.try_set(Some(message));
                }
            }
            saving.try_set(false);
        });
    };
    let cancel = move |_| {
        if let Some(config) = current.get_value() {
            game_dir.set(config.game_dir.display().to_string());
            samml_dir.set(config.samml_dir.display().to_string());
        }
        editing_game.set(false);
        editing_samml.set(false);
        error.set(None);
    };
    let can_save = move || {
        !saving.get()
            && checked.get()
            && current_problems().is_empty()
            && blocked.get().is_none()
            && !unchanged()
    };
    // What was found in Steam libraries is news only on first run; in
    // settings, the game folder is the one in use.
    let found = if first_run { found } else { Vec::new() };
    let found_label = first_run.then_some("GTA: San Andreas found");
    let missing_note = (first_run && found.is_empty()).then_some(NOT_FOUND);

    view! {
        <form class="setup" on:submit=save>
            {form.notice.map(|notice| view! { <p class="notice">{notice}</p> })}
            {move || blocked.get().map(|reason| view! { <p class="notice">{reason}</p> })}
            <div class="setting-rows">
                <FolderField
                    label="Game folder"
                    found_label
                    help=GAME_HELP
                    picker_title="Choose the GTA: San Andreas folder"
                    value=game_dir
                    editing=editing_game
                    checked
                    problems=Signal::derive(move || messages_for(&current_problems(), ConfigField::GameDir))
                    found
                    missing_note
                />
                <FolderField
                    label="SAMML folder"
                    help=SAMML_HELP
                    picker_title="Choose the folder for SAMML's mods and profiles"
                    value=samml_dir
                    editing=editing_samml
                    checked
                    problems=Signal::derive(move || messages_for(&current_problems(), ConfigField::SammlDir))
                />
            </div>
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            {if first_run {
                view! {
                    <div class="setup-end">
                        <button type="submit" class="big-action" disabled=move || !can_save()>
                            {icon(Icon::Star, 18)}
                            <span>{submit_label}</span>
                        </button>
                    </div>
                }
                    .into_any()
            } else {
                view! {
                    <Show when=move || !unchanged()>
                        <div class="setup-end">
                            <span class="actions">
                                <button type="submit" disabled=move || !can_save()>
                                    {submit_label}
                                </button>
                                <button type="button" on:click=cancel>
                                    "Cancel"
                                </button>
                            </span>
                        </div>
                    </Show>
                }
                    .into_any()
            }}
        </form>
        {first_run
            .then(|| {
                view! {
                    <FirstImport
                        config=Signal::derive(config)
                        ready=Signal::derive(move || {
                            checked.get() && current_problems().is_empty() && !saving.get()
                        })
                        on_imported=on_saved
                    />
                }
            })}
    }
}

/// A folder setting, as a row: the folder with a tick once it is checked
/// and fine, and a Change button; or, once Change is pressed (`editing`),
/// while the folder is empty, or while it has problems, a text box with a
/// button that opens the folder picker, and the problems.
///
/// With `found` (the copies of the game found in Steam libraries), a folder
/// that is one of them is shown as `found_label`, and several copies are
/// offered as choices. `missing_note` says what to do when there is
/// nothing found to show.
#[component]
fn FolderField(
    label: &'static str,
    #[prop(optional_no_strip)] found_label: Option<&'static str>,
    help: &'static str,
    picker_title: &'static str,
    value: RwSignal<String>,
    editing: RwSignal<bool>,
    checked: Signal<bool>,
    problems: Signal<Vec<String>>,
    #[prop(optional)] found: Vec<PathBuf>,
    #[prop(optional_no_strip)] missing_note: Option<&'static str>,
) -> impl IntoView {
    let browse_error = RwSignal::new(None::<String>);
    let browse = move |_| {
        let start = value.get_untracked();
        spawn_local(async move {
            match api::pick_folder(picker_title, &start).await {
                Ok(Some(dir)) => {
                    value.try_set(dir.display().to_string());
                    editing.try_set(true);
                }
                Ok(None) => {}
                Err(error) => {
                    browse_error.try_set(Some(error));
                }
            }
        });
    };
    let found: Vec<String> = found.iter().map(|dir| dir.display().to_string()).collect();
    let found = StoredValue::new(found);
    let all_problems = move || {
        problems
            .get()
            .into_iter()
            .chain(browse_error.get())
            .collect::<Vec<_>>()
    };
    // A memo, so typing doesn't rebuild the row (which would take the focus
    // from the text box). Typing or browsing in it keeps it open, so it
    // doesn't close under the player's hands when what they type becomes
    // fine; a row opened only by a passing problem (the other folder
    // half-typed) closes again.
    let open = Memo::new(move |_| {
        editing.get()
            || value.with(|v| v.trim().is_empty())
            || (checked.get() && !all_problems().is_empty())
    });
    let is_found =
        move || found.with_value(|found| value.with(|v| found.iter().any(|f| f == v.trim())));
    let title = move || match found_label {
        Some(found_label) if is_found() => found_label,
        _ => label,
    };
    let fine = move || checked.get() && all_problems().is_empty();

    view! {
        <div class="setting-row" class:open=open>
            {move || {
                if open.get() {
                    view! {
                        <div class="setting-main">
                            <span class="label">{label} <Hint text=help /></span>
                            <span class="row">
                                <input
                                    type="text"
                                    spellcheck="false"
                                    aria-label=label
                                    prop:value=move || value.get()
                                    on:input=move |event| {
                                        if !editing.get_untracked() {
                                            editing.set(true);
                                        }
                                        value.set(event_target_value(&event));
                                    }
                                />
                                <button type="button" on:click=browse>
                                    "Browse…"
                                </button>
                            </span>
                            {move || {
                                (missing_note.is_some() && !is_found())
                                    .then(|| view! { <p class="muted">{missing_note}</p> })
                            }}
                            <ul class="problems">
                                // An empty folder is said above (or is plain
                                // to see) and keeps the button off.
                                {move || {
                                    let empty = value.with(|v| v.trim().is_empty());
                                    (!empty).then(all_problems).unwrap_or_default()
                                        .into_iter()
                                        .map(|problem| view! { <li>{problem}</li> })
                                        .collect_view()
                                }}
                            </ul>
                        </div>
                    }
                        .into_any()
                } else {
                    let copies = found.get_value();
                    view! {
                        <span class="setting-mark" class:fine=fine aria-hidden="true">
                            {icon(Icon::Check, 18)}
                        </span>
                        <div class="setting-main">
                            <span class="label">{title} <Hint text=help /></span>
                            {if copies.len() > 1 {
                                view! {
                                    <p class="muted">"More than one copy was found. Choose one:"</p>
                                    <div class="choices-group">
                                        {copies
                                            .into_iter()
                                            .map(|dir| {
                                                let chosen = dir.clone();
                                                let this = dir.clone();
                                                view! {
                                                    <label class="option one-line" class:chosen={move || value.with(|v| v.trim() == this)}>
                                                        <input
                                                            type="radio"
                                                            name=label
                                                            prop:checked={
                                                                let dir = dir.clone();
                                                                move || value.with(|v| v.trim() == dir)
                                                            }
                                                            on:change=move |_| value.set(chosen.clone())
                                                        />
                                                        <span class="path">{dir.clone()}</span>
                                                    </label>
                                                }
                                            })
                                            .collect_view()}
                                    </div>
                                }
                                    .into_any()
                            } else {
                                view! { <span class="path">{move || value.get()}</span> }.into_any()
                            }}
                        </div>
                        <button type="button" on:click=move |_| editing.set(true)>
                            "Change"
                        </button>
                    }
                        .into_any()
                }
            }}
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

/// What setup's button says: getting started on the first run, and
/// carrying on when the config needs fixing.
fn submit_label(status: &ConfigStatus) -> &'static str {
    match status {
        ConfigStatus::Missing => "Get started",
        _ => "Save and continue",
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
    fn only_the_first_run_gets_started() {
        assert_eq!(submit_label(&ConfigStatus::Missing), "Get started");
        let broken = ConfigStatus::Broken {
            reason: "not JSON".into(),
        };
        assert_eq!(submit_label(&broken), "Save and continue");
        let attention = ConfigStatus::NeedsAttention {
            config: config(),
            problems: vec![],
        };
        assert_eq!(submit_label(&attention), "Save and continue");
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
