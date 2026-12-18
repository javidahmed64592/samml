//! The profile list: every profile, with creating, renaming, duplicating
//! and deleting them, and which one is deployed in the game.
//!
//! A profile is only a list of mods from the library, so deleting one never
//! touches the mods, and deleting the deployed one leaves the game as it
//! is until another profile is deployed or the game folder is cleaned.

use crate::api;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{DeployedInfo, ProfileInfo};
use std::future::Future;

/// What a profile's row is doing instead of showing its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    Rename(String),
    Duplicate(String),
    Delete(String),
}

/// The list, with a form for a new profile.
#[component]
pub fn Profiles() -> impl IntoView {
    let profiles = LocalResource::new(api::list_profiles);
    let deployed = LocalResource::new(api::deployed);
    let editing = RwSignal::new(None::<Editing>);
    let error = RwSignal::new(None::<String>);

    // Runs an action, then shows the lists again as they are on disk, or
    // the reason it failed (leaving the row as it was, to try again).
    let run = move |action: std::pin::Pin<Box<dyn Future<Output = Result<(), String>>>>| {
        spawn_local(async move {
            match action.await {
                Ok(()) => {
                    error.set(None);
                    editing.set(None);
                    profiles.refetch();
                    deployed.refetch();
                }
                Err(message) => error.set(Some(message)),
            }
        });
    };

    let deployed_info = move || deployed.get().and_then(Result::ok).flatten();

    // Cleared only once the profile is created, so a refused name can be
    // corrected instead of typed again.
    let new_name = RwSignal::new(String::new());
    let create = Callback::new(move |name: String| {
        run(Box::pin(async move {
            api::create_profile(&name)
                .await
                .map(|_| new_name.set(String::new()))
        }))
    });

    let row = move |profile: ProfileInfo| {
        let slug = StoredValue::new(profile.slug.clone());
        let name = StoredValue::new(profile.name.clone());
        let is_deployed = move || deployed_info().is_some_and(|d| d.slug == slug.get_value());
        let cancel = Callback::new(move |()| {
            editing.set(None);
            error.set(None);
        });
        let rename = Callback::new(move |new_name: String| {
            let slug = slug.get_value();
            run(Box::pin(async move {
                api::rename_profile(&slug, &new_name).await
            }))
        });
        let duplicate = Callback::new(move |new_name: String| {
            let slug = slug.get_value();
            run(Box::pin(async move {
                api::duplicate_profile(&slug, &new_name).await.map(|_| ())
            }))
        });
        let delete = move |_| {
            let slug = slug.get_value();
            run(Box::pin(async move { api::delete_profile(&slug).await }))
        };
        let start = move |edit: fn(String) -> Editing| {
            move |_| {
                error.set(None);
                editing.set(Some(edit(slug.get_value())));
            }
        };

        view! {
            <li>
                {move || {
                    let editing = editing.get();
                    let this = slug.get_value();
                    match editing {
                        Some(Editing::Rename(s)) if s == this => {
                            view! {
                                <NameForm name=RwSignal::new(name.get_value()) submit="Rename" on_submit=rename on_cancel=cancel />
                            }
                                .into_any()
                        }
                        Some(Editing::Duplicate(s)) if s == this => {
                            view! {
                                <NameForm
                                    name=RwSignal::new(copy_name(&name.get_value()))
                                    submit="Duplicate"
                                    on_submit=duplicate
                                    on_cancel=cancel
                                />
                            }
                                .into_any()
                        }
                        Some(Editing::Delete(s)) if s == this => {
                            view! {
                                <div class="confirm">
                                    <p>{delete_question(&name.get_value(), is_deployed())}</p>
                                    <span class="actions">
                                        <button class="danger" on:click=delete>"Delete"</button>
                                        <button on:click=move |_| cancel.run(())>"Cancel"</button>
                                    </span>
                                </div>
                            }
                                .into_any()
                        }
                        _ => {
                            view! {
                                <span class="name">{name.get_value()}</span>
                                {move || is_deployed().then(|| view! { <span class="badge">"Deployed"</span> })}
                                <span class="actions">
                                    <button on:click=start(Editing::Rename)>"Rename"</button>
                                    <button on:click=start(Editing::Duplicate)>"Duplicate"</button>
                                    <button on:click=start(Editing::Delete)>"Delete"</button>
                                </span>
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
            <h2>"Profiles"</h2>
            {move || {
                deployed_info()
                    .as_ref()
                    .and_then(deleted_deployed_note)
                    .map(|note| view! { <p class="notice">{note}</p> })
            }}
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    profiles
                        .get()
                        .map(|result| match result {
                            Ok(list) if list.is_empty() => {
                                view! {
                                    <p class="muted">"No profiles yet. Create one to choose the mods it uses."</p>
                                }
                                    .into_any()
                            }
                            Ok(list) => {
                                view! { <ul class="profiles">{list.into_iter().map(row).collect_view()}</ul> }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
            <h3>"New profile"</h3>
            <NameForm name=new_name submit="Create" on_submit=create />
        </section>
    }
}

/// A one-line form for a profile name. With `on_cancel` it edits a row:
/// it takes the focus with its name selected, and Escape cancels.
#[component]
fn NameForm(
    name: RwSignal<String>,
    submit: &'static str,
    on_submit: Callback<String>,
    #[prop(optional)] on_cancel: Option<Callback<()>>,
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    if on_cancel.is_some() {
        Effect::new(move |_| {
            if let Some(input) = input.get() {
                let _ = input.focus();
                input.select();
            }
        });
    }
    let send = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        on_submit.run(name.get_untracked());
    };
    let keydown = move |event: leptos::ev::KeyboardEvent| {
        if let (Some(cancel), "Escape") = (on_cancel, event.key().as_str()) {
            cancel.run(());
        }
    };
    view! {
        <form class="name-form" on:submit=send>
            <input
                type="text"
                placeholder="Profile name"
                node_ref=input
                prop:value=move || name.get()
                on:input=move |event| name.set(event_target_value(&event))
                on:keydown=keydown
            />
            <button type="submit" disabled=move || name.get().trim().is_empty()>
                {submit}
            </button>
            {on_cancel
                .map(|cancel| {
                    view! {
                        <button type="button" on:click=move |_| cancel.run(())>
                            "Cancel"
                        </button>
                    }
                })}
        </form>
    }
}

/// The name a duplicate starts with.
fn copy_name(name: &str) -> String {
    format!("{name} (copy)")
}

/// What deleting a profile does, asked before doing it.
fn delete_question(name: &str, deployed: bool) -> String {
    let mut question =
        format!("Delete the profile \u{201c}{name}\u{201d}? Its mods stay in the library.");
    if deployed {
        question.push_str(
            " It is deployed, so its mods stay in the game until you deploy another profile or clean the game folder.",
        );
    }
    question
}

/// What to say when the deployed profile has been deleted, so the game
/// still has its mods but no profile lists them.
fn deleted_deployed_note(deployed: &DeployedInfo) -> Option<String> {
    deployed.name.is_none().then(|| {
        format!(
            "The game still has the mods of a deleted profile ({}). They stay until you deploy another profile or clean the game folder.",
            deployed.slug
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duplicate_is_named_after_the_original() {
        assert_eq!(copy_name("Vanilla Plus"), "Vanilla Plus (copy)");
    }

    #[test]
    fn deleting_says_the_mods_stay_and_warns_about_the_deployed_profile() {
        let plain = delete_question("Vanilla Plus", false);
        assert!(plain.contains("\u{201c}Vanilla Plus\u{201d}"));
        assert!(plain.contains("stay in the library"));
        assert!(!plain.contains("deployed"));

        let deployed = delete_question("Vanilla Plus", true);
        assert!(deployed.contains("stay in the game"));
    }

    #[test]
    fn a_deleted_deployed_profile_is_reported_and_a_listed_one_is_not() {
        let deleted = DeployedInfo {
            slug: "vanilla_plus".into(),
            name: None,
        };
        let listed = DeployedInfo {
            name: Some("Vanilla Plus".into()),
            ..deleted.clone()
        };

        assert!(
            deleted_deployed_note(&deleted)
                .unwrap()
                .contains("vanilla_plus")
        );
        assert_eq!(deleted_deployed_note(&listed), None);
    }
}
