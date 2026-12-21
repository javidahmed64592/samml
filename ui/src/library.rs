//! The library: every mod, where its files go, any problem, and which
//! profiles use it; adding a mod, adding files to one, renaming it,
//! changing where its files go, and deleting it.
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
//! Changes here never touch the game folder. When they make the deployed
//! profile out of date, the screen says to deploy it again.

use crate::api;
use crate::file_drop::FileDrop;
use crate::import_form::{AddFiles, AddMod, Added, added_text};
use crate::rule_editor::RuleEditor;
use crate::rules;
use crate::widgets::{
    LeftOutList, LeftOutPaths, NameForm, PageHeader, problem_sentence, redeploy_message,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{FileRule, ImportReport, LeftOutItem, LibraryMod};
use std::future::Future;
use std::pin::Pin;

/// What a mod's row is doing instead of showing its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    NewMod,
    AddFiles(String),
    Rename(String),
    Rules(String),
    Relink(String),
    Delete(String),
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
    // Set when the rule editor was opened from the message at the top.
    let scroll_to_rules = StoredValue::new(false);
    let changes = RwSignal::new(0_u32);
    let redeploy = LocalResource::new(move || {
        changes.track();
        redeploy_note()
    });

    let run = move |action: Pin<Box<dyn Future<Output = Result<(), String>>>>| {
        spawn_local(async move {
            match action.await {
                Ok(()) => {
                    error.set(None);
                    editing.set(None);
                    mods.refetch();
                    changes.update(|n| *n += 1);
                }
                Err(message) => error.set(Some(message)),
            }
        });
    };

    let changed = move || {
        error.set(None);
        mods.refetch();
        changes.update(|n| *n += 1);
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

    let row = move |m: LibraryMod| {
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
                scroll_to_rules.set_value(false);
                editing.set(Some(edit(id.get_value())));
            }
        };
        let folder_missing = m.folder_missing;
        let problem = m.problem.clone();
        let warning = m.warning.clone();
        let left_out = m.left_out.clone();
        // Rules opened from the message at the top: bring the row into view.
        let item = NodeRef::<leptos::html::Li>::new();
        Effect::new(move |_| {
            let opened = editing.get() == Some(Editing::Rules(id.get_value()));
            if opened && scroll_to_rules.get_value() {
                scroll_to_rules.set_value(false);
                if let Some(item) = item.get_untracked() {
                    request_animation_frame(move || item.scroll_into_view_with_bool(true));
                }
            }
        });

        view! {
            <li node_ref=item>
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
                                />
                                <p class="help">
                                    "The name is also the mod's folder, and its folder in modloader. Renaming may reset its modloader settings."
                                </p>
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
                                <div class="mod-head">
                                    <span class="name">{name.get_value()}</span>
                                </div>
                                <RelinkForm mod_name=name.get_value() on_relink=relink on_cancel=cancel />
                            }
                                .into_any()
                        }
                        Some(Editing::AddFiles(s)) if s == this => {
                            view! {
                                <div class="mod-head">
                                    <span class="name">{name.get_value()}</span>
                                </div>
                                <AddFiles
                                    mod_id=this
                                    mod_name=name.get_value()
                                    on_added=added_files
                                    on_cancel=cancel
                                />
                            }
                                .into_any()
                        }
                        editing => {
                            let editing_rules = editing == Some(Editing::Rules(this.clone()));
                            view! {
                                <div class="mod-head">
                                    <span class="name">{name.get_value()}</span>
                                    <span class="actions">
                                        {if folder_missing {
                                            view! {
                                                <button on:click=start(Editing::Relink)>"Choose its folder…"</button>
                                            }
                                                .into_any()
                                        } else {
                                            view! {
                                                <button on:click=start(Editing::AddFiles)>"Add files"</button>
                                                <button on:click=start(Editing::Rename)>"Rename"</button>
                                            }
                                                .into_any()
                                        }}
                                        <button on:click=start(Editing::Rules)>"Where it goes"</button>
                                        <button on:click=start(Editing::Delete)>"Delete"</button>
                                    </span>
                                </div>
                                {problem.clone().map(|problem| view! { <p class="error">{problem_sentence(&problem)}</p> })}
                                {warning
                                    .clone()
                                    .map(|warning| {
                                        view! {
                                            <p class="warning">
                                                {format!("{}. ", problem_sentence(&warning))}
                                                <button class="link" on:click=dismiss>
                                                    "Dismiss"
                                                </button>
                                            </p>
                                        }
                                    })}
                                <p class="detail">
                                    <span class="muted">"Goes to: "</span>
                                    {rules::describe(files.get_value().as_deref(), &name.get_value()).join("; ")}
                                </p>
                                {(!left_out.is_empty())
                                    .then(|| {
                                        view! {
                                            <div class="detail">
                                                <LeftOutList items=Signal::stored(left_out.clone()) />
                                            </div>
                                        }
                                    })}
                                <p class="detail">
                                    <span class="muted">"Used by: "</span>
                                    {move || match used_names() {
                                        None => String::new(),
                                        Some(names) if names.is_empty() => "no profile".into(),
                                        Some(names) => names.join(", "),
                                    }}
                                </p>
                                {editing_rules
                                    .then(|| {
                                        view! {
                                            <RuleEditor
                                                mod_id=this.clone()
                                                mod_name=name.get_value()
                                                files=files.get_value()
                                                on_save=save_rules
                                                on_cancel=cancel
                                            />
                                        }
                                    })}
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
            <div class="toolbar">
                <button
                    disabled=move || editing.get() == Some(Editing::NewMod)
                    on:click=move |_| {
                        error.set(None);
                        done.set(None);
                        editing.set(Some(Editing::NewMod));
                    }
                >
                    "Add a mod…"
                </button>
            </div>
            {move || {
                redeploy.get().flatten().map(|note| view! { <p class="notice">{note}</p> })
            }}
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
                                            scroll_to_rules.set_value(true);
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
                                    <p class="muted">
                                        "No mods in the library yet. Add one, or drop its files onto the window."
                                    </p>
                                }
                                    .into_any()
                            }
                            Ok(list) => {
                                view! { <ul class="mods">{list.into_iter().map(row).collect_view()}</ul> }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
        </section>
    }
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
            <p class="relink-question">{relink_question(&mod_name)}</p>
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
                                    <p class="help">{RELINK_HELP}</p>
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

/// Says to deploy again if the deployed profile no longer matches the
/// game, e.g. after a mod it uses was renamed.
async fn redeploy_note() -> Option<String> {
    let deployed = api::deployed().await.ok()??;
    let name = deployed.name?;
    let plan = api::plan(&deployed.slug).await.ok()?;
    redeploy_message(&name, &plan.state)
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
            "{text} No rule of \u{201c}{name}\u{201d} places {them}, so {they} won't be deployed:"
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
            "No rule of \u{201c}First Person\u{201d} places it, so it won't be deployed:"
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
