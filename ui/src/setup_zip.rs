//! Exporting and importing the whole setup, on the settings screen.
//!
//! Export asks where to save the zip and writes every mod and profile into
//! it. If a profile is in the game, the backend takes it out first (so its
//! saves and the files made while playing go in) and puts it back; the
//! message afterwards says so. Import asks for a zip and an empty folder,
//! unpacks the zip there, and switches SAMML to that folder, like saving
//! other folders above; the screen then reloads its form. It waits for the
//! same things as changing the folders (`blocked`), which the form above
//! already explains.
//!
//! On the setup screen, `FirstImport` sets SAMML up from a zip instead (a
//! line under the main button, since most players start empty): it
//! is unpacked into the SAMML folder chosen in the form, which must be
//! missing or empty, and the form's game folder is used.

use crate::api;
use crate::import_form::{Copies, CopyProgress, ProgressWords, size_text};
use crate::widgets::{Hint, shown};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{AppConfig, ImportProgress, SetupExport, SetupImport, TakenOut};
use std::path::{Path, PathBuf};

const EXPORTING: ProgressWords = ProgressWords {
    doing: "Exporting",
    done: "Exported",
};

const UNPACKING: ProgressWords = ProgressWords {
    doing: "Unpacking",
    done: "Unpacked",
};

/// What exporting does.
const EXPORT_HELP: &str = "Export puts all your mods and profiles, with each profile's game saves and the files kept from playing, into one zip. If a profile is in the game, SAMML takes it out for the export and puts it back afterwards.";

/// What importing does once SAMML is set up.
const IMPORT_HELP: &str = "Import unpacks such a zip into an empty folder and switches SAMML to it. The SAMML folder you use now stays as it is, so you can switch back to it under Folders.";

/// What importing does on the setup screen.
const FIRST_IMPORT_HELP: &str = "Import a setup exported from SAMML, say on another computer, instead of starting empty. It goes into the SAMML folder above, which must be empty or not exist yet, and uses the game folder above.";

/// Which of the two is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Running {
    Export,
    Import,
}

/// What the last export or import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Outcome {
    /// What went well.
    done: Option<String>,
    /// What was left out of an export.
    skipped: Vec<String>,
    /// What went wrong.
    error: Option<String>,
}

