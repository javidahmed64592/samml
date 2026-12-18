//! The library: every mod, where its files go, any problem, and which
//! profiles use it; renaming a mod, changing where its files go, and
//! deleting it.
//!
//! Changes here never touch the game folder. When they make the deployed
//! profile out of date, the screen says to deploy it again.

use crate::api;
use crate::rule_editor::RuleEditor;
use crate::rules;
use crate::widgets::NameForm;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{DeployState, FileRule, LibraryMod};
use std::future::Future;
use std::pin::Pin;

/// What a mod's row is doing instead of showing its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    Rename(String),
    Rules(String),
    Delete(String),
}

/// The library screen.
#[component]
pub fn Library() -> impl IntoView {
    let mods = LocalResource::new(api::list_mods);
    let editing = RwSignal::new(None::<Editing>);
    let error = RwSignal::new(None::<String>);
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
        let start = move |edit: fn(String) -> Editing| {
            move |_| {
                error.set(None);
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
                        editing => {
                            let editing_rules = editing == Some(Editing::Rules(this.clone()));
                            view! {
                                <div class="mod-head">
                                    <span class="name">{name.get_value()}</span>
                                    <span class="actions">
                                        <button on:click=start(Editing::Rename)>"Rename"</button>
                                        <button on:click=start(Editing::Rules)>"Where it goes"</button>
                                        <button on:click=start(Editing::Delete)>"Delete"</button>
                                    </span>
                                </div>
                                {problem.clone().map(|problem| view! { <p class="error">{problem}</p> })}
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
            <h2>"Library"</h2>
            {move || {
                redeploy.get().flatten().map(|note| view! { <p class="notice">{note}</p> })
            }}
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    mods.get()
                        .map(|result| match result {
                            Ok(list) if list.is_empty() => {
                                view! { <p class="muted">"No mods in the library yet."</p> }.into_any()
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

/// What to say about the deployed profile `name` in `state`.
fn redeploy_message(name: &str, state: &DeployState) -> Option<String> {
    matches!(state, DeployState::OutOfDate(_)).then(|| {
        format!(
            "The game no longer matches the deployed profile \u{201c}{name}\u{201d}. Deploy it again to bring the changes into the game."
        )
    })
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
    use samml_manifest::DeployDrift;

    #[test]
    fn only_an_out_of_date_deployment_asks_for_a_redeploy() {
        let out_of_date = DeployState::OutOfDate(DeployDrift::default());
        let note = redeploy_message("Vanilla Plus", &out_of_date).unwrap();
        assert!(note.contains("\u{201c}Vanilla Plus\u{201d}"));
        assert!(note.contains("Deploy it again"));

        assert_eq!(
            redeploy_message("Vanilla Plus", &DeployState::UpToDate),
            None
        );
        assert_eq!(
            redeploy_message("Vanilla Plus", &DeployState::NotDeployed),
            None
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
