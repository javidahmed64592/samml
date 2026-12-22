//! The profile list: every profile as a card, with its mod count and a
//! badge on the one being played, and creating, renaming, duplicating and
//! deleting them. A card's name opens the profile; its icon buttons rename,
//! duplicate and delete it, each in the card itself. The last card makes a
//! new profile. With no profiles yet, a panel says what a profile is and
//! makes the first one, named "Default" unless the player changes it, and
//! opens it, since adding mods is the next step.
//!
//! A profile is only a list of mods from the library, so deleting one never
//! touches the mods. The one being played can't be deleted until the game
//! closes. If SAMML was closed while the game ran, the list says it took
//! the mods out when it started again.

use crate::api;
use crate::icons::{Icon, icon};
use crate::playing::Playing;
use crate::profile_detail::ProfileDetail;
use crate::widgets::{NameForm, PageHeader, mods_count, name_taken};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{DeployState, DeployedInfo, PlayEnd, PlayFinished, PlayPhase, ProfileInfo};
use std::future::Future;

/// The badge on a profile that a mod with a problem stops being played.
const BLOCKED: &str = "Can't be played";

/// What a card is doing instead of showing the profile: one profile's, by
/// slug, or the new profile card's.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
    Rename(String),
    Duplicate(String),
    Delete(String),
    New,
}

/// The profiles screen: the list, or one profile opened from it.
#[component]
pub fn Profiles() -> impl IntoView {
    let open = RwSignal::new(None::<ProfileInfo>);
    let on_open = Callback::new(move |profile: ProfileInfo| open.set(Some(profile)));
    let on_back = Callback::new(move |()| open.set(None));
    move || match open.get() {
        Some(profile) => {
            view! { <ProfileDetail slug=profile.slug name=profile.name on_back /> }.into_any()
        }
        None => view! { <ProfileList on_open /> }.into_any(),
    }
}

