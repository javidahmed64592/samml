//! The library: every mod as a tile, with where its files go in a word or
//! two, coloured by whether that is modloader, the game folder or custom
//! rules (the rules themselves are in its "Where it goes"), any problem as a
//! strip across the top of a tile coloured to stand out from the mods that
//! are fine, and how many profiles use it; adding a mod, adding files to one, renaming it, changing where
//! its files go, and deleting it, from the tile's icon buttons. Renaming
//! and deleting happen in the tile; the bigger forms take the whole row.
//! With many mods, a search box finds them by name. An empty library is a
//! drop zone, under a line saying to add CLEO and Modloader first.
//!
//! Files dropped onto the window open the form for a new mod, unless a
//! form for adding files is already open, which takes them instead.
//!
//! A mod with custom rules says what in its folder they leave out of the
//! game. Adding files it won't deploy says so, and offers to open its rules.
//!
//! A mod whose folder is missing (renamed by hand, which makes the folder a
//! new mod) can be given a folder again: the player picks it from the mods
//! no profile uses, and the mod keeps its rules and profiles.
//!
//! Changes here never touch the game folder: they go in the next time a
//! profile using the mod is played.

use crate::api;
use crate::file_drop::FileDrop;
use crate::icons::{Icon, icon};
use crate::import_form::{AddFiles, AddMod, Added, DropZone, added_text};
use crate::rule_editor::RuleEditor;
use crate::rules::Deployment;
use crate::widgets::{
    Hint, LeftOutPaths, NameForm, PageHeader, left_out_summary, name_taken, problem_sentence,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{FileRule, ImportReport, LeftOutItem, LibraryMod, UnfinishedCopy};
use std::future::Future;
use std::pin::Pin;

/// Under the new name of a mod that goes into modloader, which knows it by
/// its folder's name.
const RENAME_NOTE: &str = "Modloader may forget settings you made for this mod.";

/// With more mods than this, a search box finds them by name.
const SEARCH_FROM: usize = 8;

/// Where CLEO and Modloader go, by the empty library's first step.
const LOADERS_HELP: &str = "CLEO runs scripts and Modloader loads mods from its modloader folder without changing game files. Both go straight into the game folder: choose Game folder when you add them.";

/// What a mod's tile is doing instead of showing the mod.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    NewMod,
    AddFiles(String),
    Rename(String),
    Rules(String),
    Relink(String),
    Delete(String),
}

impl Editing {
    /// True for the forms too big for a tile, which take the whole row.
    fn is_wide(&self) -> bool {
        matches!(
            self,
            Editing::AddFiles(_) | Editing::Rules(_) | Editing::Relink(_)
        )
    }

    /// The mod being edited, if it is one in the library.
    fn mod_id(&self) -> Option<&str> {
        match self {
            Editing::NewMod => None,
            Editing::AddFiles(id)
            | Editing::Rename(id)
            | Editing::Rules(id)
            | Editing::Relink(id)
            | Editing::Delete(id) => Some(id),
        }
    }
}

/// What the last addition did, for the message at the top.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Done {
    text: String,
    /// The mod files were added to, and what it added that isn't deployed.
    left_out: Option<(String, Vec<LeftOutItem>)>,
}

impl From<String> for Done {
    fn from(text: String) -> Self {
        Done {
            text,
            left_out: None,
        }
    }
}