/// The export and import buttons, with their progress and what they did.
/// `samml_dir` is the SAMML folder in use, where the folder picker starts;
/// `on_imported` runs once SAMML has switched to an imported setup.
#[component]
pub fn SetupZip(
    samml_dir: Signal<Option<PathBuf>>,
    blocked: Signal<Option<String>>,
    on_imported: Callback<()>,
) -> impl IntoView {
    let copies = Copies::get();
    let running = RwSignal::new(None::<Running>);
    let progress = RwSignal::new(None::<ImportProgress>);
    let outcome = RwSignal::new(Outcome::default());

    let export = move |_| {
        spawn_local(async move {
            let name = export_file_name(&js_sys::Date::new_0());
            let dest = match api::pick_export_file("Export the setup", &name).await {
                Ok(Some(dest)) => dest,
                Ok(None) => return,
                Err(error) => {
                    outcome.set(failed(error));
                    return;
                }
            };
            outcome.set(Outcome::default());
            progress.set(None);
            running.set(Some(Running::Export));
            let result = api::export_setup(&dest, move |p| {
                progress.try_set(Some(p));
            })
            .await;
            running.try_set(None);
            outcome.try_set(match result {
                Ok(report) => exported(&dest, &report),
                Err(error) => failed(error),
            });
        });
    };

    let import = move |_| {
        spawn_local(async move {
            let zip = match api::pick_setup_zip("Choose a setup zip to import").await {
                Ok(Some(zip)) => zip,
                Ok(None) => return,
                Err(error) => {
                    outcome.try_set(failed(error));
                    return;
                }
            };
            let start = samml_dir
                .try_get_untracked()
                .flatten()
                .and_then(|dir| dir.parent().map(Path::to_path_buf))
                .map(|dir| dir.display().to_string())
                .unwrap_or_default();
            let title = "Choose an empty folder for the imported setup";
            let target = match api::pick_folder(title, &start).await {
                Ok(Some(target)) => target,
                Ok(None) => return,
                Err(error) => {
                    outcome.try_set(failed(error));
                    return;
                }
            };
            outcome.try_set(Outcome::default());
            progress.try_set(None);
            running.try_set(Some(Running::Import));
            let result = api::import_setup(&zip, &target, move |p| {
                progress.try_set(Some(p));
            })
            .await;
            running.try_set(None);
            match result {
                Ok(report) => {
                    outcome.try_set(Outcome {
                        done: Some(imported_text(&report)),
                        ..Outcome::default()
                    });
                    on_imported.try_run(());
                }
                Err(error) => {
                    outcome.try_set(failed(error));
                }
            }
        });
    };

    let busy = move || running.get().is_some();
    view! {
        <section class="settings-card">
            <h3>"Backup"</h3>
            <div class="setting-rows">
                <div class="setting-row">
                    <div class="setting-main">
                        <span class="label">"Export" <Hint text=EXPORT_HELP /></span>
                        <span class="muted">"All your mods and profiles, in one zip."</span>
                    </div>
                    <button on:click=export disabled=move || busy() || copies.running()>
                        "Export setup…"
                    </button>
                </div>
                <div class="setting-row">
                    <div class="setting-main">
                        <span class="label">"Import" <Hint text=IMPORT_HELP /></span>
                        <span class="muted">"Switch to a setup from such a zip."</span>
                    </div>
                    <button on:click=import disabled=move || busy() || blocked.get().is_some()>
                        "Import setup…"
                    </button>
                </div>
            </div>
            {move || {
                (blocked.get().is_some() && !busy())
                    .then(|| {
                        view! {
                            <p class="help">
                                "Import switches to another SAMML folder, so it waits for the same reason as changing the folders."
                            </p>
                        }
                    })
            }}
            {move || {
                copies
                    .running()
                    .then(|| {
                        view! {
                            <p class="help">
                                "Export waits until the files being copied into the library are in."
                            </p>
                        }
                    })
            }}
            {move || {
                running
                    .get()
                    .map(|which| {
                        let words = match which {
                            Running::Export => EXPORTING,
                            Running::Import => UNPACKING,
                        };
                        view! { <CopyProgress progress words /> }
                    })
            }}
            {move || {
                let Outcome { done, skipped, error } = outcome.get();
                view! {
                    {done
                        .map(|text| {
                            let skipped = (!skipped.is_empty())
                                .then(|| {
                                    view! {
                                        <p>
                                            "Left out, as they are neither files nor folders, or their names aren't valid text:"
                                        </p>
                                        <ul class="paths">
                                            {shown(&skipped)
                                                .into_iter()
                                                .map(|line| view! { <li>{line}</li> })
                                                .collect_view()}
                                        </ul>
                                    }
                                });
                            view! {
                                <div class="done">
                                    <p>{text}</p>
                                    {skipped}
                                </div>
                            }
                        })}
                    {error.map(|error| view! { <p class="error">{error}</p> })}
                }
            }}
        </section>
    }
}

/// Setting SAMML up from a setup zip, under the setup form: `config` is
/// the form's, whose SAMML folder the zip is unpacked into, and `ready`
/// says whether the form's folders can be used. `on_imported` runs once
/// SAMML is set up.
#[component]
pub fn FirstImport(
    config: Signal<AppConfig>,
    ready: Signal<bool>,
    on_imported: Callback<()>,
) -> impl IntoView {
    let running = RwSignal::new(false);
    let progress = RwSignal::new(None::<ImportProgress>);
    let error = RwSignal::new(None::<String>);
    let import = move |_| {
        let config = config.get_untracked();
        spawn_local(async move {
            let zip = match api::pick_setup_zip("Choose a setup zip to import").await {
                Ok(Some(zip)) => zip,
                Ok(None) => return,
                Err(message) => {
                    error.try_set(Some(message));
                    return;
                }
            };
            error.try_set(None);
            progress.try_set(None);
            running.try_set(true);
            let result = api::import_first_setup(&config, &zip, move |p| {
                progress.try_set(Some(p));
            })
            .await;
            running.try_set(false);
            match result {
                Ok(_) => {
                    on_imported.try_run(());
                }
                Err(message) => {
                    error.try_set(Some(message));
                }
            }
        });
    };
    view! {
        <div class="first-import">
            <p>
                <span class="muted">"Have a SAMML backup? "</span>
                <button
                    type="button"
                    class="link"
                    on:click=import
                    disabled=move || running.get() || !ready.get()
                >
                    "Import it…"
                </button>
                <Hint text=FIRST_IMPORT_HELP />
            </p>
            {move || running.get().then(|| view! { <CopyProgress progress words=UNPACKING /> })}
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
        </div>
    }
}

/// The name the save dialog suggests, with today's date:
/// `samml-setup-2026-12-20.zip`.
fn export_file_name(today: &js_sys::Date) -> String {
    file_name_for(
        today.get_full_year(),
        today.get_month() + 1,
        today.get_date(),
    )
}