/// The cards, with one for a new profile.
#[component]
fn ProfileList(on_open: Callback<ProfileInfo>) -> impl IntoView {
    let profiles = LocalResource::new(api::list_profiles);
    let deployed = LocalResource::new(api::deployed);
    let editing = RwSignal::new(None::<Editing>);
    let error = RwSignal::new(None::<String>);
    let names = Memo::new(move |_| {
        profiles
            .get()
            .and_then(Result::ok)
            .map(|list| list.into_iter().map(|p| p.name).collect::<Vec<_>>())
            .unwrap_or_default()
    });
    // A taken name, apart from `own` (a profile keeps its own name).
    let taken = move |own: Option<String>| {
        Callback::new(move |typed: String| {
            names.with(|all| {
                let others: Vec<String> = all
                    .iter()
                    .filter(|n| Some(*n) != own.as_ref())
                    .cloned()
                    .collect();
                name_taken("profile", &typed, &others)
            })
        })
    };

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
    let playing = Playing::get();
    // The game folder changes as a game starts and closes.
    let phase = Memo::new(move |_| playing.phase());
    Effect::new(move |before: Option<PlayPhase>| {
        let now = phase.get();
        if before.is_some_and(|before| before != now) {
            deployed.refetch();
        }
        now
    });
    let played = move || {
        let status = playing.status();
        (status.phase != PlayPhase::Idle)
            .then_some(status.profile)
            .flatten()
            .map(|p| p.slug)
    };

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

    let card = move |profile: ProfileInfo| {
        let count = mods_count(profile.mods, profile.active);
        let slug = StoredValue::new(profile.slug.clone());
        let name = StoredValue::new(profile.name.clone());
        let info = StoredValue::new(profile);
        let is_deployed = move || deployed_info().is_some_and(|d| d.slug == slug.get_value());
        let is_played = move || played().is_some_and(|p| p == slug.get_value());
        // A mod with a problem stops the profile being played; a game folder
        // that needs repair stops every profile, and is said on each page.
        let plan = LocalResource::new(move || {
            let slug = slug.get_value();
            async move { api::plan(&slug).await }
        });
        let blocked = move || {
            plan.get().and_then(Result::ok).is_some_and(|plan| {
                !plan.can_deploy && !matches!(plan.state, DeployState::NeedsRepair { .. })
            })
        };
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
            <li class="profile-card" class:in-game=is_played>
                {move || {
                    let editing = editing.get();
                    let this = slug.get_value();
                    match editing {
                        Some(Editing::Rename(s)) if s == this => {
                            view! {
                                <NameForm
                                    name=RwSignal::new(name.get_value())
                                    placeholder="Profile name"
                                    submit="Rename"
                                    on_submit=rename
                                    on_cancel=cancel
                                    check=taken(Some(name.get_value()))
                                />
                            }
                                .into_any()
                        }
                        Some(Editing::Duplicate(s)) if s == this => {
                            view! {
                                <NameForm
                                    name=RwSignal::new(copy_name(&name.get_value()))
                                    placeholder="Profile name"
                                    submit="Duplicate"
                                    on_submit=duplicate
                                    on_cancel=cancel
                                    check=taken(None)
                                />
                            }
                                .into_any()
                        }
                        Some(Editing::Delete(s)) if s == this => {
                            view! {
                                <div class="confirm">
                                    <p>{delete_question(&name.get_value(), is_played(), is_deployed())}</p>
                                    <span class="actions">
                                        {(!is_deployed()).then(|| view! {
                                            <button class="danger" on:click=delete>"Delete"</button>
                                        })}
                                        <button on:click=move |_| cancel.run(())>
                                            {if is_deployed() { "OK" } else { "Cancel" }}
                                        </button>
                                    </span>
                                </div>
                            }
                                .into_any()
                        }
                        _ => {
                            let label = |what: &str| format!("{what} \u{201c}{}\u{201d}", name.get_value());
                            view! {
                                <button
                                    class="card-open"
                                    title="Open the profile to choose its mods"
                                    on:click=move |_| on_open.run(info.get_value())
                                >
                                    {name.get_value()}
                                </button>
                                <p class="card-meta">{count.clone()}</p>
                                <div class="card-foot">
                                    {move || {
                                        if is_played() {
                                            Some(view! { <span class="badge">"Playing"</span> }.into_any())
                                        } else if is_deployed() {
                                            Some(view! { <span class="badge left-in">"Still in the game"</span> }.into_any())
                                        } else {
                                            blocked()
                                                .then(|| view! { <span class="badge blocked">{BLOCKED}</span> }.into_any())
                                        }
                                    }}
                                    <span class="card-actions">
                                        <button class="icon-button" aria-label=label("Rename") title="Rename" on:click=start(Editing::Rename)>
                                            {icon(Icon::Pencil, 16)}
                                        </button>
                                        <button class="icon-button" aria-label=label("Duplicate") title="Duplicate" on:click=start(Editing::Duplicate)>
                                            {icon(Icon::Copy, 16)}
                                        </button>
                                        <button class="icon-button" aria-label=label("Delete") title="Delete" on:click=start(Editing::Delete)>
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

    // The last card: a button that becomes the name box of a new profile.
    let new_card = move || {
        let cancel = Callback::new(move |()| {
            editing.set(None);
            error.set(None);
        });
        view! {
            <li class="profile-card new-card">
                {move || {
                    if editing.get() == Some(Editing::New) {
                        view! {
                            <NameForm
                                name=new_name
                                placeholder="Profile name"
                                submit="Create"
                                on_submit=create
                                on_cancel=cancel
                                check=taken(None)
                            />
                        }
                            .into_any()
                    } else {
                        view! {
                            <button
                                class="new-profile"
                                on:click=move |_| {
                                    error.set(None);
                                    editing.set(Some(Editing::New));
                                }
                            >
                                {icon(Icon::Plus, 22)}
                                <span>"New profile"</span>
                            </button>
                        }
                            .into_any()
                    }
                }}
            </li>
        }
    };

    view! {
        <section>
            <PageHeader title="Profiles" />
            {move || {
                playing
                    .status()
                    .finished
                    .as_ref()
                    .and_then(found_on_start_note)
                    .map(|note| view! { <p class="done">{note}</p> })
            }}
            {move || {
                deployed_info()
                    .filter(|_| played().is_none())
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
                            Ok(list) if list.is_empty() => view! { <FirstProfile on_open /> }.into_any(),
                            Ok(list) => {
                                view! {
                                    <ul class="profile-cards">
                                        {list.into_iter().map(card).collect_view()} {new_card()}
                                    </ul>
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

/// What a profile is, above the first one's name.
const PROFILE_IS: &str =
    "A profile is a set of mods from your library, in the order they go into the game.";

/// That one profile isn't the end of it.
const MORE_LATER: &str = "You can rename it later, and make more for other ways to play.";

/// The name the first profile starts with.
const FIRST_NAME: &str = "Default";

/// In place of the cards while there are none: what a profile is, and a
/// name box and a big button to make the first one, which then opens.
#[component]
fn FirstProfile(on_open: Callback<ProfileInfo>) -> impl IntoView {
    let name = RwSignal::new(FIRST_NAME.to_string());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        busy.set(true);
        let name = name.get_untracked();
        spawn_local(async move {
            match api::create_profile(&name).await {
                Ok(profile) => on_open.run(profile),
                Err(message) => {
                    busy.try_set(false);
                    error.try_set(Some(message));
                }
            }
        });
    };
    view! {
        <form class="first-profile" on:submit=create>
            <p class="first-lead">{PROFILE_IS}</p>
            <p class="muted">{MORE_LATER}</p>
            <label class="first-name">
                <span class="label">"Name"</span>
                <input
                    type="text"
                    placeholder="Profile name"
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
            </label>
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <button
                type="submit"
                class="big-action"
                disabled=move || busy.get() || name.get().trim().is_empty()
            >
                {icon(Icon::Plus, 22)}
                "Make your first profile"
            </button>
        </form>
    }
}

/// The name a duplicate starts with.
fn copy_name(name: &str) -> String {
    format!("{name} (copy)")
}

/// What deleting a profile does, asked before doing it; or, while it is
/// being played or its mods are still in the game, why it can't be deleted
/// yet.
fn delete_question(name: &str, played: bool, deployed: bool) -> String {
    if played {
        return format!(
            "You are playing with \u{201c}{name}\u{201d}. Delete it once you have closed the game: SAMML takes its mods out then, and keeps what was made while playing, so deleting it can delete that too."
        );
    }
    if deployed {
        return format!(
            "The mods of \u{201c}{name}\u{201d} are still in the game. Take them out on its page first: that keeps the files made while playing for it, so deleting it can then delete them too."
        );
    }
    format!(
        "Delete the profile \u{201c}{name}\u{201d}? Its mods stay in the library. Its game saves and the files it kept from playing, such as mod saves and logs, are deleted with it."
    )
}

/// What to say when the profile whose mods are still in the game has been
/// deleted, so no profile lists them.
fn deleted_deployed_note(deployed: &DeployedInfo) -> Option<String> {
    deployed.name.is_none().then(|| {
        format!(
            "The game still has the mods of a deleted profile ({}). They come out the next time you play.",
            deployed.slug
        )
    })
}

/// What to say when SAMML, starting, took out the mods of a game it was
/// closed during.
fn found_on_start_note(finished: &PlayFinished) -> Option<String> {
    if finished.how != PlayEnd::FoundOnStart || finished.error.is_some() {
        return None;
    }
    let with = match &finished.name {
        Some(name) => format!(" \u{201c}{name}\u{201d}"),
        None => String::new(),
    };
    Some(format!(
        "SAMML was closed while you played{with}, so it took the mods out of the game now, keeping what was made while playing."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duplicate_is_named_after_the_original() {
        assert_eq!(copy_name("Vanilla Plus"), "Vanilla Plus (copy)");
    }

    #[test]
    fn deleting_says_what_goes_and_waits_for_the_game_to_close() {
        let plain = delete_question("Vanilla Plus", false, false);
        assert!(plain.contains("\u{201c}Vanilla Plus\u{201d}"));
        assert!(plain.contains("stay in the library"));
        assert!(plain.contains("files it kept from playing"));
        assert!(plain.contains("Its game saves"));

        let played = delete_question("Vanilla Plus", true, true);
        assert!(played.contains("once you have closed the game"));
        assert!(!played.contains("Delete the profile"));
        let left_in = delete_question("Vanilla Plus", false, true);
        assert!(left_in.contains("Take them out on its page first"));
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

    #[test]
    fn the_list_says_that_mods_left_in_by_a_closed_samml_came_out() {
        let finished = PlayFinished {
            slug: "default".into(),
            name: Some("Default".into()),
            how: PlayEnd::FoundOnStart,
            kept: None,
            error: None,
        };
        assert!(
            found_on_start_note(&finished)
                .unwrap()
                .starts_with("SAMML was closed while you played \u{201c}Default\u{201d}, so")
        );
        let closed = PlayFinished {
            how: PlayEnd::Closed,
            ..finished.clone()
        };
        assert_eq!(found_on_start_note(&closed), None);
        let failed = PlayFinished {
            error: Some("x".into()),
            ..finished
        };
        assert_eq!(found_on_start_note(&failed), None);
    }
}
