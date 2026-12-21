//! One profile: its deploy bar (whether it is in the game; deploying,
//! removing it and playing), its game saves by slot, its mods in deploy order, whether each is on,
//! where each goes in the game and any problem; adding mods from the
//! library, removing them (their files stay), turning them on and off, and
//! moving them up and down.
//!
//! Everything shown comes from the profile's deploy plan, which also lists
//! the links of mods that are off, so "Goes to" is filled in for every mod.
//! A mod that is missing from the library, or that comes before Modloader
//! when it deploys into `modloader/`, is shown with its problem.

use crate::api;
use crate::deploy_bar::DeployBar;
use crate::save_slots::SaveSlots;
use crate::widgets::{PageHeader, problem_sentence};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{LibraryMod, PlannedLink, PlannedMod};
use std::future::Future;
use std::pin::Pin;

/// How many game paths "Goes to" lists before saying how many more.
const SHOWN_PLACES: usize = 3;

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
            move |_| {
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
        view! {
            <tr class:off=!active>
                <td class="on">
                    <input
                        type="checkbox"
                        title=if active { "On: deployed with the profile" } else { "Off: not deployed" }
                        prop:checked=active
                        on:change=toggle
                    />
                </td>
                <td>
                    <span class="name">
                        {m.name.clone().unwrap_or_else(|| "Missing mod".into())}
                    </span>
                    {m.name.is_none().then(|| view! { <span class="muted">{format!(" ({})", m.id)}</span> })}
                    {m.problem.clone().map(|problem| view! { <p class="error">{problem_sentence(&problem)}</p> })}
                </td>
                <td title=all_paths>
                    {deploys_to(&m.deploys_to)}
                    {replaced.map(|note| view! { <p class="help">{note}</p> })}
                    {own_copies.map(|note| view! { <p class="help">{note}</p> })}
                </td>
                <td class="actions">
                    <button title="Deploy earlier" disabled=index == 0 on:click=move_to(index.saturating_sub(1))>
                        "↑"
                    </button>
                    <button title="Deploy later" disabled=index + 1 == count on:click=move_to(index + 1)>
                        "↓"
                    </button>
                    <button title="Take it out of this profile. Its files stay in the library." on:click=remove>
                        "Remove"
                    </button>
                </td>
            </tr>
        }
    };

    view! {
        <section>
            <PageHeader title=name.get_value()>
                <button class="link" on:click=move |_| on_back.run(())>
                    "← All profiles"
                </button>
            </PageHeader>
            <DeployBar slug=slug.get_value() name=name.get_value() plan />
            <SaveSlots slug=slug.get_value() plan />
            {move || error.get().map(|error| view! { <p class="error">{error}</p> })}
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    plan.get()
                        .map(|result| match result {
                            Ok(plan) if plan.mods.is_empty() => {
                                view! {
                                    <p class="muted">"This profile has no mods yet. Add some from the library below."</p>
                                }
                                    .into_any()
                            }
                            Ok(plan) => {
                                let count = plan.mods.len();
                                view! {
                                    <p class="help">
                                        "Mods deploy from top to bottom; when two put a file in the same place, the lower one wins. CLEO and Modloader go above the mods that need them."
                                    </p>
                                    <table class="profile-mods">
                                        <thead>
                                            <tr>
                                                <th>"On"</th>
                                                <th>"Mod"</th>
                                                <th>"Goes to"</th>
                                                <th></th>
                                            </tr>
                                        </thead>
                                        <tbody>
                                            {plan
                                                .mods
                                                .into_iter()
                                                .enumerate()
                                                .map(|(index, m)| row((index, count, m)))
                                                .collect_view()}
                                        </tbody>
                                    </table>
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
            <h3>"Add a mod"</h3>
            {move || {
                let options = library
                    .get()
                    .and_then(Result::ok)
                    .map(|mods| addable(&mods, &in_profile()))
                    .unwrap_or_default();
                let add = Callback::new(move |id: String| {
                    let slug = slug.get_value();
                    run(Box::pin(async move { api::add_mod_to_profile(&slug, &id).await }))
                });
                view! { <AddMod options add /> }
            }}
        </section>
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
        <div class="row">
            <select prop:value=move || chosen.get() on:change=move |event| chosen.set(event_target_value(&event))>
                {options
                    .into_iter()
                    .map(|(id, label)| view! { <option value=id>{label}</option> })
                    .collect_view()}
            </select>
            <button on:click=move |_| add.run(chosen.get_untracked())>"Add"</button>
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

/// Where a mod goes in the game (its rules' places, a folder counting
/// once), in short: the first few paths and how many more.
fn deploys_to(places: &[String]) -> String {
    if places.is_empty() {
        return "\u{2014}".into();
    }
    let mut text = places[..places.len().min(SHOWN_PLACES)].join(", ");
    if places.len() > SHOWN_PLACES {
        text.push_str(&format!(" and {} more", places.len() - SHOWN_PLACES));
    }
    text
}

/// Says which of the mod's files this profile has its own copy of (the
/// game changed them while playing), if any.
fn kept_copy_note(links: &[PlannedLink]) -> Option<String> {
    let paths: Vec<&str> = links
        .iter()
        .filter(|link| link.kept_copy)
        .map(|link| link.path.as_str())
        .collect();
    match paths.as_slice() {
        [] => None,
        [one] => Some(format!(
            "This profile uses its own copy of {one}, which the game changed while playing."
        )),
        many => Some(format!(
            "This profile uses its own copies of {} of these files, which the game changed while playing.",
            many.len()
        )),
    }
}

/// Says how many game files the mod's links replace, if any.
fn replaced_note(links: &[PlannedLink]) -> Option<String> {
    match links.iter().filter(|link| link.replaces_game_file).count() {
        0 => None,
        1 => Some("Replaces a game file, which is kept and put back when it's removed.".into()),
        count => Some(format!(
            "Replaces {count} game files, which are kept and put back when it's removed."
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
            left_out: Vec::new(),
        }
    }

    #[test]
    fn goes_to_lists_a_few_paths_then_how_many_more() {
        assert_eq!(deploys_to(&[]), "\u{2014}");
        assert_eq!(
            deploys_to(&["modloader/Ragdoll".to_string()]),
            "modloader/Ragdoll"
        );
        let many: Vec<_> = ["a", "b", "c", "d", "e"].map(String::from).into();
        assert_eq!(deploys_to(&many), "a, b, c and 2 more");
    }

    #[test]
    fn the_profiles_own_copies_are_named() {
        let mut own = link("modloader/modloader.log", false);
        own.kept_copy = true;
        assert_eq!(kept_copy_note(&[link("a", false)]), None);
        assert_eq!(
            kept_copy_note(&[own.clone(), link("a", false)]).unwrap(),
            "This profile uses its own copy of modloader/modloader.log, which the game changed while playing."
        );
        assert!(
            kept_copy_note(&[own.clone(), own])
                .unwrap()
                .contains("own copies of 2")
        );
    }

    #[test]
    fn replaced_game_files_are_counted() {
        assert_eq!(replaced_note(&[link("a", false)]), None);
        assert_eq!(
            replaced_note(&[link("a", true), link("b", false)]).unwrap(),
            "Replaces a game file, which is kept and put back when it's removed."
        );
        assert_eq!(
            replaced_note(&[link("a", true), link("b", true)]).unwrap(),
            "Replaces 2 game files, which are kept and put back when it's removed."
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