/// The library screen.
#[component]
pub fn Library() -> impl IntoView {
    let mods = LocalResource::new(api::list_mods);
    let editing = RwSignal::new(None::<Editing>);
    let error = RwSignal::new(None::<String>);
    // What the last addition did.
    let done = RwSignal::new(None::<Done>);
    // What the search box holds; tiles whose name doesn't match are hidden.
    let query = RwSignal::new(String::new());
    let names = Memo::new(move |_| {
        mods.get()
            .and_then(Result::ok)
            .map(|list| list.into_iter().map(|m| m.name).collect::<Vec<_>>())
            .unwrap_or_default()
    });

    let run = move |action: Pin<Box<dyn Future<Output = Result<(), String>>>>| {
        spawn_local(async move {
            match action.await {
                Ok(()) => {
                    error.set(None);
                    editing.set(None);
                    mods.refetch();
                }
                Err(message) => error.set(Some(message)),
            }
        });
    };

    let changed = move || {
        error.set(None);
        mods.refetch();
    };
    let added_mod = Callback::new(move |added: Added| {
        changed();
        done.set(Some(added_mods_text(&added.names).into()));
        if !added.failed.is_empty() {
            error.set(Some(added.failed.join(" ")));
        }
        editing.set(None);
    });
    let cancel_new = Callback::new(move |()| editing.set(None));
    let new_mod = move |_| {
        error.set(None);
        done.set(None);
        editing.set(Some(Editing::NewMod));
    };

    // A drop with no form open to take it starts a new mod.
    let drop = FileDrop::get();
    Effect::new(move |_| {
        let pending = drop.dropped.with(Option::is_some);
        let form_open = matches!(
            editing.get_untracked(),
            Some(Editing::NewMod | Editing::AddFiles(_))
        );
        if pending && !form_open {
            done.set(None);
            editing.set(Some(Editing::NewMod));
        }
    });
    // Files chosen from the empty library's drop zone go to the new mod
    // form as a drop would.
    let chosen_for_new = Callback::new(move |paths| drop.dropped.set(Some(paths)));
    let pick_failed = Callback::new(move |message: String| {
        error.set(Some(problem_sentence(&message)));
    });

    let tile = move |m: LibraryMod| {
        let id = StoredValue::new(m.id.clone());
        let name = StoredValue::new(m.name.clone());
        let files = StoredValue::new(m.files.clone());
        let used_by = LocalResource::new(move || {
            let id = id.get_value();
            async move { api::profiles_using_mod(&id).await }
        });
        let used_names = move || {
            used_by
                .get()
                .and_then(Result::ok)
                .map(|profiles| profiles.into_iter().map(|p| p.name).collect::<Vec<_>>())
        };
        let cancel = Callback::new(move |()| {
            editing.set(None);
            error.set(None);
        });
        let taken = Callback::new(move |typed: String| {
            let own = name.get_value();
            names.with(|all| {
                let others: Vec<String> = all.iter().filter(|n| **n != own).cloned().collect();
                name_taken("mod", &typed, &others)
            })
        });
        let in_modloader = matches!(
            Deployment::from_files(m.files.as_deref()),
            Deployment::Modloader
        );
        let rename = Callback::new(move |new_name: String| {
            let id = id.get_value();
            run(Box::pin(
                async move { api::rename_mod(&id, &new_name).await },
            ))
        });
        let save_rules = Callback::new(move |files: Option<Vec<FileRule>>| {
            let id = id.get_value();
            run(Box::pin(async move {
                api::set_mod_files(&id, files.as_deref()).await
            }))
        });
        let delete = move |_| {
            let id = id.get_value();
            run(Box::pin(
                async move { api::delete_mod(&id).await.map(|_| ()) },
            ))
        };
        let relink = Callback::new(move |(folder_id, folder): (String, String)| {
            let id = id.get_value();
            let old = name.get_value();
            spawn_local(async move {
                match api::relink_mod(&id, &folder_id).await {
                    Ok(()) => {
                        changed();
                        done.set(Some(relinked_text(&old, &folder).into()));
                        editing.set(None);
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
        });
        let dismiss = move |_| {
            let id = id.get_value();
            run(Box::pin(async move { api::dismiss_mod_warning(&id).await }))
        };
        let added_files = Callback::new(move |report: ImportReport| {
            changed();
            done.set(Some(added_files_done(
                &id.get_value(),
                &name.get_value(),
                report,
            )));
            editing.set(None);
        });
        let start = move |edit: fn(String) -> Editing| {
            move |_| {
                error.set(None);
                done.set(None);
                editing.set(Some(edit(id.get_value())));
            }
        };
        let folder_missing = m.folder_missing;
        // Adding it didn't finish: deleting it is the fix.
        let unfinished_new = m.unfinished == Some(UnfinishedCopy::NewMod);
        let problem = m.problem.clone();
        let warning = m.warning.clone();
        let marks = marks(&m);
        let has_problem = m.problem.is_some();
        let has_warning = m.warning.is_some();
        let (destination, goes) = destination(m.files.as_deref());
        let left_out = (!m.left_out.is_empty()).then(|| left_out_summary(&m.left_out));
        let lowercase = m.name.to_lowercase();
        let found = move || query.with(|query| matches_search(&lowercase, query));
        let editing_this = move || {
            id.with_value(|id| {
                editing.with(|e| e.as_ref().and_then(Editing::mod_id) == Some(id.as_str()))
            })
        };
        let wide =
            move || editing_this() && editing.with(|e| e.as_ref().is_some_and(Editing::is_wide));
        // A form that takes the whole row may start below the window (or be
        // opened from the message at the top): bring it into view.
        let item = NodeRef::<leptos::html::Li>::new();
        Effect::new(move |was_wide: Option<bool>| {
            let now = wide();
            if now
                && was_wide != Some(true)
                && let Some(item) = item.get_untracked()
            {
                request_animation_frame(move || scroll_into_view(&item));
            }
            now
        });
        let label = move |what: &str| format!("{what} \u{201c}{}\u{201d}", name.get_value());

        view! {
            <li
                node_ref=item
                class="mod-tile"
                class:wide=wide
                class:has-problem=has_problem
                class:has-warning=has_warning
                class:hidden={move || !found() && !editing_this()}
            >
                {move || {
                    let this = id.get_value();
                    match editing.get() {
                        Some(Editing::Rename(s)) if s == this => {
                            view! {
                                <NameForm
                                    name=RwSignal::new(name.get_value())
                                    placeholder="Mod name"
                                    submit="Rename"
                                    on_submit=rename
                                    on_cancel=cancel
                                    check=taken
                                />
                                {in_modloader.then(|| view! { <p class="help">{RENAME_NOTE}</p> })}
                            }
                                .into_any()
                        }
                        Some(Editing::Delete(s)) if s == this => {
                            view! {
                                <div class="confirm">
                                    <p>{move || delete_question(&name.get_value(), used_names().as_deref())}</p>
                                    <span class="actions">
                                        <button class="danger" on:click=delete>
                                            "Delete"
                                        </button>
                                        <button on:click=move |_| cancel.run(())>"Cancel"</button>
                                    </span>
                                </div>
                            }
                                .into_any()
                        }
                        Some(Editing::Relink(s)) if s == this => {
                            view! {
                                <span class="tile-name">{name.get_value()}</span>
                                <RelinkForm mod_name=name.get_value() on_relink=relink on_cancel=cancel />
                            }
                                .into_any()
                        }
                        Some(Editing::AddFiles(s)) if s == this => {
                            view! {
                                <span class="tile-name">{name.get_value()}</span>
                                <AddFiles
                                    mod_id=this
                                    on_added=added_files
                                    on_cancel=cancel
                                />
                            }
                                .into_any()
                        }
                        Some(Editing::Rules(s)) if s == this => {
                            view! {
                                <span class="tile-name">{name.get_value()}</span>
                                <RuleEditor
                                    mod_id=this.clone()
                                    mod_name=name.get_value()
                                    files=files.get_value()
                                    on_save=save_rules
                                    on_cancel=cancel
                                />
                            }
                                .into_any()
                        }
                        _ => {
                            view! {
                                {marks
                                    .iter()
                                    .map(|(text, class)| {
                                        view! {
                                            <p class=format!("tile-status {class}")>
                                                {icon(Icon::Alert, 16)}
                                                <span>{*text}</span>
                                            </p>
                                        }
                                    })
                                    .collect_view()}
                                <span class="tile-name" title=name.get_value()>{name.get_value()}</span>
                                {if folder_missing {
                                    view! {
                                        <p class="tile-note">
                                            <button
                                                class="tile-fix"
                                                title=problem.clone().map(|p| problem_sentence(&p))
                                                on:click=start(Editing::Relink)
                                            >
                                                {icon(Icon::Link, 16)}
                                                <span>"Choose its folder…"</span>
                                            </button>
                                        </p>
                                    }
                                        .into_any()
                                } else {
                                    problem
                                        .clone()
                                        .map(|problem| {
                                            view! {
                                                <p class="error tile-note">{problem_sentence(&problem)}</p>
                                                {unfinished_new
                                                    .then(|| {
                                                        view! {
                                                            <p class="tile-note">
                                                                <button class="tile-fix" on:click=start(Editing::Delete)>
                                                                    {icon(Icon::Trash, 16)}
                                                                    <span>"Delete"</span>
                                                                </button>
                                                            </p>
                                                        }
                                                    })}
                                            }
                                        })
                                        .into_any()
                                }}
                                {warning
                                    .clone()
                                    .map(|warning| {
                                        view! {
                                            <p class="warning tile-note">
                                                {format!("{}.", problem_sentence(&warning))}
                                            </p>
                                            <p class="tile-note">
                                                <button class="tile-fix" on:click=dismiss>
                                                    {icon(Icon::Check, 16)}
                                                    <span>"Dismiss"</span>
                                                </button>
                                            </p>
                                        }
                                    })}
                                <span class="tile-chips">
                                    <span class=format!("chip {goes}")>{destination.clone()}</span>
                                    {left_out
                                        .clone()
                                        .map(|chip| view! { <span class="chip note">{chip}</span> })}
                                </span>
                                <p
                                    class="card-meta"
                                    title=move || used_names().map(|names| names.join(", "))
                                >
                                    {move || used_names().map(|names| used_text(names.len()))}
                                </p>
                                <div class="card-foot">
                                    <span class="card-actions">
                                        {(!folder_missing)
                                            .then(|| {
                                                view! {
                                                    <button
                                                        class="icon-button"
                                                        aria-label=label("Add files to")
                                                        title="Add files"
                                                        on:click=start(Editing::AddFiles)
                                                    >
                                                        {icon(Icon::FilePlus, 16)}
                                                    </button>
                                                    <button
                                                        class="icon-button"
                                                        aria-label=label("Rename")
                                                        title="Rename"
                                                        on:click=start(Editing::Rename)
                                                    >
                                                        {icon(Icon::Pencil, 16)}
                                                    </button>
                                                }
                                            })}
                                        <button
                                            class="icon-button"
                                            aria-label=label("Where it goes:")
                                            title="Where it goes"
                                            on:click=start(Editing::Rules)
                                        >
                                            {icon(Icon::Signpost, 16)}
                                        </button>
                                        <button
                                            class="icon-button"
                                            aria-label=label("Delete")
                                            title="Delete"
                                            on:click=start(Editing::Delete)
                                        >
                                            {icon(Icon::Trash, 16)}
                                        </button>
                                    </span>
                                </div>
                            }
                                .into_any()
                        }
                    }
                }}
            </li>
        }
    };

    view! {
        <section>
            <PageHeader title="Library" />
            <Show when=move || names.with(|names| !names.is_empty())>
                <div class="toolbar library-toolbar">
                    <Show when=move || names.with(|names| names.len() > SEARCH_FROM)>
                        <label class="search">
                            {icon(Icon::Search, 16)}
                            <input
                                type="search"
                                placeholder="Find a mod"
                                aria-label="Find a mod by name"
                                prop:value=move || query.get()
                                on:input=move |event| query.set(event_target_value(&event))
                            />
                        </label>
                    </Show>
                    <button
                        class="primary"
                        disabled=move || editing.get() == Some(Editing::NewMod)
                        on:click=new_mod
                    >
                        {icon(Icon::Plus, 16)}
                        <span>"Add a mod"</span>
                    </button>
                </div>
            </Show>
            {move || {
                done.get()
                    .map(|Done { text, left_out }| {
                        view! {
                            <div class="done">
                                <p>{text}</p>
                                {left_out
                                    .map(|(id, items)| {
                                        let choose_label = if items.len() == 1 {
                                            "Choose where it goes"
                                        } else {
                                            "Choose where they go"
                                        };
                                        let choose = move |_| {
                                            done.set(None);
                                            query.set(String::new());
                                            editing.set(Some(Editing::Rules(id.clone())));
                                        };
                                        view! {
                                            <LeftOutPaths items=Signal::stored(items) />
                                            <button on:click=choose>{choose_label}</button>
                                        }
                                    })}
                            </div>
                        }
                    })
            }}
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <Show when=move || editing.get() == Some(Editing::NewMod)>
                <AddMod on_added=added_mod on_cancel=cancel_new />
            </Show>
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    mods.get()
                        .map(|result| match result {
                            Ok(list) if list.is_empty() => {
                                view! {
                                    <Show when=move || editing.get() != Some(Editing::NewMod)>
                                        <div class="empty-library">
                                            <p class="first-lead">
                                                "Start with " <strong>"CLEO"</strong> " and "
                                                <strong>"Modloader"</strong>
                                                ": most mods need one of them."
                                                <Hint text=LOADERS_HELP />
                                            </p>
                                            <DropZone
                                                text="Drop a mod or its .zip, .7z or .rar here"
                                                on_paths=chosen_for_new
                                                on_error=pick_failed
                                            />
                                            <p class="muted">"Mods in your library can go into any profile."</p>
                                        </div>
                                    </Show>
                                }
                                    .into_any()
                            }
                            Ok(list) => {
                                view! {
                                    <ul class="mod-tiles">{list.into_iter().map(tile).collect_view()}</ul>
                                    {move || {
                                        let query = query.get();
                                        let none = names
                                            .with(|names| {
                                                !names
                                                    .iter()
                                                    .any(|name| matches_search(&name.to_lowercase(), &query))
                                            });
                                        none.then(|| {
                                            view! {
                                                <p class="muted">{format!("No mod is called anything like \u{201c}{}\u{201d}.", query.trim())}</p>
                                            }
                                        })
                                    }}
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

/// Scrolls the window smoothly until `element` is at the top of it
/// (`scrollIntoView` with `block: "start"`): a form whose content loads
/// after it opens then has room below to grow into.
fn scroll_into_view(element: &wasm_bindgen::JsValue) {
    use js_sys::{Function, Object, Reflect};
    use wasm_bindgen::JsCast;
    let options = Object::new();
    let _ = Reflect::set(&options, &"block".into(), &"start".into());
    let _ = Reflect::set(&options, &"behavior".into(), &"smooth".into());
    if let Ok(scroll) = Reflect::get(element, &"scrollIntoView".into())
        && let Some(scroll) = scroll.dyn_ref::<Function>()
    {
        let _ = scroll.call1(element, &options);
    }
}

/// True if a mod whose name is `lowercase` (already lower case) matches
/// what was typed in the search box: every word of it is in the name.
fn matches_search(lowercase: &str, query: &str) -> bool {
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| lowercase.contains(word))
}

/// Where a mod goes, in a word or two for its tile ("modloader", "game
/// folder", or how many custom rules it has), with the class that colours
/// its chip by which of the three it is: custom rules, which have the most
/// to them, stand out the most.
fn destination(files: Option<&[FileRule]>) -> (String, &'static str) {
    match Deployment::from_files(files) {
        Deployment::Modloader => ("modloader".into(), "goes-modloader"),
        Deployment::GameFolder => ("game folder".into(), "goes-game"),
        Deployment::Custom(rules) if rules.len() == 1 => {
            ("custom \u{b7} 1 rule".into(), "goes-custom")
        }
        Deployment::Custom(rules) => (
            format!("custom \u{b7} {} rules", rules.len()),
            "goes-custom",
        ),
    }
}

/// How many profiles use a mod, for its tile.
fn used_text(profiles: usize) -> String {
    match profiles {
        0 => "In no profile".into(),
        1 => "Used by 1 profile".into(),
        n => format!("Used by {n} profiles"),
    }
}

/// What is wrong with a mod, as `(text, class)` for the strip across the
/// top of its tile: a missing folder, a copy
/// that didn't finish, or another problem that stops it being used.
fn marks(m: &LibraryMod) -> Vec<(&'static str, &'static str)> {
    let mut marks = Vec::new();
    if m.folder_missing {
        marks.push(("Folder missing", "danger"));
    } else if m.problem.is_some() {
        if m.unfinished == Some(UnfinishedCopy::NewMod) {
            marks.push(("Unfinished copy", "danger"));
        } else {
            marks.push(("Can't be used", "danger"));
        }
    }
    if m.warning.is_some() && m.unfinished == Some(UnfinishedCopy::AddedFiles) {
        marks.push(("Unfinished copy", "warning"));
    }
    marks
}

/// Gives the mod `mod_name`, whose folder is missing, the folder of another
/// mod, which the player picks from the mods no profile uses. Calls
/// `on_relink` with that mod's id and name.
#[component]
fn RelinkForm(
    mod_name: String,
    on_relink: Callback<(String, String)>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let choices = LocalResource::new(api::relink_choices);
    let chosen = RwSignal::new(None::<(String, String)>);
    // With only one to choose from, it is chosen already.
    Effect::new(move |_| {
        if let Some(Ok([only])) = choices.get().as_ref().map(|r| r.as_deref())
            && chosen.with_untracked(Option::is_none)
        {
            chosen.set(Some((only.id.clone(), only.name.clone())));
        }
    });
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if let Some(choice) = chosen.get_untracked() {
            on_relink.run(choice);
        }
    };
    let option = move |m: LibraryMod| {
        let value = (m.id, m.name.clone());
        let id = value.0.clone();
        view! {
            <label class="choice one-line">
                <input
                    type="radio"
                    name="relink"
                    prop:checked=move || chosen.with(|c| c.as_ref().is_some_and(|c| c.0 == id))
                    on:change=move |_| chosen.set(Some(value.clone()))
                />
                <span class="label">{m.name}</span>
            </label>
        }
    };
    view! {
        <form class="rule-editor" on:submit=submit>
            <p class="relink-question">{relink_question(&mod_name)} <Hint text=RELINK_HELP /></p>
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    choices
                        .get()
                        .map(|result| match result {
                            Ok(list) if list.is_empty() => {
                                view! { <p class="muted">{NO_FOLDER_TO_CHOOSE}</p> }.into_any()
                            }
                            Ok(list) => {
                                view! {
                                    <div class="choices-group">
                                        {list.into_iter().map(option).collect_view()}
                                    </div>
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
            <span class="actions">
                <button type="submit" disabled=move || chosen.with(Option::is_none)>
                    "Use this folder"
                </button>
                <button type="button" on:click=move |_| on_cancel.run(())>
                    "Cancel"
                </button>
            </span>
        </form>
    }
}

/// What the relink form asks about the mod `name`.
fn relink_question(name: &str) -> String {
    format!("Which folder are the files of \u{201c}{name}\u{201d} in now?")
}

/// What choosing a folder for a mod does.
const RELINK_HELP: &str = "A folder renamed outside SAMML shows up as a new mod, so these are the mods no profile uses. The mod takes the folder you choose and its name, and keeps where its files go and its place in every profile. The other mod is removed from the library; its files stay.";

/// Why there is nothing to choose.
const NO_FOLDER_TO_CHOOSE: &str = "No mod is free to give its folder: a folder renamed outside SAMML shows up as a new mod that no profile uses. Put the folder back in the library, or delete this mod.";

/// What giving the mod `old` the folder `folder` did.
fn relinked_text(old: &str, folder: &str) -> String {
    format!(
        "\u{201c}{old}\u{201d} now uses the folder \u{201c}{folder}\u{201d}, and is called that. It kept where its files go and its place in every profile."
    )
}

/// What adding the mods `names` did.
fn added_mods_text(names: &[String]) -> String {
    match names {
        [name] => format!(
            "Added \u{201c}{name}\u{201d} to the library. Add it to a profile to use it in the game."
        ),
        _ => format!(
            "Added {} mods to the library: {}. Add them to a profile to use them in the game.",
            names.len(),
            names
                .iter()
                .map(|name| format!("\u{201c}{name}\u{201d}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// What adding files to the mod `id` called `name` did, with what it added
/// that the mod's rules don't deploy.
fn added_files_done(id: &str, name: &str, report: ImportReport) -> Done {
    let text = added_text(name, &report);
    if report.left_out.is_empty() {
        return text.into();
    }
    let (them, they) = if report.left_out.len() == 1 {
        ("it", "it")
    } else {
        ("these", "they")
    };
    Done {
        text: format!(
            "{text} No rule of \u{201c}{name}\u{201d} places {them}, so {they} won't go into the game:"
        ),
        left_out: Some((id.to_string(), report.left_out)),
    }
}

/// What deleting a mod does, asked before doing it. `used_by` is `None`
/// until the profiles using it are known.
fn delete_question(name: &str, used_by: Option<&[String]>) -> String {
    let mut question =
        format!("Delete \u{201c}{name}\u{201d}? Its files are deleted from the library.");
    match used_by {
        None => {}
        Some([]) => question.push_str(" No profile uses it."),
        Some(names) => question.push_str(&format!(
            " It is also removed from {}: {}.",
            if names.len() == 1 {
                "this profile"
            } else {
                "these profiles"
            },
            names.join(", ")
        )),
    }
    question
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library_mod(name: &str) -> LibraryMod {
        LibraryMod {
            id: "m-0001".into(),
            name: name.into(),
            files: None,
            problem: None,
            folder_missing: false,
            warning: None,
            unfinished: None,
            left_out: Vec::new(),
        }
    }

    #[test]
    fn the_search_finds_mods_with_every_word_typed() {
        let name = "real linear graphics";
        assert!(matches_search(name, ""));
        assert!(matches_search(name, "  "));
        assert!(matches_search(name, "GRA"));
        assert!(matches_search(name, "linear real"));
        assert!(!matches_search(name, "real skygfx"));
    }

    #[test]
    fn a_tile_says_where_a_mod_goes_in_a_word_or_two() {
        let rule = |source: &str, target: &str| FileRule {
            source: source.into(),
            target: target.into(),
        };
        fn text(files: Option<&[FileRule]>) -> String {
            destination(files).0
        }
        assert_eq!(text(None), "modloader");
        assert_eq!(text(Some(&[])), "modloader");
        assert_eq!(text(Some(&[rule("./", "./")])), "game folder");
        assert_eq!(text(Some(&[rule("cleo", "./")])), "custom \u{b7} 1 rule");
        assert_eq!(
            text(Some(&[rule("cleo", "./"), rule("CLEO.asi", "./")])),
            "custom \u{b7} 2 rules"
        );
    }

    #[test]
    fn each_kind_of_destination_has_its_own_colour() {
        let rule = FileRule {
            source: "cleo".into(),
            target: "./".into(),
        };
        let whole = FileRule {
            source: "./".into(),
            target: "./".into(),
        };
        let classes = [
            destination(None).1,
            destination(Some(&[whole])).1,
            destination(Some(&[rule])).1,
        ];
        assert_eq!(classes, ["goes-modloader", "goes-game", "goes-custom"]);
    }

    #[test]
    fn a_tile_counts_the_profiles_using_the_mod() {
        assert_eq!(used_text(0), "In no profile");
        assert_eq!(used_text(1), "Used by 1 profile");
        assert_eq!(used_text(3), "Used by 3 profiles");
    }

    #[test]
    fn problems_and_unfinished_copies_mark_the_tile() {
        assert!(marks(&library_mod("Fine")).is_empty());

        let mut missing = library_mod("Gone");
        missing.folder_missing = true;
        missing.problem = Some("its folder “Gone” is missing".into());
        assert_eq!(marks(&missing), [("Folder missing", "danger")]);

        let mut half = library_mod("Half");
        half.problem = Some("adding it didn't finish".into());
        half.unfinished = Some(UnfinishedCopy::NewMod);
        assert_eq!(marks(&half), [("Unfinished copy", "danger")]);

        let mut bad = library_mod(" Bad");
        bad.problem = Some("“ Bad” can't be used as a mod name".into());
        assert_eq!(marks(&bad), [("Can't be used", "danger")]);

        let mut partly = library_mod("Partly");
        partly.warning = Some("adding files to it didn't finish".into());
        partly.unfinished = Some(UnfinishedCopy::AddedFiles);
        assert_eq!(marks(&partly), [("Unfinished copy", "warning")]);
    }

    #[test]
    fn only_the_bigger_forms_take_the_whole_row() {
        assert!(Editing::AddFiles("a".into()).is_wide());
        assert!(Editing::Rules("a".into()).is_wide());
        assert!(Editing::Relink("a".into()).is_wide());
        assert!(!Editing::Rename("a".into()).is_wide());
        assert!(!Editing::Delete("a".into()).is_wide());
        assert!(!Editing::NewMod.is_wide());
        assert_eq!(Editing::Rename("a".into()).mod_id(), Some("a"));
        assert_eq!(Editing::NewMod.mod_id(), None);
    }

    #[test]
    fn adding_several_mods_names_them_all() {
        assert_eq!(
            added_mods_text(&["Ragdoll".into()]),
            "Added \u{201c}Ragdoll\u{201d} to the library. Add it to a profile to use it in the game."
        );
        assert_eq!(
            added_mods_text(&["Ragdoll".into(), "SilentPatchSA".into()]),
            "Added 2 mods to the library: \u{201c}Ragdoll\u{201d}, \u{201c}SilentPatchSA\u{201d}. Add them to a profile to use them in the game."
        );
    }

    #[test]
    fn adding_files_no_rule_places_says_so_and_names_the_mod() {
        let report = ImportReport {
            files_copied: 1,
            bytes_copied: 10,
            ..ImportReport::default()
        };
        let done = added_files_done("fp-1234", "First Person", report.clone());
        assert_eq!(done.left_out, None);

        let new = LeftOutItem {
            path: "New.asi".into(),
            is_dir: false,
            files: 1,
        };
        let done = added_files_done(
            "fp-1234",
            "First Person",
            ImportReport {
                left_out: vec![new.clone()],
                ..report
            },
        );
        assert!(done.text.ends_with(
            "No rule of \u{201c}First Person\u{201d} places it, so it won't go into the game:"
        ));
        assert_eq!(done.left_out, Some(("fp-1234".into(), vec![new])));
    }

    #[test]
    fn relinking_names_the_old_mod_and_its_new_folder() {
        assert_eq!(
            relinked_text("Ragdoll", "Ragdoll v2"),
            "\u{201c}Ragdoll\u{201d} now uses the folder \u{201c}Ragdoll v2\u{201d}, and is called that. It kept where its files go and its place in every profile."
        );
        assert_eq!(
            relink_question("Ragdoll"),
            "Which folder are the files of \u{201c}Ragdoll\u{201d} in now?"
        );
    }

    #[test]
    fn deleting_lists_the_profiles_that_use_the_mod() {
        let used = ["Vanilla Plus".to_string(), "Graphics".to_string()];
        assert_eq!(
            delete_question("Ragdoll", Some(&used)),
            "Delete \u{201c}Ragdoll\u{201d}? Its files are deleted from the library. It is also removed from these profiles: Vanilla Plus, Graphics."
        );
        assert!(
            delete_question("Ragdoll", Some(&used[..1])).contains("this profile: Vanilla Plus.")
        );
        assert!(delete_question("Ragdoll", Some(&[])).ends_with("No profile uses it."));
        assert!(delete_question("Ragdoll", None).ends_with("library."));
    }
}
