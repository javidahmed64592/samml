//! Adding a new mod to the library, and adding files to a mod that is
//! already there.
//!
//! The player chooses files and folders with the system's picker or drops
//! them onto the window (`file_drop`), which a drop zone at the top of the
//! form invites; only their paths reach the app, which copies them on the
//! Rust side. The rest of the new mod form shows once something is chosen. Before anything is copied the form
//! says what each item holds, and when adding to a mod, which of its files
//! would be replaced, asking before replacing them.
//!
//! A chosen zip, `.7z` or `.rar` is unpacked by the app first and is then
//! the folder it was unpacked to (its one folder, if everything in it is in
//! one), so a mod downloaded as an archive is added like one downloaded as
//! a folder.
//!
//! A new mod's custom rules are chosen in the same form, browsing the
//! chosen files before anything is copied, so a mod is added with its
//! rules in one go and cancelling adds nothing.
//!
//! What is chosen makes one mod, except that several folders (and nothing
//! else) can instead make one mod each, named after its folder; their names
//! are checked together before anything is copied. Whatever several items
//! will make is said in the form before adding.
//!
//! While files are copied, the form shows how far the copy has got. A copy
//! goes on if the player leaves the form or the screen meanwhile, so what
//! runs after an answer arrives, and each progress report, uses the `try_`
//! calls, which do nothing once the form is gone instead of panicking.

use crate::api;
use crate::file_drop::FileDrop;
use crate::icons::{Icon, icon};
use crate::rule_editor::{
    Browse, CUSTOM_HELP, DEPLOYMENT_HELP, GAME_FOLDER_HELP, Kind, RuleList, RuleRows, choice,
    modloader_help, option_card,
};
use crate::rules::{Deployment, RuleForm};
use crate::widgets::{Hint, problem_sentence};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{
    ConflictPolicy, ImportPreview, ImportProgress, ImportReport, ImportSource, Placement,
};
use std::path::PathBuf;

/// How many copies into the library are running, in the whole window.
/// Deploying waits until there are none, so it never links a mod that is
/// still being copied.
#[derive(Clone, Copy)]
pub struct Copies(RwSignal<u32>);

impl Copies {
    /// Makes the count available to every screen.
    pub fn provide() {
        provide_context(Copies(RwSignal::new(0)));
    }

    /// The window's count.
    pub fn get() -> Self {
        expect_context()
    }

    /// True while any copy is running.
    pub fn running(&self) -> bool {
        self.0.get() > 0
    }

    /// Counts a copy until the returned guard is dropped.
    fn start(&self) -> CopyGuard {
        self.0.update(|n| *n += 1);
        CopyGuard(self.0)
    }
}

/// A running copy, counted in [`Copies`] until dropped.
struct CopyGuard(RwSignal<u32>);

impl Drop for CopyGuard {
    fn drop(&mut self) {
        self.0.try_update(|n| *n = n.saturating_sub(1));
    }
}

/// What "Add mod" added, and what it couldn't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Added {
    /// The names of the mods added.
    pub names: Vec<String>,
    /// Why each mod that wasn't added wasn't, as sentences.
    pub failed: Vec<String>,
}

/// One of several chosen folders, becoming a mod of its own.
#[derive(Clone)]
struct FolderMod {
    path: PathBuf,
    folder: String,
    name: RwSignal<String>,
}

