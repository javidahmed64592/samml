//! The library: every mod, where its files go, any problem, and which
//! profiles use it; adding a mod, adding files to one, renaming it,
//! changing where its files go, and deleting it.
//!
//! Files dropped onto the window open the form for a new mod, unless a
//! form for adding files is already open, which takes them instead.
//!
//! A mod added with "Custom" chosen goes to modloader until its rules are
//! saved, and the screen says so, including when the player cancels.
//!
//! Changes here never touch the game folder. When they make the deployed
//! profile out of date, the screen says to deploy it again.

use crate::api;
use crate::file_drop::FileDrop;
use crate::import_form::{AddFiles, AddMod, NewMod, added_text};
use crate::rule_editor::RuleEditor;
use crate::rules;
use crate::widgets::{NameForm, problem_sentence, redeploy_message};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{FileRule, LibraryMod};
use std::future::Future;
use std::pin::Pin;

/// What a mod's row is doing instead of showing its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    NewMod,
    AddFiles(String),
    Rename(String),
    Rules(String),
    /// Custom rules for a mod just added with "Custom" chosen.
    NewRules(String),
    Delete(String),
}

/// The library screen.
#[component]
pub fn Library() -> impl IntoView {
    let mods = LocalResource::new(api::list_mods);
    let editing = RwSignal::new(None::<Editing>);
    let error = RwSignal::new(None::<String>);
    // What the last addition did.
    let done = RwSignal::new(None::<String>);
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
    let added_mod = Callback::new(move |new: NewMod| {
        changed();
        done.set(Some(if new.custom_rules {
            awaiting_rules_text(&new.name)
        } else {
            added_mod_text(&new.name)
        }));
        // Custom rules need the mod's files, which are there now.
        editing.set(new.custom_rules.then_some(Editing::NewRules(new.id)));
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
        let setting_up = move || editing.get_untracked() == Some(Editing::NewRules(id.get_value()));
        let cancel = Callback::new(move |()| {
            if setting_up() {
                done.set(Some(kept_on_modloader_text(&name.get_value())));
            }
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
            let first_rules = setting_up();
            let name = name.get_value();
            run(Box::pin(async move {
                let saved = api::set_mod_files(&id, files.as_deref()).await;
                if saved.is_ok() && first_rules {
                    done.set(Some(added_mod_text(&name)));
                }
                saved
            }))
        });
        let delete = move |_| {
            let id = id.get_value();
            run(Box::pin(
                async move { api::delete_mod(&id).await.map(|_| ()) },
            ))
        };
        let added_files = Callback::new(move |report| {
            changed();
            done.set(Some(added_text(&name.get_value(), &report)));
            editing.set(None);
        });
        let start = move |edit: fn(String) -> Editing| {
            move |_| {
                error.set(None);
                done.set(None);
                editing.set(Some(edit(id.get_value())));
            }
        };
        let problem = m.problem.clone();

        view! {
            <li>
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
                            let new_rules = editing == Some(Editing::NewRules(this.clone()));
                            view! {
                                <div class="mod-head">
                                    <span class="name">{name.get_value()}</span>
                                    <span class="actions">
                                        <button on:click=start(Editing::AddFiles)>"Add files"</button>
                                        <button on:click=start(Editing::Rename)>"Rename"</button>
                                        <button on:click=start(Editing::Rules)>"Where it goes"</button>
                                        <button on:click=start(Editing::Delete)>"Delete"</button>
                                    </span>
                                </div>
                                {problem.clone().map(|problem| view! { <p class="error">{problem_sentence(&problem)}</p> })}
                                <p class="detail">
                                    <span class="muted">"Goes to: "</span>
                                    {rules::describe(files.get_value().as_deref(), &name.get_value()).join("; ")}
                                </p>
                                <p class="detail">
                                    <span class="muted">"Used by: "</span>
                                    {move || match used_names() {
                                        None => String::new(),
                                        Some(names) if names.is_empty() => "no profile".into(),
                                        Some(names) => names.join(", "),
                                    }}
                                </p>
                                {(editing_rules || new_rules)
                                    .then(|| {
                                        view! {
                                            <RuleEditor
                                                mod_id=this.clone()
                                                mod_name=name.get_value()
                                                files=files.get_value()
                                                on_save=save_rules
                                                on_cancel=cancel
                                                custom=new_rules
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
            <div class="screen-head">
                <h2>"Library"</h2>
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
            {move || done.get().map(|done| view! { <p class="done">{done}</p> })}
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

/// Says to deploy again if the deployed profile no longer matches the
/// game, e.g. after a mod it uses was renamed.
async fn redeploy_note() -> Option<String> {
    let deployed = api::deployed().await.ok()??;
    let name = deployed.name?;
    let plan = api::plan(&deployed.slug).await.ok()?;
    redeploy_message(&name, &plan.state)
}

/// What adding the mod `name` did.
fn added_mod_text(name: &str) -> String {
    format!(
        "Added \u{201c}{name}\u{201d} to the library. Add it to a profile to use it in the game."
    )
}

/// What adding the mod `name` with "Custom" chosen did, while its rules
/// are still to be set.
fn awaiting_rules_text(name: &str) -> String {
    format!(
        "Added \u{201c}{name}\u{201d} to the library. Choose where its files go below; until you save rules, it goes to modloader/{name}."
    )
}

/// Where the mod `name` goes after its first rules were cancelled.
fn kept_on_modloader_text(name: &str) -> String {
    format!(
        "No custom rules were saved, so \u{201c}{name}\u{201d} goes to modloader/{name}. Change it with \u{201c}Where it goes\u{201d}."
    )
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
    fn a_mod_waiting_for_custom_rules_says_where_it_goes_meanwhile() {
        assert!(awaiting_rules_text("Ragdoll").ends_with("it goes to modloader/Ragdoll."));
        assert_eq!(
            kept_on_modloader_text("Ragdoll"),
            "No custom rules were saved, so \u{201c}Ragdoll\u{201d} goes to modloader/Ragdoll. Change it with \u{201c}Where it goes\u{201d}."
        );
        assert!(added_mod_text("Ragdoll").contains("Add it to a profile"));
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
