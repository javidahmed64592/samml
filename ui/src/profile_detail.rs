//! One profile: where it stands (under its name), its deploy bar (deploying,
//! removing it and playing, from a bar at the bottom of the window), its
//! game saves by slot, and its mods in deploy order, one row each: whether
//! it is on, where it goes in the game in a word or two (every path on
//! hover), and any problem in words. Mods are added from the library,
//! removed (their files stay), turned on and off, and moved by dragging a
//! row by its handle or with its arrows. An empty profile says where its
//! mods come from, and with an empty library sends the player there.
//!
//! Everything shown comes from the profile's deploy plan, which also lists
//! the links of mods that are off, so where they go is shown for every mod.
//! A mod that is missing from the library, or that comes before Modloader
//! when it deploys into `modloader/`, is shown with its problem.

use crate::api;
use crate::app::{Navigate, Screen};
use crate::icons::{Icon, icon};
use crate::play_bar::PlayBar;
use crate::playing::Playing;
use crate::save_slots::SaveSlots;
use crate::widgets::{DELETED_MOD, Hint, PageHeader, mods_count, problem_sentence};
use leptos::ev::PointerEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{DeployPlan, DeployState, LibraryMod, PlannedLink, PlannedMod, PlayPhase};
use std::future::Future;
use std::pin::Pin;
use wasm_bindgen::JsCast;

/// How the mod order works, by the heading of the list.
const ORDER_HELP: &str = "Mods go into the game from top to bottom; when two put a file in the same place, the lower one wins. CLEO and Modloader go above the mods that need them. Drag a mod by its handle, or use its arrows, to move it.";