/// The form for a new mod, or for one mod per chosen folder. `on_added`
/// gets what it added, once at least one mod is in.
#[component]
pub fn AddMod(on_added: Callback<Added>, on_cancel: Callback<()>) -> impl IntoView {
    let sources = RwSignal::new(Vec::<ImportSource>::new());
    let placement = RwSignal::new(Placement::Contents);
    let name = RwSignal::new(String::new());
    let name_edited = RwSignal::new(false);
    let kind = RwSignal::new(Kind::Modloader);
    // With several folders chosen: one mod each (each named after its
    // folder), or one mod holding them all.
    let one_each = RwSignal::new(true);
    let splitting = move || one_each.get() && sources.with(|s| several_folders(s));
    let folder_mods = RwSignal::new(Vec::<FolderMod>::new());
    // Why each of `folder_mods`' names can't be used, in the same order.
    let name_problems = RwSignal::new(Vec::<Option<String>>::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let unpacking = RwSignal::new(0_u32);
    let progress = RwSignal::new(None::<ImportProgress>);
    // Which mod is being added, when there are several.
    let adding = RwSignal::new(None::<String>);
    let copies = Copies::get();
    let rows = RuleRows::new(vec![RuleForm::new()]);
    // Set by an "Add mod" that found the custom rules unfinished.
    let tried = RwSignal::new(false);
    // Items the custom rules name that aren't among the chosen files.
    let missing = RwSignal::new(Vec::<String>::new());
    // What the rule picker browses: the chosen files, laid out as the mod.
    let browse = Signal::derive(move || {
        let chosen = sources.get();
        let placement = placement_for(&chosen, placement.get());
        Browse::Sources(chosen.into_iter().map(|s| s.path).collect(), placement)
    });

    // Checks the custom rules' items against the chosen files whenever
    // either changes; an answer that comes back after a newer question is
    // dropped.
    let asked = StoredValue::new(0_u32);
    Effect::new(move |_| {
        let Browse::Sources(paths, placement) = browse.get() else {
            return;
        };
        let items: Vec<String> = rows
            .forms()
            .iter()
            .filter_map(|form| form.item().map(str::to_string))
            .collect();
        let custom = kind.get() == Kind::Custom;
        asked.update_value(|n| *n += 1);
        let this = asked.get_value();
        if !custom || items.is_empty() || paths.is_empty() {
            if !missing.with_untracked(Vec::is_empty) {
                missing.set(Vec::new());
            }
            return;
        }
        spawn_local(async move {
            let answer = api::missing_from_sources(&paths, placement, &items)
                .await
                .unwrap_or_default();
            if asked.try_get_value() == Some(this) {
                missing.set(answer);
            }
        });
    });
    let no_rules = move || kind.get() == Kind::Custom && rows.forms().is_empty();
    let unfinished = move || kind.get() == Kind::Custom && rows.unfinished(&missing.get());

    // One row per chosen folder, keeping the names already typed. The
    // names belong to the form: made inside the effect, they would be
    // disposed when it next runs, while rows still use them.
    let form_owner = Owner::current().expect("the form has an owner");
    Effect::new(move |_| {
        let chosen = sources.get();
        let mods = if several_folders(&chosen) {
            folder_mods.with_untracked(|old| {
                chosen
                    .iter()
                    .map(|source| FolderMod {
                        path: source.path.clone(),
                        folder: origin(source),
                        name: old
                            .iter()
                            .find(|m| m.path == source.path)
                            .map(|m| m.name)
                            .unwrap_or_else(|| {
                                form_owner.with(|| RwSignal::new(source.name.clone()))
                            }),
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        folder_mods.set(mods);
    });
    // Checks the names together whenever one changes; an answer that comes
    // back after a newer question is dropped.
    let names_asked = StoredValue::new(0_u32);
    Effect::new(move |_| {
        let names: Vec<String> = folder_mods.with(|mods| {
            mods.iter()
                .map(|m| m.name.get().trim().to_string())
                .collect()
        });
        names_asked.update_value(|n| *n += 1);
        let this = names_asked.get_value();
        if names.is_empty() {
            name_problems.set(Vec::new());
            return;
        }
        spawn_local(async move {
            let answer = api::check_new_mod_names(&names).await;
            if names_asked.try_get_value() == Some(this) {
                // A check that fails marks every name with why.
                let problems = answer.unwrap_or_else(|message| vec![Some(message); names.len()]);
                name_problems.try_set(problems);
            }
        });
    });
    let bad_names = move || name_problems.with(|p| p.iter().any(Option::is_some));
    // The same for the one name when the mod isn't split.
    let name_problem = RwSignal::new(None::<String>);
    let name_asked = StoredValue::new(0_u32);
    Effect::new(move |_| {
        let typed = name.get().trim().to_string();
        name_asked.update_value(|n| *n += 1);
        let this = name_asked.get_value();
        if typed.is_empty() || splitting() {
            name_problem.set(None);
            return;
        }
        spawn_local(async move {
            let answer = api::check_new_mod_names(std::slice::from_ref(&typed)).await;
            if name_asked.try_get_value() == Some(this) {
                let problem = match answer {
                    Ok(problems) => problems.into_iter().next().flatten(),
                    Err(message) => Some(message),
                };
                name_problem.try_set(problem);
            }
        });
    });
    // Rules are per mod, so they are set in the library afterwards.
    Effect::new(move |_| {
        if splitting() && kind.get_untracked() == Kind::Custom {
            kind.set(Kind::Modloader);
        }
    });

    // Until the player types a name, it follows what they chose.
    Effect::new(move |_| {
        let suggested = sources.with(|s| suggested_name(s)).unwrap_or_default();
        if !name_edited.get_untracked() {
            name.set(suggested);
        }
    });

    let add_each = move || {
        let mods: Vec<(String, PathBuf)> = folder_mods.with_untracked(|mods| {
            mods.iter()
                .map(|m| (m.name.get_untracked().trim().to_string(), m.path.clone()))
                .collect()
        });
        // One bar for all the mods: each copy's report is added to what
        // the mods before it hold.
        let chosen = sources.get_untracked();
        let held = move |path: &PathBuf| {
            chosen
                .iter()
                .find(|s| &s.path == path)
                .map_or((0, 0), |s| (s.files, s.bytes))
        };
        let sizes: Vec<(usize, u64)> = mods.iter().map(|(_, path)| held(path)).collect();
        let total = (
            sizes.iter().map(|s| s.0).sum::<usize>(),
            sizes.iter().map(|s| s.1).sum::<u64>(),
        );
        let files = match kind.get_untracked() {
            Kind::GameFolder => Deployment::GameFolder.to_files(),
            Kind::Modloader | Kind::Custom => None,
        };
        error.set(None);
        busy.set(true);
        let copy = copies.start();
        progress.set(None);
        spawn_local(async move {
            let mut added = Added::default();
            let count = mods.len();
            let mut before = (0, 0);
            for (index, ((name, path), size)) in mods.into_iter().zip(sizes).enumerate() {
                adding.try_set(Some(format!(
                    "Adding \u{201c}{name}\u{201d}, {} of {count}.",
                    index + 1
                )));
                let report = move |p: ImportProgress| {
                    progress.try_set(Some(ImportProgress {
                        files_done: before.0 + p.files_done,
                        files_total: total.0,
                        bytes_done: before.1 + p.bytes_done,
                        bytes_total: total.1,
                    }));
                };
                let created = api::create_mod(
                    &name,
                    files.as_deref(),
                    &[path],
                    Placement::Contents,
                    report,
                )
                .await;
                before = (before.0 + size.0, before.1 + size.1);
                match created {
                    Ok(_) => added.names.push(name),
                    Err(message) => added
                        .failed
                        .push(format!("\u{201c}{name}\u{201d} wasn't added: {}", message)),
                }
            }
            drop(copy);
            adding.try_set(None);
            if added.names.is_empty() {
                error.try_set(Some(added.failed.join(" ")));
                busy.try_set(false);
            } else {
                let _ = on_added.try_run(added);
            }
        });
    };

    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if untrack(splitting) {
            if untrack(bad_names) {
                tried.set(true);
            } else {
                add_each();
            }
            return;
        }
        if untrack(move || no_rules() || unfinished()) {
            tried.set(true);
            return;
        }
        let chosen = sources.get_untracked();
        let placement = placement_for(&chosen, placement.get_untracked());
        let paths: Vec<PathBuf> = chosen.into_iter().map(|s| s.path).collect();
        let name = name.get_untracked().trim().to_string();
        let kind = kind.get_untracked();
        let files = match kind {
            Kind::Modloader => None,
            Kind::GameFolder => Deployment::GameFolder.to_files(),
            Kind::Custom => Deployment::Custom(rows.forms_untracked()).to_files(),
        };
        busy.set(true);
        progress.set(None);
        let copy = copies.start();
        spawn_local(async move {
            let report = move |p| {
                progress.try_set(Some(p));
            };
            let created = api::create_mod(&name, files.as_deref(), &paths, placement, report).await;
            drop(copy);
            match created {
                Ok(_) => {
                    let _ = on_added.try_run(Added {
                        names: vec![name],
                        failed: Vec::new(),
                    });
                }
                Err(message) => {
                    error.set(Some(problem_sentence(&message)));
                    busy.set(false);
                }
            }
        });
    };
    let ready = move || {
        let named = if splitting() {
            folder_mods.with(|mods| mods.iter().all(|m| !m.name.get().trim().is_empty()))
                && !bad_names()
        } else {
            !name.get().trim().is_empty() && name_problem.with(Option::is_none)
        };
        !busy.get() && unpacking.get() == 0 && !sources.with(Vec::is_empty) && named
    };

    let chosen = move || !sources.with(Vec::is_empty);

    view! {
        <form class="import-form" on:submit=add>
            <Sources sources busy unpacking drop_text="Drop a mod or its .zip, .7z or .rar here" />
            <Show when=chosen>
            {move || {
                sources
                    .with(|s| single_folder(s).map(str::to_string))
                    .map(|folder| {
                        view! {
                            <div class="options">
                                {option_card(
                                    placement,
                                    Placement::Contents,
                                    "placement",
                                    "Use the folder as the mod",
                                    format!("What's inside \u{201c}{folder}\u{201d} becomes the mod."),
                                )}
                                {option_card(
                                    placement,
                                    Placement::Items,
                                    "placement",
                                    "Put the folder inside the mod",
                                    format!("The mod holds \u{201c}{folder}\u{201d} itself."),
                                )}
                            </div>
                        }
                    })
            }}
            {move || {
                sources
                    .with(|s| several_folders(s).then_some(s.len()))
                    .map(|count| {
                        view! {
                            <div class="options">
                                {option_card(
                                    one_each,
                                    true,
                                    "split",
                                    "One mod for each folder",
                                    format!("{count} mods, each named after its folder."),
                                )}
                                {option_card(
                                    one_each,
                                    false,
                                    "split",
                                    "One mod holding them all",
                                    format!("The mod holds the {count} folders."),
                                )}
                            </div>
                        }
                    })
            }}
            {move || {
                sources.with(|s| combined_text(s)).map(|text| view! { <p class="help">{text}</p> })
            }}
            <Show when=splitting>
                <div class="field folder-mods">
                    <span class="label">"Names" <Hint text=EACH_NAME_HELP /></span>
                    <ul>
                        <For each=move || folder_mods.get() key=|m| m.path.clone() let:m>
                            {
                                let path = m.path.clone();
                                let problem = move || {
                                    let index = folder_mods
                                        .with(|mods| mods.iter().position(|m| m.path == path))?;
                                    name_problems.with(|p| p.get(index).cloned().flatten())
                                };
                                view! {
                                    <li>
                                        <input
                                            type="text"
                                            placeholder="Mod name"
                                            aria-label=format!("Name of the mod from {}", m.folder)
                                            prop:value=move || m.name.get()
                                            on:input=move |event| m.name.set(event_target_value(&event))
                                        />
                                        <span class="muted">
                                            {format!("from \u{201c}{}\u{201d}", m.folder)}
                                        </span>
                                        {move || {
                                            problem()
                                                .map(|problem| {
                                                    view! { <p class="error">{problem_sentence(&problem)}</p> }
                                                })
                                        }}
                                    </li>
                                }
                            }
                        </For>
                    </ul>
                </div>
            </Show>
            <Show when=move || !splitting()>
            <div class="field">
                <span class="label">"Name" <Hint text=NAME_HELP /></span>
                <input
                    type="text"
                    placeholder="Mod name"
                    aria-label="Mod name"
                    prop:value=move || name.get()
                    on:input=move |event| {
                        name_edited.set(true);
                        name.set(event_target_value(&event));
                    }
                />
                {move || {
                    name_problem
                        .get()
                        .map(|problem| view! { <p class="error">{problem_sentence(&problem)}</p> })
                }}
            </div>
            </Show>
            <div class="field">
                <span class="label">"Where it goes" <Hint text=DEPLOYMENT_HELP /></span>
                <div class="options">
                    {choice(
                        kind,
                        Kind::Modloader,
                        "Modloader",
                        move || {
                            if splitting() {
                                return EACH_MODLOADER_HELP.to_string();
                            }
                            let name = name.get();
                            modloader_help(if name.trim().is_empty() { "<name>" } else { name.trim() })
                        },
                    )}
                    {choice(kind, Kind::GameFolder, "Game folder", GAME_FOLDER_HELP)}
                    {move || (!splitting()).then(|| choice(kind, Kind::Custom, "Custom", CUSTOM_HELP))}
                </div>
                {move || splitting().then(|| view! { <p class="help">{EACH_CUSTOM_HELP}</p> })}
                <Show when=move || kind.get() == Kind::Custom>
                    <div class="new-rules">
                        <RuleList
                            rows
                            browse
                            show_problems=tried
                            missing
                            empty_note="No rules yet. Add one, or choose Modloader."
                        />
                    </div>
                </Show>
                {move || {
                    let message = if !tried.get() {
                        None
                    } else if splitting() {
                        bad_names().then_some("Fix the names marked above, then add the mods.")
                    } else if no_rules() {
                        Some("Add a rule, or choose Modloader.")
                    } else if unfinished() {
                        Some("Finish or remove the rules marked above, then add the mod.")
                    } else {
                        None
                    };
                    message.map(|message| view! { <p class="error">{message}</p> })
                }}
            </div>
            </Show>
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <Show when=move || busy.get()>
                <CopyProgress progress adding />
            </Show>
            <div class="form-end">
                <span class="muted">
                    {move || sources.with(|s| (!s.is_empty()).then(|| format!("{} to copy.", total_text(s))))}
                </span>
                <span class="actions">
                    <button type="submit" disabled=move || !ready()>
                        {move || match (busy.get(), splitting()) {
                            (true, _) => "Copying…".to_string(),
                            (false, true) => {
                                format!("Add {} mods", folder_mods.with(Vec::len))
                            }
                            (false, false) => "Add to library".to_string(),
                        }}
                    </button>
                    <button type="button" disabled=move || busy.get() on:click=move |_| on_cancel.run(())>
                        "Cancel"
                    </button>
                </span>
            </div>
        </form>
    }
}

/// The form for adding files to the mod `mod_id`, under its name. `on_added`
/// gets what the import did.
#[component]
pub fn AddFiles(
    mod_id: String,
    on_added: Callback<ImportReport>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let sources = RwSignal::new(Vec::<ImportSource>::new());
    let placement = RwSignal::new(Placement::Items);
    let preview = RwSignal::new(None::<Result<ImportPreview, String>>);
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let unpacking = RwSignal::new(0_u32);
    let progress = RwSignal::new(None::<ImportProgress>);
    let copies = Copies::get();
    let mod_id = StoredValue::new(mod_id);
    let paths = move || {
        sources
            .get_untracked()
            .into_iter()
            .map(|s| s.path)
            .collect::<Vec<_>>()
    };

    // Works out the preview again whenever the choice changes; an answer
    // that comes back after a newer question is dropped.
    let asked = StoredValue::new(0_u32);
    Effect::new(move |_| {
        let chosen = sources.get();
        let placement = placement_for(&chosen, placement.get());
        asked.update_value(|n| *n += 1);
        let this = asked.get_value();
        preview.set(None);
        if chosen.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = chosen.into_iter().map(|s| s.path).collect();
        let id = mod_id.get_value();
        spawn_local(async move {
            let answer = api::preview_import(&id, &paths, placement)
                .await
                .map_err(|message| problem_sentence(&message));
            if asked.try_get_value() == Some(this) {
                preview.set(Some(answer));
            }
        });
    });

    let conflicts = Memo::new(move |_| {
        preview.with(|p| match p {
            Some(Ok(p)) => p.conflicts.len(),
            _ => 0,
        })
    });
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let paths = paths();
        let placement = placement_for(&sources.get_untracked(), placement.get_untracked());
        // Replacing is allowed only when the preview showed it and the
        // player clicked the button that says so.
        let policy = if conflicts.get_untracked() > 0 {
            ConflictPolicy::Overwrite
        } else {
            ConflictPolicy::Fail
        };
        let id = mod_id.get_value();
        busy.set(true);
        progress.set(None);
        let copy = copies.start();
        spawn_local(async move {
            let report = move |p| {
                progress.try_set(Some(p));
            };
            let imported = api::import_into_mod(&id, &paths, placement, policy, report).await;
            drop(copy);
            match imported {
                Ok(report) => {
                    let _ = on_added.try_run(report);
                }
                Err(message) => {
                    error.set(Some(problem_sentence(&message)));
                    busy.set(false);
                }
            }
        });
    };
    let ready = move || !busy.get() && unpacking.get() == 0 && matches!(preview.get(), Some(Ok(_)));

    view! {
        <form class="import-form" on:submit=add>
            <h3>"Add files"</h3>
            <Sources sources busy unpacking drop_text="Drop files or a .zip, .7z or .rar here" />
            {move || {
                sources
                    .with(|s| single_folder(s).map(str::to_string))
                    .map(|folder| {
                        view! {
                            <div class="options">
                                {option_card(
                                    placement,
                                    Placement::Items,
                                    "placement",
                                    "Add the folder",
                                    format!("\u{201c}{folder}\u{201d} goes in as a folder of its own."),
                                )}
                                {option_card(
                                    placement,
                                    Placement::Contents,
                                    "placement",
                                    "Add what's inside it",
                                    "Merged into the mod's folder.",
                                )}
                            </div>
                        }
                    })
            }}
            {move || {
                preview
                    .get()
                    .map(|answer| match answer {
                        Ok(p) if p.conflicts.is_empty() => {
                            view! { <p class="muted">{format!("{} to copy. Nothing in the mod is replaced.", count_text(p.files, p.bytes))}</p> }
                                .into_any()
                        }
                        Ok(p) => {
                            view! {
                                <p class="notice">
                                    {format!("{} to copy. ", count_text(p.files, p.bytes))}
                                    {replace_text(&p.conflicts)}
                                </p>
                            }
                                .into_any()
                        }
                        Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                    })
            }}
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <Show when=move || busy.get()>
                <CopyProgress progress />
            </Show>
            <div class="form-end">
                <span></span>
                <span class="actions">
                    <button
                        type="submit"
                        class:danger={move || conflicts.get() > 0}
                        disabled=move || !ready()
                    >
                        {move || match (busy.get(), conflicts.get()) {
                            (true, _) => "Copying…".to_string(),
                            (false, 0) => "Add".to_string(),
                            (false, 1) => "Replace 1 file and add".to_string(),
                            (false, n) => format!("Replace {n} files and add"),
                        }}
                    </button>
                    <button type="button" disabled=move || busy.get() on:click=move |_| on_cancel.run(())>
                        "Cancel"
                    </button>
                </span>
            </div>
        </form>
    }
}

/// The chosen files and folders, under a drop zone (saying `drop_text`)
/// with the pickers that add to them. Takes whatever is dropped onto the
/// window while it is shown. An item that can't be imported is left out,
/// saying why.
///
/// An archive is unpacked first, with a bar showing how far that has got,
/// and `unpacking` counts the archives being unpacked meanwhile; from then on it
/// is the folder it was unpacked to. What was unpacked is thrown away when
/// the player removes it or leaves the form, unless a copy from it is
/// running (`busy`): the app removes it once that copy is done.
#[component]
fn Sources(
    sources: RwSignal<Vec<ImportSource>>,
    busy: RwSignal<bool>,
    unpacking: RwSignal<u32>,
    drop_text: &'static str,
) -> impl IntoView {
    let problems = RwSignal::new(Vec::<String>::new());
    let unpacked = RwSignal::new(None::<ImportProgress>);
    let add = move |paths: Vec<PathBuf>| {
        problems.set(Vec::new());
        spawn_local(async move {
            for path in paths {
                // The form may have closed while an earlier item was read.
                let Some(known) = sources.try_with_untracked(|s| {
                    s.iter()
                        .any(|s| s.path == path || s.from_archive.as_ref() == Some(&path))
                }) else {
                    return;
                };
                if known {
                    continue;
                }
                if !api::is_archive(&path) {
                    match api::describe_sources(std::slice::from_ref(&path)).await {
                        Ok(described) => sources.update(|s| s.extend(described)),
                        Err(message) => {
                            problems.update(|p| p.push(not_added_text(&path, &message)))
                        }
                    }
                    continue;
                }
                unpacking.update(|n| *n += 1);
                unpacked.set(None);
                let report = move |p| {
                    unpacked.try_set(Some(p));
                };
                let answer = api::unpack_archive(&path, report).await;
                unpacking.try_update(|n| *n = n.saturating_sub(1));
                match answer {
                    Ok(source) => {
                        let folder = source.path.clone();
                        if sources.try_update(|s| s.push(source)).is_none() {
                            // The form closed while the archive was unpacked.
                            let _ = api::discard_unpacked(&[folder]).await;
                            return;
                        }
                    }
                    Err(message) => {
                        problems.try_update(|p| p.push(not_added_text(&path, &message)));
                    }
                }
            }
        });
    };
    on_cleanup(move || {
        if busy.try_get_untracked() == Some(false) {
            discard_unpacked(sources.try_get_untracked().unwrap_or_default());
        }
    });
    let drop = FileDrop::get();
    Effect::new(move |_| {
        if let Some(paths) = drop.take() {
            add(paths);
        }
    });
    let on_error = Callback::new(move |message: String| {
        problems.set(vec![problem_sentence(&message)]);
    });

    view! {
        <div class="sources">
            <DropZone
                text=drop_text
                on_paths=Callback::new(add)
                on_error
                disabled=busy
                compact=Signal::derive(move || {
                    !sources.with(Vec::is_empty) || unpacking.get() > 0
                })
            />
            <ul>
                <For each=move || sources.get() key=|source| source.path.clone() let:source>
                    {
                        let path = source.path.clone();
                        let shown = source.from_archive.as_ref().unwrap_or(&source.path);
                        let remove = move |_| {
                            let mut removed = Vec::new();
                            sources.update(|s| {
                                s.retain(|s| {
                                    let keep = s.path != path;
                                    if !keep {
                                        removed.push(s.clone());
                                    }
                                    keep
                                })
                            });
                            discard_unpacked(removed);
                        };
                        let kind = if source.is_dir { Icon::Folder } else { Icon::File };
                        view! {
                            <li>
                                {icon(kind, 16)}
                                <span class="name" title=shown.display().to_string()>
                                    {source.name.clone()}
                                </span>
                                <span class="muted">{source_text(&source)}</span>
                                <button
                                    type="button"
                                    class="icon-button"
                                    aria-label=format!("Remove {}", source.name)
                                    title="Remove"
                                    disabled=move || busy.get()
                                    on:click=remove
                                >
                                    {icon(Icon::Cross, 16)}
                                </button>
                            </li>
                        }
                    }
                </For>
            </ul>
            <Show when={move || unpacking.get() > 0}>
                <CopyProgress progress=unpacked words=UNPACKING />
            </Show>
            {move || {
                problems.get().into_iter().map(|problem| view! { <p class="error">{problem}</p> }).collect_view()
            }}
        </div>
    }
}

/// A box inviting a drop, saying `text`, with buttons that choose files or
/// folders with the system's picker instead; `on_paths` gets what is
/// chosen. Anything dropped anywhere on the window counts (the form that
/// is open takes it), so the box only lights up while files are dragged
/// over the window. `compact` makes it one line, once something is chosen.
#[component]
pub fn DropZone(
    text: &'static str,
    on_paths: Callback<Vec<PathBuf>>,
    on_error: Callback<String>,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(into, optional)] compact: Signal<bool>,
) -> impl IntoView {
    let drop = FileDrop::get();
    let pick = move |folders: bool| {
        move |_| {
            let title = if folders {
                "Choose folders to add"
            } else {
                "Choose files to add"
            };
            spawn_local(async move {
                match api::pick_sources(title, folders).await {
                    Ok(Some(paths)) => {
                        let _ = on_paths.try_run(paths);
                    }
                    Ok(None) => {}
                    Err(message) => {
                        let _ = on_error.try_run(message);
                    }
                }
            });
        }
    };
    view! {
        <div class="drop-zone" class:compact=compact class:hovering=move || drop.hovering.get()>
            <Show when=move || !compact.get()>
                <span class="drop-icon">{icon(Icon::Tray, 30)}</span>
            </Show>
            <p class="drop-text">{move || if compact.get() { "Drop more here, or" } else { text }}</p>
            <div class="drop-choose">
                {move || (!compact.get()).then(|| view! { <span class="muted">"or choose"</span> })}
                <button type="button" disabled=disabled on:click=pick(false)>
                    {icon(Icon::File, 16)}
                    <span>"Files…"</span>
                </button>
                <button type="button" disabled=disabled on:click=pick(true)>
                    {icon(Icon::Folder, 16)}
                    <span>"Folders…"</span>
                </button>
            </div>
        </div>
    }
}

/// The words a progress bar uses: what it says until the first report,
/// and what it calls the files done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgressWords {
    /// Said until the first report, such as "Copying".
    pub doing: &'static str,
    /// Put before the count of files done, such as "Copied".
    pub done: &'static str,
}

/// For copies into the library.
const COPYING: ProgressWords = ProgressWords {
    doing: "Copying",
    done: "Copied",
};

/// For unpacking a mod's archive.
const UNPACKING: ProgressWords = ProgressWords {
    doing: "Unpacking",
    done: "Unpacked",
};

/// Has the app throw away what was unpacked from archives for those of
/// `sources` that were, which the form no longer needs.
fn discard_unpacked(sources: Vec<ImportSource>) {
    let unpacked: Vec<PathBuf> = sources
        .into_iter()
        .filter(|s| s.from_archive.is_some())
        .map(|s| s.path)
        .collect();
    if !unpacked.is_empty() {
        spawn_local(async move {
            let _ = api::discard_unpacked(&unpacked).await;
        });
    }
}

/// How far a running copy has got: a bar, which mod is being added when
/// there are several (`adding`), and what has been copied (in `words`, if
/// it isn't a copy into the library). Until the first report comes, the bar
/// only says that something is happening.
#[component]
pub fn CopyProgress(
    progress: RwSignal<Option<ImportProgress>>,
    #[prop(optional)] adding: Option<RwSignal<Option<String>>>,
    #[prop(default = COPYING)] words: ProgressWords,
) -> impl IntoView {
    view! {
        <div class="copy-progress" role="status">
            <progress
                max="1"
                value=move || progress.get().map(|p| progress_fraction(&p).to_string())
            ></progress>
            <span class="muted">
                {move || adding.and_then(|a| a.get()).map(|text| format!("{text} "))}
                {move || progress.with(|p| progress_text(p.as_ref(), words))}
            </span>
        </div>
    }
}

/// How much of a copy is done, from 0 to 1: by bytes, or by files when
/// they are all empty.
fn progress_fraction(progress: &ImportProgress) -> f64 {
    let (done, total) = if progress.bytes_total > 0 {
        (progress.bytes_done as f64, progress.bytes_total as f64)
    } else {
        (progress.files_done as f64, progress.files_total as f64)
    };
    if total > 0.0 {
        (done / total).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// What a copy has done so far, in words.
fn progress_text(progress: Option<&ImportProgress>, words: ProgressWords) -> String {
    let Some(p) = progress else {
        return format!("{}\u{2026}", words.doing);
    };
    let files = if p.files_total == 1 {
        "1 file".to_string()
    } else {
        format!("{} files", p.files_total)
    };
    format!(
        "{} {} of {files}, {} of {}.",
        words.done,
        p.files_done,
        size_text(p.bytes_done),
        size_text(p.bytes_total)
    )
}

/// Why the item at `path` was left out.
fn not_added_text(path: &std::path::Path, problem: &str) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    format!("\u{201c}{name}\u{201d} wasn't added: {problem}")
}

/// The line under modloader, for one mod per folder.
const EACH_MODLOADER_HELP: &str = "Most mods. Each into modloader/<its name>.";

/// Why there is no "Custom" for one mod per folder.
const EACH_CUSTOM_HELP: &str =
    "For custom rules, add the mods, then choose where each goes in the library.";

/// What a new mod's name is also.
const NAME_HELP: &str = "The name is also the mod's folder, and its folder in modloader.";

/// What the names of one mod per folder are also.
const EACH_NAME_HELP: &str = "Each name is also the mod's folder, and its folder in modloader.";

/// True when several folders, and nothing else, are chosen: only then can
/// each become a mod of its own.
fn several_folders(sources: &[ImportSource]) -> bool {
    sources.len() > 1 && sources.iter().all(|s| s.is_dir)
}

/// What several chosen items that can only make one mod will do, said
/// before adding. `None` for a single item, or for folders alone, which
/// come with a choice.
fn combined_text(sources: &[ImportSource]) -> Option<String> {
    let folders = sources.iter().filter(|s| s.is_dir).count();
    match (sources.len() - folders, folders) {
        (files, 0) if files > 1 => Some(format!(
            "The {files} files make one mod, which holds them as they are."
        )),
        (files, folders) if files > 0 && folders > 0 => Some(
            "Files and folders chosen together make one mod, which holds them as they are.".into(),
        ),
        _ => None,
    }
}

/// The name of the folder when that is all that was chosen: only then is
/// there a choice between the folder and what is inside it.
fn single_folder(sources: &[ImportSource]) -> Option<&str> {
    match sources {
        [source] if source.is_dir => Some(&source.name),
        _ => None,
    }
}

/// The placement to import with: the chosen one for a single folder, and
/// each item under its own name otherwise.
fn placement_for(sources: &[ImportSource], chosen: Placement) -> Placement {
    if single_folder(sources).is_some() {
        chosen
    } else {
        Placement::Items
    }
}

/// A new mod's name, from the one folder or file chosen.
fn suggested_name(sources: &[ImportSource]) -> Option<String> {
    let [source] = sources else { return None };
    let name = if source.is_dir {
        source.name.as_str()
    } else {
        match source.name.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => source.name.as_str(),
        }
    };
    Some(name.to_string())
}

/// A size for people, in the units file managers use.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["kB", "MB", "GB"];
    if bytes < 1000 {
        return if bytes == 1 {
            "1 byte".into()
        } else {
            format!("{bytes} bytes")
        };
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// "12 files, 3.4 MB".
fn count_text(files: usize, bytes: u64) -> String {
    let files = if files == 1 {
        "1 file".to_string()
    } else {
        format!("{files} files")
    };
    format!("{files}, {}", size_text(bytes))
}

/// Where a chosen item came from, as the player knows it: the archive it
/// was unpacked from, or else its own name.
fn origin(source: &ImportSource) -> String {
    source
        .from_archive
        .as_ref()
        .and_then(|archive| archive.file_name())
        .map_or_else(
            || source.name.clone(),
            |archive| archive.to_string_lossy().into_owned(),
        )
}

/// What one chosen item is and holds, and the archive it came from.
fn source_text(source: &ImportSource) -> String {
    let text = match (source.is_dir, source.files) {
        (true, 0) => "empty folder".into(),
        (true, files) => format!("folder, {}", count_text(files, source.bytes)),
        (false, _) => size_text(source.bytes),
    };
    match source.from_archive {
        Some(_) => format!("{text}, from {}", origin(source)),
        None => text,
    }
}

/// What all the chosen items hold together.
fn total_text(sources: &[ImportSource]) -> String {
    count_text(
        sources.iter().map(|s| s.files).sum(),
        sources.iter().map(|s| s.bytes).sum(),
    )
}

/// What adding files to the mod `name` did.
pub fn added_text(name: &str, report: &ImportReport) -> String {
    let mut text = format!(
        "Added {} to \u{201c}{name}\u{201d}",
        count_text(report.files_copied, report.bytes_copied)
    );
    match report.overwritten.len() {
        0 => text.push('.'),
        1 => text.push_str(", replacing 1 file it had."),
        n => text.push_str(&format!(", replacing {n} files it had.")),
    }
    text
}

/// Which files in the mod an import would replace, naming the first few.
fn replace_text(conflicts: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut names = conflicts
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if conflicts.len() > SHOWN {
        names.push_str(&format!(" and {} more", conflicts.len() - SHOWN));
    }
    match conflicts.len() {
        1 => format!("This file is already in the mod and would be replaced: {names}."),
        n => format!("These {n} files are already in the mod and would be replaced: {names}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, is_dir: bool, files: usize, bytes: u64) -> ImportSource {
        ImportSource {
            path: PathBuf::from("/downloads").join(name),
            name: name.into(),
            is_dir,
            files,
            bytes,
            from_archive: None,
        }
    }

    #[test]
    fn a_folder_from_a_zip_says_which_zip() {
        let mut unpacked = source("SkyGfx", true, 2, 2_500);
        unpacked.from_archive = Some(PathBuf::from("/downloads/skygfx_v3.zip"));

        assert_eq!(
            source_text(&unpacked),
            "folder, 2 files, 2.5 kB, from skygfx_v3.zip"
        );
        assert_eq!(
            source_text(&source("SkyGfx", true, 2, 2_500)),
            "folder, 2 files, 2.5 kB"
        );
        assert_eq!(origin(&unpacked), "skygfx_v3.zip");
        assert_eq!(origin(&source("SkyGfx", true, 2, 2_500)), "SkyGfx");
    }

    #[test]
    fn only_several_folders_can_become_one_mod_each() {
        let a = source("SilentPatchSA", true, 3, 10);
        let b = source("Ragdoll", true, 40, 10);
        let asi = source("fix.asi", false, 1, 10);
        let ini = source("fix.ini", false, 1, 10);

        assert!(several_folders(&[a.clone(), b.clone()]));
        assert!(!several_folders(std::slice::from_ref(&a)));
        assert!(!several_folders(&[a.clone(), asi.clone()]));

        // What can only make one mod says so; folders alone get a choice.
        assert_eq!(combined_text(&[a.clone(), b]), None);
        assert_eq!(combined_text(std::slice::from_ref(&asi)), None);
        assert_eq!(
            combined_text(&[asi.clone(), ini]).as_deref(),
            Some("The 2 files make one mod, which holds them as they are.")
        );
        assert!(
            combined_text(&[a, asi])
                .unwrap()
                .starts_with("Files and folders chosen together make one mod")
        );
    }

    #[test]
    fn only_a_single_folder_offers_a_choice_of_placement() {
        let folder = source("Ragdoll", true, 3, 10);
        let file = source("ragdoll.asi", false, 1, 10);

        assert_eq!(
            single_folder(std::slice::from_ref(&folder)),
            Some("Ragdoll")
        );
        assert_eq!(single_folder(std::slice::from_ref(&file)), None);
        assert_eq!(single_folder(&[folder.clone(), file.clone()]), None);

        assert_eq!(
            placement_for(std::slice::from_ref(&folder), Placement::Contents),
            Placement::Contents
        );
        assert_eq!(
            placement_for(&[folder, file], Placement::Contents),
            Placement::Items
        );
    }

    #[test]
    fn the_name_comes_from_the_one_folder_or_file_chosen() {
        let folder = source("Ragdoll v1.2", true, 3, 10);
        let file = source("widescreen.asi", false, 1, 10);
        let hidden = source(".hidden", false, 1, 10);

        assert_eq!(
            suggested_name(std::slice::from_ref(&folder)).as_deref(),
            Some("Ragdoll v1.2")
        );
        assert_eq!(
            suggested_name(std::slice::from_ref(&file)).as_deref(),
            Some("widescreen")
        );
        assert_eq!(suggested_name(&[hidden]).as_deref(), Some(".hidden"));
        assert_eq!(suggested_name(&[folder, file]), None);
        assert_eq!(suggested_name(&[]), None);
    }

    #[test]
    fn an_item_left_out_is_named() {
        assert_eq!(
            not_added_text(
                &PathBuf::from("/downloads/link.txt"),
                "symbolic links aren't supported: /downloads/link.txt"
            ),
            "\u{201c}link.txt\u{201d} wasn't added: symbolic links aren't supported: /downloads/link.txt"
        );
    }

    #[test]
    fn sizes_are_shown_in_file_manager_units() {
        assert_eq!(size_text(0), "0 bytes");
        assert_eq!(size_text(1), "1 byte");
        assert_eq!(size_text(999), "999 bytes");
        assert_eq!(size_text(3_400), "3.4 kB");
        assert_eq!(size_text(12_000_000), "12.0 MB");
        assert_eq!(size_text(2_500_000_000_000), "2500.0 GB");
    }

    #[test]
    fn sources_say_what_they_hold() {
        assert_eq!(
            source_text(&source("Ragdoll", true, 12, 3_400_000)),
            "folder, 12 files, 3.4 MB"
        );
        assert_eq!(source_text(&source("empty", true, 0, 0)), "empty folder");
        assert_eq!(source_text(&source("a.asi", false, 1, 2_000)), "2.0 kB");
        assert_eq!(
            total_text(&[
                source("Ragdoll", true, 12, 3_400_000),
                source("a.asi", false, 1, 100_000)
            ]),
            "13 files, 3.5 MB"
        );
    }

    #[test]
    fn adding_files_says_what_was_copied_and_replaced() {
        let mut report = ImportReport {
            files_copied: 3,
            bytes_copied: 2_000,
            ..ImportReport::default()
        };
        assert_eq!(
            added_text("Ragdoll", &report),
            "Added 3 files, 2.0 kB to \u{201c}Ragdoll\u{201d}."
        );
        report.overwritten = vec!["a".into(), "b".into()];
        assert_eq!(
            added_text("Ragdoll", &report),
            "Added 3 files, 2.0 kB to \u{201c}Ragdoll\u{201d}, replacing 2 files it had."
        );
    }

    #[test]
    fn a_copy_says_how_far_it_has_got() {
        let mut progress = ImportProgress {
            files_done: 3,
            files_total: 12,
            bytes_done: 500_000,
            bytes_total: 2_000_000,
        };
        assert_eq!(progress_fraction(&progress), 0.25, "measured in bytes");
        assert_eq!(
            progress_text(Some(&progress), COPYING),
            "Copied 3 of 12 files, 500.0 kB of 2.0 MB."
        );
        assert_eq!(progress_text(None, COPYING), "Copying\u{2026}");
        let exporting = ProgressWords {
            doing: "Exporting",
            done: "Exported",
        };
        assert_eq!(progress_text(None, exporting), "Exporting\u{2026}");
        assert_eq!(
            progress_text(Some(&progress), exporting),
            "Exported 3 of 12 files, 500.0 kB of 2.0 MB."
        );

        progress.bytes_done = 0;
        progress.bytes_total = 0;
        assert_eq!(progress_fraction(&progress), 0.25, "empty files counted");
        progress.files_total = 0;
        assert_eq!(progress_fraction(&progress), 1.0, "nothing to copy is done");

        let one = ImportProgress {
            files_done: 0,
            files_total: 1,
            bytes_done: 0,
            bytes_total: 10,
        };
        assert_eq!(
            progress_text(Some(&one), COPYING),
            "Copied 0 of 1 file, 0 bytes of 10 bytes."
        );
    }

    #[test]
    fn replaced_files_are_named_up_to_five() {
        assert_eq!(
            replace_text(&["readme.txt".into()]),
            "This file is already in the mod and would be replaced: readme.txt."
        );
        let many: Vec<String> = (1..=7).map(|n| format!("f{n}")).collect();
        assert_eq!(
            replace_text(&many),
            "These 7 files are already in the mod and would be replaced: f1, f2, f3, f4, f5 and 2 more."
        );
    }
}