fn file_name_for(year: u32, month: u32, day: u32) -> String {
    format!("samml-setup-{year:04}-{month:02}-{day:02}.zip")
}

fn failed(error: String) -> Outcome {
    Outcome {
        error: Some(error),
        ..Outcome::default()
    }
}

/// What an export did: what went into the zip, the profile it took out of
/// the game and put back, and what it left out.
fn exported(dest: &Path, report: &SetupExport) -> Outcome {
    let files = match report.files {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    let mut done = format!(
        "Exported {files} ({}) to {}.",
        size_text(report.bytes),
        dest.display()
    );
    let mut error = None;
    if let Some(taken_out) = &report.taken_out {
        let (text, is_problem) = taken_out_text(taken_out);
        if is_problem {
            error = Some(text);
        } else {
            done = format!("{done} {text}");
        }
    }
    Outcome {
        done: Some(done),
        skipped: report.skipped.clone(),
        error,
    }
}

/// What happened to the profile that was in the game, and whether that
/// is a problem.
fn taken_out_text(taken_out: &TakenOut) -> (String, bool) {
    let first = format!(
        "\u{201c}{}\u{201d} was in the game, so SAMML took it out first, to put its saves and \
         the files made while playing into the zip,",
        taken_out.name
    );
    match &taken_out.put_back_error {
        None => (format!("{first} and then put it back."), false),
        Some(error) => (
            format!(
                "{first} but couldn't put it back: {error}. It is no longer in the game; \
                 it goes back in the next time you play it."
            ),
            true,
        ),
    }
}

/// What an import did.
fn imported_text(report: &SetupImport) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let text = format!(
        "Imported {} and {} into {}. SAMML uses that folder now.",
        count(report.mods, "mod", "mods"),
        count(report.profiles, "profile", "profiles"),
        report.samml_dir.display(),
    );
    match &report.previous_samml_dir {
        Some(previous) => format!(
            "{text} The folder used before, {}, is as it was.",
            previous.display()
        ),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suggested_name_has_the_date() {
        assert_eq!(file_name_for(2026, 1, 5), "samml-setup-2026-01-05.zip");
        assert_eq!(file_name_for(2026, 12, 20), "samml-setup-2026-12-20.zip");
    }

    #[test]
    fn an_export_says_what_went_into_the_zip() {
        let report = SetupExport {
            files: 12,
            bytes: 3_400,
            skipped: vec!["staging/Mod/link".into()],
            taken_out: None,
        };

        let outcome = exported(Path::new("/home/me/setup.zip"), &report);

        assert_eq!(
            outcome.done.as_deref(),
            Some("Exported 12 files (3.4 kB) to /home/me/setup.zip.")
        );
        assert_eq!(outcome.skipped, ["staging/Mod/link"]);
        assert_eq!(outcome.error, None);
    }

    #[test]
    fn an_export_says_it_took_the_profile_out_and_put_it_back() {
        let mut report = SetupExport {
            files: 1,
            bytes: 1,
            skipped: vec![],
            taken_out: Some(TakenOut {
                name: "Vanilla Plus".into(),
                put_back_error: None,
            }),
        };

        let outcome = exported(Path::new("/s.zip"), &report);

        assert_eq!(
            outcome.done.as_deref(),
            Some(
                "Exported 1 file (1 byte) to /s.zip. \u{201c}Vanilla Plus\u{201d} was in the \
                 game, so SAMML took it out first, to put its saves and the files made while \
                 playing into the zip, and then put it back."
            )
        );
        assert_eq!(outcome.error, None);

        report.taken_out.as_mut().unwrap().put_back_error = Some("disk full".into());
        let outcome = exported(Path::new("/s.zip"), &report);

        assert_eq!(
            outcome.done.as_deref(),
            Some("Exported 1 file (1 byte) to /s.zip.")
        );
        let error = outcome.error.unwrap();
        assert!(
            error.ends_with(
                "but couldn't put it back: disk full. It is no longer in the game; it goes \
                 back in the next time you play it."
            ),
            "{error}"
        );
    }

    #[test]
    fn an_import_says_what_it_brought_and_where() {
        let report = SetupImport {
            samml_dir: "/new".into(),
            previous_samml_dir: Some("/old".into()),
            mods: 1,
            profiles: 2,
        };

        assert_eq!(
            imported_text(&report),
            "Imported 1 mod and 2 profiles into /new. SAMML uses that folder now. The folder \
             used before, /old, is as it was."
        );
        let first = SetupImport {
            previous_samml_dir: None,
            ..report
        };
        assert_eq!(
            imported_text(&first),
            "Imported 1 mod and 2 profiles into /new. SAMML uses that folder now."
        );
    }
}