/// The profile `slug`. `on_back` returns to the profile list.
#[component]
pub fn ProfileDetail(slug: String, name: String, on_back: Callback<()>) -> impl IntoView {
    let slug = StoredValue::new(slug);
    let name = StoredValue::new(name);
    let plan = LocalResource::new(move || {
        let slug = slug.get_value();
        async move { api::plan(&slug).await }
    });
    let library = LocalResource::new(api::list_mods);
    let error = RwSignal::new(None::<String>);

    // Runs an action, then shows the plan again as it is on disk, or the
    // reason the action failed.
    let run = move |action: Pin<Box<dyn Future<Output = Result<(), String>>>>| {
        spawn_local(async move {
            match action.await {
                Ok(()) => {
                    error.set(None);
                    plan.refetch();
                }
                Err(message) => error.set(Some(message)),
            }
        });
    };
    let in_profile = move || {
        plan.get()
            .and_then(Result::ok)
            .map(|plan| plan.mods.into_iter().map(|m| m.id).collect::<Vec<_>>())
            .unwrap_or_default()
    };

    // The row being dragged by its handle, and where it would go.
    let dragging = RwSignal::new(None::<usize>);
    let over = RwSignal::new(None::<usize>);

    let row = move |(index, count, m): (usize, usize, PlannedMod)| {
        let id = StoredValue::new(m.id.clone());
        let active = m.active;
        let toggle = move |_| {
            let (slug, id) = (slug.get_value(), id.get_value());
            run(Box::pin(async move {
                api::set_profile_mod_active(&slug, &id, !active).await
            }))
        };
        let move_to = move |new_index: usize| {
            move |()| {
                let (slug, id) = (slug.get_value(), id.get_value());
                run(Box::pin(async move {
                    api::move_profile_mod(&slug, &id, new_index).await
                }))
            }
        };
        let remove = move |_| {
            let (slug, id) = (slug.get_value(), id.get_value());
            run(Box::pin(async move {
                api::remove_mod_from_profile(&slug, &id).await
            }))
        };
        let replaced = replaced_note(&m.links);
        let own_copies = kept_copy_note(&m.links);
        let all_paths = m.deploys_to.join("\n");
        let name = m.name.clone().unwrap_or_else(|| DELETED_MOD.into());

        // Dragging by the handle: the handle keeps the pointer while it
        // moves, and the row under the pointer is where the mod would go.
        let grab = move |event: PointerEvent| {
            event.prevent_default();
            if let Some(handle) = event
                .current_target()
                .and_then(|target| target.dyn_into::<leptos::web_sys::Element>().ok())
            {
                let _ = handle.set_pointer_capture(event.pointer_id());
            }
            dragging.set(Some(index));
            over.set(Some(index));
        };
        let drag = move |event: PointerEvent| {
            if dragging.get_untracked() != Some(index) {
                return;
            }
            let row = row_at(event.client_x(), event.client_y());
            if row.is_some() && row != over.get_untracked() {
                over.set(row);
            }
        };
        let drop = move |_: PointerEvent| {
            let target = over.get_untracked();
            dragging.set(None);
            over.set(None);
            if let Some(target) = target.filter(|&target| target != index) {
                move_to(target)(());
            }
        };
        let cancel = move |_: PointerEvent| {
            dragging.set(None);
            over.set(None);
        };
        let here = move || over.get() == Some(index);
        let from = move || dragging.get().filter(|&from| from != index);

        view! {
            <li
                class="mod-row"
                class:off=!active
                class:dragging={move || dragging.get() == Some(index)}
                class:drop-above={move || here() && from().is_some_and(|from| from > index)}
                class:drop-below={move || here() && from().is_some_and(|from| from < index)}
                data-index=index
            >
                <span
                    class="grip"
                    title="Drag to move"
                    on:pointerdown=grab
                    on:pointermove=drag
                    on:pointerup=drop
                    on:pointercancel=cancel
                >
                    {icon(Icon::Grip, 18)}
                </span>
                <input
                    type="checkbox"
                    aria-label=format!("Use {name} when playing")
                    title=if active { "On: in the game when you play" } else { "Off: left out of the game" }
                    prop:checked=active
                    on:change=toggle
                />
                <div class="mod-main">
                    <span class="name">{name.clone()}</span>
                    {m.problem.clone().map(|problem| view! { <p class="error">{problem_sentence(&problem)}</p> })}
                </div>
                <span class="chips">
                    {destination(&m.deploys_to)
                        .map(|goes| view! { <span class="chip" title=all_paths>{goes}</span> })}
                    {replaced.map(|(chip, note)| view! { <span class="chip note" title=note>{chip}</span> })}
                    {own_copies.map(|(chip, note)| view! { <span class="chip note" title=note>{chip}</span> })}
                </span>
                <span class="row-actions">
                    <button
                        class="icon-button"
                        aria-label="Move up"
                        title="Move up"
                        disabled=index == 0
                        on:click=move |_| move_to(index.saturating_sub(1))(())
                    >
                        {icon(Icon::Up, 16)}
                    </button>
                    <button
                        class="icon-button"
                        aria-label="Move down"
                        title="Move down"
                        disabled=index + 1 == count
                        on:click=move |_| move_to(index + 1)(())
                    >
                        {icon(Icon::Down, 16)}
                    </button>
                    <button
                        class="icon-button"
                        aria-label="Remove from this profile"
                        title="Take it out of this profile. Its files stay in the library."
                        on:click=remove
                    >
                        {icon(Icon::Cross, 16)}
                    </button>
                </span>
            </li>
        }
    };

    let playing = Playing::get();
    let standing = move || {
        let status = playing.status();
        let played = status
            .profile
            .filter(|p| p.slug == slug.get_value())
            .map(|_| status.phase);
        plan.get().and_then(Result::ok).map(|plan| {
            let standing = standing(&plan.state, played).map(|(text, class)| {
                view! {
                    <span class=format!("dot {class}") aria-hidden="true"></span>
                    {text}
                    " \u{b7} "
                }
            });
            view! { <p class="standing">{standing} {plan_mods_count(&plan)}</p> }
        })
    };

    view! {
        <section class="profile-page">
            <PageHeader title=name.get_value() below=standing>
                <button class="link" on:click=move |_| on_back.run(())>
                    "← All profiles"
                </button>
            </PageHeader>
            <PlayBar slug=slug.get_value() name=name.get_value() plan>
                <SaveSlots slug=slug.get_value() plan />
                <h3>"Mods, in load order" <Hint text=ORDER_HELP /></h3>
                {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
                <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                    {move || {
                        plan.get()
                            .map(|result| match result {
                                Ok(plan) if plan.mods.is_empty() => {
                                    let library_empty = library
                                        .get()
                                        .and_then(Result::ok)
                                        .is_some_and(|mods| mods.is_empty());
                                    view! { <NoModsYet library_empty /> }.into_any()
                                }
                                Ok(plan) => {
                                    let count = plan.mods.len();
                                    view! {
                                        <ol class="mod-rows">
                                            {plan
                                                .mods
                                                .into_iter()
                                                .enumerate()
                                                .map(|(index, m)| row((index, count, m)))
                                                .collect_view()}
                                        </ol>
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                            })
                    }}
                </Transition>
                {move || {
                let Some(Ok(mods)) = library.get() else {
                    return None;
                };
                // An empty library is the empty profile's to explain.
                if mods.is_empty() {
                    return None;
                }
                let options = addable(&mods, &in_profile());
                let add = Callback::new(move |id: String| {
                    let slug = slug.get_value();
                    run(Box::pin(async move { api::add_mod_to_profile(&slug, &id).await }))
                });
                Some(view! { <AddMod options add /> })
            }}
            </PlayBar>
        </section>
    }
}

/// In place of the mod rows while the profile has none: where its mods
/// come from. With an empty library, a button goes there, since that is
/// where mods are added first.
#[component]
fn NoModsYet(library_empty: bool) -> impl IntoView {
    let navigate = Navigate::get();
    let (lead, next) = no_mods_words(library_empty);
    view! {
        <div class="no-mods">
            <p class="first-lead">{lead}</p>
            <p class="muted">{next}</p>
            {(library_empty && navigate.is_some())
                .then(|| {
                    view! {
                        <button
                            class="big-action"
                            on:click=move |_| {
                                if let Some(navigate) = navigate {
                                    navigate.show(Screen::Library);
                                }
                            }
                        >
                            "Go to the library"
                        </button>
                    }
                })}
        </div>
    }
}

/// What an empty profile says, as `(lead, next step)`, by whether the
/// library has mods to choose from.
fn no_mods_words(library_empty: bool) -> (&'static str, &'static str) {
    if library_empty {
        (
            "No mods yet, and your library is empty.",
            "Mods go into the library first, starting with CLEO and Modloader. Then come back here to choose them.",
        )
    } else {
        (
            "No mods yet.",
            "Choose them from your library below, CLEO and Modloader first.",
        )
    }
}

/// A choice of library mods to add, with a button.
#[component]
fn AddMod(options: Vec<(String, String)>, add: Callback<String>) -> impl IntoView {
    if options.is_empty() {
        return view! { <p class="muted">"Every mod in the library is in this profile."</p> }
            .into_any();
    }
    let chosen = RwSignal::new(options[0].0.clone());
    view! {
        <div class="row add-mod">
            <select
                aria-label="A mod from the library"
                prop:value=move || chosen.get()
                on:change=move |event| chosen.set(event_target_value(&event))
            >
                {options
                    .into_iter()
                    .map(|(id, label)| view! { <option value=id>{label}</option> })
                    .collect_view()}
            </select>
            <button on:click=move |_| add.run(chosen.get_untracked())>
                {icon(Icon::Plus, 16)}
                <span>"Add to profile"</span>
            </button>
        </div>
    }
    .into_any()
}

/// The library mods that aren't in the profile yet, as `(id, label)`, by
/// name. A mod with a problem says so, since it can't be deployed until
/// it is fixed in the library.
fn addable(library: &[LibraryMod], in_profile: &[String]) -> Vec<(String, String)> {
    library
        .iter()
        .filter(|m| !in_profile.contains(&m.id))
        .map(|m| {
            let label = match m.problem {
                Some(_) => format!("{} (has a problem: see the library)", m.name),
                None => m.name.clone(),
            };
            (m.id.clone(), label)
        })
        .collect()
}

/// The index of the mod row under the point `x`, `y` of the window, if
/// there is one.
fn row_at(x: i32, y: i32) -> Option<usize> {
    #[allow(clippy::cast_precision_loss)] // window coordinates
    let element = document().element_from_point(x as f32, y as f32)?;
    element
        .closest(".mod-row")
        .ok()??
        .get_attribute("data-index")?
        .parse()
        .ok()
}

/// Where the profile stands, in a word or two for under its name, with
/// the class of the dot before them: from what playing is doing with it
/// (`played`), else from its plan's `state`. `None` while nothing needs
/// saying.
fn standing(
    state: &DeployState,
    played: Option<PlayPhase>,
) -> Option<(&'static str, &'static str)> {
    match (played, state) {
        (Some(PlayPhase::Starting), _) => Some(("Starting", "in")),
        (Some(PlayPhase::Playing), _) => Some(("Playing", "in")),
        (_, DeployState::NeedsRepair { .. }) => Some(("The game folder needs repair", "broken")),
        (_, DeployState::UpToDate | DeployState::OutOfDate(_)) => {
            Some(("Mods still in the game", "changed"))
        }
        (_, DeployState::NotDeployed | DeployState::OtherProfile { .. }) => None,
    }
}

/// How many mods the profile has, and how many are on.
fn plan_mods_count(plan: &DeployPlan) -> String {
    let on = plan.mods.iter().filter(|m| m.active).count();
    mods_count(plan.mods.len(), on)
}

/// Where a mod goes in the game (its rules' places, a folder counting
/// once), in a word or two: "modloader" when it all goes into Modloader's
/// folder, else the game folder, with how many places if more than one.
/// Nothing for a mod that goes nowhere, such as one with a problem.
fn destination(places: &[String]) -> Option<String> {
    Some(match places {
        [] => return None,
        _ if places.iter().all(|place| place.starts_with("modloader/")) => "modloader".into(),
        [_] => "game folder".into(),
        many => format!("game folder \u{b7} {} places", many.len()),
    })
}

/// Which of the mod's files this profile has its own copy of (the game
/// changed them while playing), if any: a short chip and what it means.
fn kept_copy_note(links: &[PlannedLink]) -> Option<(String, String)> {
    let paths: Vec<&str> = links
        .iter()
        .filter(|link| link.kept_copy)
        .map(|link| link.path.as_str())
        .collect();
    match paths.as_slice() {
        [] => None,
        [one] => Some((
            "own copy".into(),
            format!(
                "This profile uses its own copy of {one}, which the game changed while playing."
            ),
        )),
        many => Some((
            format!("{} own copies", many.len()),
            format!(
                "This profile uses its own copies of {} of these files, which the game changed while playing.",
                many.len()
            ),
        )),
    }
}

/// How many game files the mod's links replace, if any: a short chip and
/// what it means.
fn replaced_note(links: &[PlannedLink]) -> Option<(String, String)> {
    match links.iter().filter(|link| link.replaces_game_file).count() {
        0 => None,
        1 => Some((
            "replaces a game file".into(),
            "Replaces a game file, which is kept and put back when it's removed.".into(),
        )),
        count => Some((
            format!("replaces {count} game files"),
            format!("Replaces {count} game files, which are kept and put back when it's removed."),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(path: &str, replaces_game_file: bool) -> PlannedLink {
        PlannedLink {
            path: path.into(),
            source: format!("Mod/{path}"),
            replaces_game_file,
            kept_copy: false,
        }
    }

    fn library_mod(id: &str, name: &str, problem: Option<&str>) -> LibraryMod {
        LibraryMod {
            id: id.into(),
            name: name.into(),
            files: None,
            problem: problem.map(Into::into),
            folder_missing: false,
            warning: None,
            unfinished: None,
            left_out: Vec::new(),
        }
    }

    fn planned(active: bool) -> PlannedMod {
        PlannedMod {
            id: "mod-0001".into(),
            name: Some("Mod".into()),
            active,
            deploys_to: Vec::new(),
            links: Vec::new(),
            problem: None,
        }
    }

    fn plan_of(mods: Vec<PlannedMod>) -> DeployPlan {
        DeployPlan {
            mods,
            conflicts: Vec::new(),
            state: DeployState::NotDeployed,
            can_deploy: true,
            kept: samml_manifest::KeptPlan::default(),
        }
    }

    #[test]
    fn an_empty_profile_points_to_the_library_and_says_when_it_is_empty() {
        let (lead, next) = no_mods_words(false);
        assert_eq!(lead, "No mods yet.");
        assert!(next.contains("library below"));

        let (lead, next) = no_mods_words(true);
        assert!(lead.contains("library is empty"));
        assert!(next.contains("CLEO and Modloader"));
        assert!(!next.contains("below"));
    }

    #[test]
    fn where_a_mod_goes_is_said_in_a_word_or_two() {
        let places = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        assert_eq!(destination(&[]), None);
        assert_eq!(
            destination(&places(&["modloader/Ragdoll"])),
            Some("modloader".into())
        );
        assert_eq!(
            destination(&places(&["modloader/Ragdoll", "modloader/Ragdoll.ini"])),
            Some("modloader".into())
        );
        assert_eq!(destination(&places(&["cleo"])), Some("game folder".into()));
        assert_eq!(
            destination(&places(&["cleo", "CLEO.asi", "modloader/x"])),
            Some("game folder \u{b7} 3 places".into())
        );
    }

    #[test]
    fn under_its_name_a_profile_says_where_it_stands_and_how_many_mods_it_has() {
        let not = DeployState::NotDeployed;
        assert_eq!(standing(&not, None), None);
        assert_eq!(
            standing(&DeployState::OtherProfile { slug: None }, None),
            None
        );
        assert_eq!(
            standing(&DeployState::UpToDate, Some(PlayPhase::Playing)),
            Some(("Playing", "in"))
        );
        assert_eq!(
            standing(&not, Some(PlayPhase::Starting)),
            Some(("Starting", "in"))
        );
        assert_eq!(
            standing(&DeployState::UpToDate, None).unwrap().0,
            "Mods still in the game"
        );
        assert_eq!(
            standing(&DeployState::NeedsRepair { reason: "x".into() }, None)
                .unwrap()
                .1,
            "broken"
        );

        assert_eq!(plan_mods_count(&plan_of(vec![])), "No mods");
        assert_eq!(
            plan_mods_count(&plan_of(vec![planned(true), planned(false), planned(true)])),
            "3 mods, 2 on"
        );
    }

    #[test]
    fn the_profiles_own_copies_are_named() {
        let mut own = link("modloader/modloader.log", false);
        own.kept_copy = true;
        assert_eq!(kept_copy_note(&[link("a", false)]), None);
        assert_eq!(
            kept_copy_note(&[own.clone(), link("a", false)]).unwrap(),
            (
                "own copy".to_string(),
                "This profile uses its own copy of modloader/modloader.log, which the game changed while playing.".to_string()
            )
        );
        let (chip, note) = kept_copy_note(&[own.clone(), own]).unwrap();
        assert_eq!(chip, "2 own copies");
        assert!(note.contains("own copies of 2"));
    }

    #[test]
    fn replaced_game_files_are_counted() {
        assert_eq!(replaced_note(&[link("a", false)]), None);
        assert_eq!(
            replaced_note(&[link("a", true), link("b", false)]).unwrap(),
            (
                "replaces a game file".to_string(),
                "Replaces a game file, which is kept and put back when it's removed.".to_string()
            )
        );
        assert_eq!(
            replaced_note(&[link("a", true), link("b", true)]).unwrap(),
            (
                "replaces 2 game files".to_string(),
                "Replaces 2 game files, which are kept and put back when it's removed.".to_string()
            )
        );
    }

    #[test]
    fn only_mods_not_in_the_profile_can_be_added() {
        let library = [
            library_mod("cleo-1", "CLEO", None),
            library_mod("rag-2", "Ragdoll", None),
            library_mod("bad-3", "Bad ", Some("name ends in a space")),
        ];

        let options = addable(&library, &["cleo-1".to_string()]);

        assert_eq!(
            options,
            [
                ("rag-2".to_string(), "Ragdoll".to_string()),
                (
                    "bad-3".to_string(),
                    "Bad  (has a problem: see the library)".to_string()
                ),
            ]
        );
    }
}
