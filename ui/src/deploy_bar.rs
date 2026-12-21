//! A profile's deploy bar: whether the game folder matches the profile, and
//! the actions that change that (deploy, remove from the game, repair) or
//! use it (play).
//!
//! It goes around the rest of the profile's page: what needs the player's
//! attention (what changed, what blocks deploying, conflicts) above it, and
//! the actions in a bar held to the bottom of the window below it, so Play
//! is always in reach. The bar says where the profile stands and what the
//! last action did; its main action (deploy, play or repair) is the big one
//! on the right.
//!
//! Everything shown comes from the profile's deploy plan, which the bar
//! loads again after every action, also a failed one, so it always shows
//! the game folder as it is. Deploying is all or nothing in the core, and
//! a failed deploy can always be removed again; the bar only reports what
//! happened. It doesn't deploy while files are still being copied into the
//! library ([`Copies`]), so a mod is never linked half copied.
//!
//! Conflicts (two active mods putting a file in the same place) are
//! warnings: the lower mod wins, and the bar lists them with the winner.

use crate::api;
use crate::icons::{Icon, icon};
use crate::import_form::Copies;
use crate::widgets::{SHOWN_PATHS, shown};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{
    DeployDrift, DeployPlan, DeployReport, DeployState, DeployedInfo, KeptProblem, KeptReport,
    PlanConflict, RepairReport,
};

/// What repairing does, said before the player chooses it.
const REPAIR_HELP: &str = "Repair takes SAMML's links out of the game folder and puts back the game files and game saves it moved aside. Any it can't put back, because something else is in their place now, are moved to .samml_unrestored (in the game folder, or the saves folder) for you to check. Nothing else is touched.";

/// An action the bar runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Deploy,
    Clean,
    Repair,
    Play,
}

/// The deploy bar of the profile `slug` called `name`, whose deploy plan is
/// `plan`, around `children` (the rest of the profile's page); the bar
/// reloads the plan after each action.
#[component]
pub fn DeployBar(
    slug: String,
    name: String,
    plan: LocalResource<Result<DeployPlan, String>>,
    children: Children,
) -> impl IntoView {
    let slug = StoredValue::new(slug);
    let name = StoredValue::new(name);
    let deployed = LocalResource::new(api::deployed);
    let copies = Copies::get();
    let busy = RwSignal::new(None::<Action>);
    // What the last action did, or why it failed.
    let outcome = RwSignal::new(None::<Result<String, String>>);
    // Set when the bar reloads the plan after an action. Any other reload
    // means the profile changed some other way, which makes what the last
    // action did old news.
    let reloading_after_action = StoredValue::new(false);
    Effect::new(move |_| {
        plan.track();
        if reloading_after_action.get_value() {
            reloading_after_action.set_value(false);
        } else if outcome.with_untracked(Option::is_some) {
            outcome.set(None);
        }
    });

    let act = move |action: Action| {
        move |_| {
            let slug = slug.get_value();
            let name = name.get_value();
            busy.set(Some(action));
            outcome.set(None);
            spawn_local(async move {
                let result = match action {
                    Action::Deploy => api::deploy(&slug)
                        .await
                        .map(|report| deployed_text(&name, &report)),
                    Action::Clean => api::clean().await.map(|kept| cleaned_text(kept.as_ref())),
                    Action::Repair => api::repair().await.map(|report| repair_text(&report)),
                    Action::Play => api::launch().await.map(|()| STARTED.to_string()),
                };
                // The player may have left the profile meanwhile.
                if busy.try_set(None).is_some() {
                    return;
                }
                outcome.set(Some(result));
                reloading_after_action.set_value(true);
                plan.refetch();
                deployed.refetch();
            });
        }
    };
    // The main action is the big button; the others are plain.
    let button = move |action: Action, label: String, main: bool, enabled: Signal<bool>| {
        let star = (main && action == Action::Play).then(|| icon(Icon::Star, 22));
        view! {
            <button
                class:big-action=main
                disabled=move || busy.get().is_some() || !enabled.get()
                on:click=act(action)
            >
                {star}
                <span>
                    {move || {
                        if busy.get() == Some(action) {
                            busy_label(action).to_string()
                        } else {
                            label.clone()
                        }
                    }}
                </span>
            </button>
        }
    };

    // What needs the player's attention, above the page.
    let notes = move |plan: DeployPlan| {
        view! {
            {match &plan.state {
                DeployState::OutOfDate(drift) => Some(drift_view(drift).into_any()),
                DeployState::NeedsRepair { .. } => {
                    Some(view! { <p class="help">{REPAIR_HELP}</p> }.into_any())
                }
                _ => None,
            }}
            {kept_plan_text(&plan).map(|text| view! { <p class="help">{text}</p> })}
            {blocked_text(&plan).map(|text| view! { <p class="error">{text}</p> })}
            {conflicts_view(&plan.conflicts)}
        }
    };

    let bar = move |plan: DeployPlan| {
        let info = deployed.get().and_then(Result::ok).flatten();
        let state = plan.state.clone();
        let this_deployed = matches!(state, DeployState::UpToDate | DeployState::OutOfDate(_));
        let needs_repair = matches!(state, DeployState::NeedsRepair { .. });
        let can_deploy = plan.can_deploy;
        let deploy = deploy_label(&state).map(|label| {
            button(
                Action::Deploy,
                label.into(),
                true,
                Signal::derive(move || can_deploy && !copies.running()),
            )
        });
        let play = this_deployed.then(|| {
            button(
                Action::Play,
                "Play".into(),
                !matches!(state, DeployState::OutOfDate(_)),
                Signal::stored(true),
            )
        });
        let clean = clean_label(&state, info.as_ref())
            .map(|label| button(Action::Clean, label, false, Signal::stored(true)));
        let repair = needs_repair.then(|| {
            button(
                Action::Repair,
                "Repair the game folder".into(),
                true,
                Signal::stored(true),
            )
        });
        let waiting = deploy_label(&state).is_some() && can_deploy;
        view! {
            <div class="deploy-standing">
                <p class="deploy-state">{state_text(&state, info.as_ref())}</p>
                {move || {
                    (waiting && copies.running())
                        .then(|| {
                            view! {
                                <p class="help">
                                    "Files are being copied into the library. Deploy once they are in."
                                </p>
                            }
                        })
                }}
            </div>
            // The plain actions first, so the main one ends up on the right.
            <div class="deploy-actions">{clean} {play} {deploy} {repair}</div>
        }
    };

    view! {
        <div class="deploy-notes">{move || plan.get().and_then(Result::ok).map(notes)}</div>
        {children()}
        <div class="action-bar">
            {move || {
                outcome
                    .get()
                    .map(|outcome| match outcome {
                        Ok(text) => view! { <p class="done">{text}</p> }.into_any(),
                        Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                    })
            }}
            <div class="action-row">{move || plan.get().and_then(Result::ok).map(bar)}</div>
        </div>
    }
}

/// What changed since the profile was deployed, folded away.
fn drift_view(drift: &DeployDrift) -> impl IntoView + use<> {
    let groups = drift_groups(drift);
    view! {
        <details>
            <summary>"What changed"</summary>
            {groups
                .into_iter()
                .map(|(label, paths)| {
                    view! {
                        <p class="label">{label}</p>
                        <ul class="paths">
                            {shown(&paths).into_iter().map(|path| view! { <li>{path}</li> }).collect_view()}
                        </ul>
                    }
                })
                .collect_view()}
        </details>
    }
}

/// The conflicts, folded away under how many there are.
fn conflicts_view(conflicts: &[PlanConflict]) -> Option<impl IntoView + use<>> {
    if conflicts.is_empty() {
        return None;
    }
    let lines: Vec<String> = conflicts.iter().map(conflict_text).collect();
    Some(view! {
        <details class="conflicts">
            <summary>{conflicts_summary(conflicts.len())}</summary>
            <p class="help">
                "The mod lower in the list wins. That is often what you want, such as one texture pack over another; move mods up or down to change which one wins."
            </p>
            <ul class="paths">
                {shown(&lines).into_iter().map(|line| view! { <li>{line}</li> }).collect_view()}
            </ul>
        </details>
    })
}

/// What the action is doing, on its button.
fn busy_label(action: Action) -> &'static str {
    match action {
        Action::Deploy => "Deploying…",
        Action::Clean => "Removing…",
        Action::Repair => "Repairing…",
        Action::Play => "Starting…",
    }
}

/// Where the game folder stands with this profile.
fn state_text(state: &DeployState, deployed: Option<&DeployedInfo>) -> String {
    match state {
        DeployState::NotDeployed => "No profile is in the game right now.".into(),
        DeployState::OtherProfile { .. } => match deployed.map(|d| d.name.as_deref()) {
            Some(Some(name)) => {
                format!("\u{201c}{name}\u{201d} is in the game right now, not this profile.")
            }
            Some(None) => "A profile that has since been deleted is in the game right now.".into(),
            None => "Another profile is in the game right now.".into(),
        },
        DeployState::UpToDate => "This profile is in the game, and up to date.".into(),
        DeployState::OutOfDate(drift) => format!(
            "This profile is in the game, but it has changed since it was deployed ({}). Deploy it again to bring the changes in.",
            changes_text(drift)
        ),
        DeployState::NeedsRepair { reason } => format!(
            "SAMML can't trust its record of what it put in the game folder: {reason}. Repair the game folder before deploying or removing anything."
        ),
    }
}

/// "3 changes".
fn changes_text(drift: &DeployDrift) -> String {
    match drift.missing.len() + drift.stale.len() + drift.changed.len() {
        1 => "1 change".into(),
        n => format!("{n} changes"),
    }
}

/// The deploy button's label, if deploying makes sense now.
fn deploy_label(state: &DeployState) -> Option<&'static str> {
    match state {
        DeployState::NotDeployed => Some("Deploy"),
        DeployState::OtherProfile { .. } => Some("Deploy this profile instead"),
        DeployState::OutOfDate(_) => Some("Deploy again"),
        DeployState::UpToDate | DeployState::NeedsRepair { .. } => None,
    }
}

/// The label for removing what is deployed, if anything is and it can be
/// removed: this profile, or the other one in the game.
fn clean_label(state: &DeployState, deployed: Option<&DeployedInfo>) -> Option<String> {
    match state {
        DeployState::UpToDate | DeployState::OutOfDate(_) => Some("Remove from the game".into()),
        DeployState::OtherProfile { .. } => Some(match deployed.and_then(|d| d.name.as_deref()) {
            Some(name) => format!("Remove \u{201c}{name}\u{201d} from the game"),
            None => "Remove it from the game".into(),
        }),
        DeployState::NotDeployed | DeployState::NeedsRepair { .. } => None,
    }
}

/// Why the profile can't be deployed, naming the mods to fix, unless the
/// reason is that the game folder needs a repair (said separately).
fn blocked_text(plan: &DeployPlan) -> Option<String> {
    if plan.can_deploy || matches!(plan.state, DeployState::NeedsRepair { .. }) {
        return None;
    }
    let names: Vec<String> = plan
        .mods
        .iter()
        .filter(|m| m.active && m.problem.is_some())
        .map(|m| {
            m.name
                .clone()
                .unwrap_or_else(|| format!("Missing mod ({})", m.id))
        })
        .collect();
    Some(match names.as_slice() {
        [] => "This profile can't be deployed right now.".into(),
        [one] => format!(
            "Fix or turn off \u{201c}{one}\u{201d} before deploying: the list below says what is wrong."
        ),
        _ => format!(
            "Fix or turn off these mods before deploying: {}. The list below says what is wrong.",
            and_list(
                &names
                    .iter()
                    .map(|n| format!("\u{201c}{n}\u{201d}"))
                    .collect::<Vec<_>>()
            )
        ),
    })
}

/// "1 place in the game gets files from more than one mod".
fn conflicts_summary(count: usize) -> String {
    match count {
        1 => "1 place in the game gets files from more than one mod".into(),
        n => format!("{n} places in the game get files from more than one mod"),
    }
}

/// One conflict, saying which mod wins.
fn conflict_text(conflict: &PlanConflict) -> String {
    let winner = conflict.mods.last().map(String::as_str).unwrap_or_default();
    format!(
        "{}: from {}; {winner} wins",
        conflict.path,
        and_list(&conflict.mods)
    )
}

/// The non-empty groups of a drift, with what each means.
fn drift_groups(drift: &DeployDrift) -> Vec<(&'static str, Vec<String>)> {
    [
        ("Deploying again adds", &drift.missing),
        ("Deploying again takes out", &drift.stale),
        ("Deploying again updates", &drift.changed),
    ]
    .into_iter()
    .filter(|(_, paths)| !paths.is_empty())
    .map(|(label, paths)| (label, paths.clone()))
    .collect()
}

/// "A", "A and B", "A, B and C".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the profile keeps from playing, said while it is not deployed or
/// is: how many files, any that can't go back in, and why game saves
/// aren't swapped, if they aren't.
fn kept_plan_text(plan: &DeployPlan) -> Option<String> {
    let deployed = matches!(
        plan.state,
        DeployState::UpToDate | DeployState::OutOfDate(_)
    );
    let mut text = Vec::new();
    match (plan.kept.files, deployed) {
        (0, _) => {}
        (1, false) => text.push(
            "This profile keeps 1 file from playing, which goes back in when it is deployed."
                .to_string(),
        ),
        (n, false) => text.push(format!(
            "This profile keeps {n} files from playing, which go back in when it is deployed."
        )),
        (1, true) => {
            text.push("The 1 file this profile kept from playing is in the game.".to_string())
        }
        (n, true) => text.push(format!(
            "The {n} files this profile kept from playing are in the game."
        )),
    }
    if !plan.kept.cannot_place.is_empty() {
        text.push(cannot_place_text(&plan.kept.cannot_place));
    }
    // The profile's own saves are shown by `save_slots`.
    if let Some(why) = &plan.kept.saves_not_swapped {
        text.push(not_swapped_text(why));
    }
    (!text.is_empty()).then(|| text.join(" "))
}

/// Why game saves aren't swapped, and what that means.
fn not_swapped_text(why: &str) -> String {
    format!(
        "Game saves aren't kept per profile: {why}. The saves there are shared, as without SAMML."
    )
}

/// The save slots of save files (`GTASAsf3.b` is slot 3), as
/// "slot 3" or "slots 1 and 3".
fn slots_text(saves: &[String]) -> String {
    let slots: Vec<String> = saves
        .iter()
        .map(|name| {
            name.get(7..name.len().saturating_sub(2))
                .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .map_or_else(|| name.clone(), str::to_string)
        })
        .collect();
    let word = if slots.len() == 1 { "slot" } else { "slots" };
    format!("{word} {}", and_list(&slots))
}

/// What deploying the profile `name` did, after keeping the files of the
/// profile that was in before.
fn deployed_text(name: &str, report: &DeployReport) -> String {
    // The saves from before the previous profile went in are set aside
    // again straight away, so only that is said.
    let mut text: Vec<String> = report
        .previous
        .iter()
        .filter_map(|kept| kept_text(kept, false))
        .collect();
    text.push(format!(
        "Deployed \u{201c}{name}\u{201d}: its mods are in the game."
    ));
    match report.put_back {
        0 => {}
        1 => text.push("1 file it kept from playing is back in too.".into()),
        n => text.push(format!("{n} files it kept from playing are back in too.")),
    }
    if !report.not_put_back.is_empty() {
        text.push(cannot_place_text(&report.not_put_back));
    }
    match report.saves_put_in {
        0 => {}
        1 => text.push("Its game save is in too.".into()),
        n => text.push(format!("Its {n} game saves are in too.")),
    }
    match report.saves_set_aside {
        0 => {}
        1 => text.push(format!(
            "The game save from playing without a profile is set aside until you remove \u{201c}{name}\u{201d} from the game."
        )),
        n => text.push(format!(
            "The {n} game saves from playing without a profile are set aside until you remove \u{201c}{name}\u{201d} from the game."
        )),
    }
    if let Some(why) = &report.saves_not_swapped {
        text.push(not_swapped_text(why));
    }
    text.join(" ")
}

/// What removing the deployed mods did, and what was kept from playing.
fn cleaned_text(kept: Option<&KeptReport>) -> String {
    let mut text = vec![CLEANED.to_string()];
    text.extend(kept.and_then(|kept| kept_text(kept, true)));
    text.join(" ")
}

/// What removing the deployed mods did.
const CLEANED: &str = "Removed the mods from the game and put back the game files they replaced. The mods are still in the library.";

/// What was kept for a profile as it left the game, if anything was, and
/// whether the saves from before it went in are back (`restored`).
fn kept_text(report: &KeptReport, restored: bool) -> Option<String> {
    let whose = match &report.name {
        Some(name) => format!("\u{201c}{name}\u{201d}"),
        None => "the deleted profile".into(),
    };
    let mut text = Vec::new();
    if !report.kept.is_empty() {
        let back = if report.kept.len() == 1 {
            "It goes"
        } else {
            "They go"
        };
        text.push(format!(
            "Kept what was made while playing for {whose}: {}. {back} back in when you deploy it again.",
            short_list(&report.kept)
        ));
    }
    if !report.changed_in_library.is_empty() {
        text.push(format!(
            "The game changed {} in the mod library, so {whose} keeps its own copy from now on.",
            short_list(&report.changed_in_library)
        ));
    }
    if !report.saves.is_empty() {
        text.push(format!(
            "Kept the game saves in {} for {whose}.",
            slots_text(&report.saves)
        ));
    }
    match report.saves_restored {
        _ if !restored => {}
        0 => {}
        1 => text.push("The game save from playing without a profile is back.".into()),
        n => text.push(format!(
            "The {n} game saves from playing without a profile are back."
        )),
    }
    (!text.is_empty()).then(|| text.join(" "))
}

/// Which kept files can't go back into the game, and why.
fn cannot_place_text(problems: &[KeptProblem]) -> String {
    let lines: Vec<String> = problems
        .iter()
        .map(|p| format!("{} ({})", p.path, p.reason))
        .collect();
    format!(
        "Some can't go back in right now, and stay kept: {}.",
        short_list(&lines)
    )
}

/// What playing did: Steam starts the game in its own time.
const STARTED: &str = "Asked Steam to start the game.";

/// What a repair did.
fn repair_text(report: &RepairReport) -> String {
    let mut done = Vec::new();
    match report.removed_links.len() {
        0 => {}
        1 => done.push("took out 1 of SAMML's links".to_string()),
        n => done.push(format!("took out {n} of SAMML's links")),
    }
    match report.restored.len() {
        0 => {}
        1 => done.push("put back 1 game file".to_string()),
        n => done.push(format!("put back {n} game files")),
    }
    match report.saves_restored.len() {
        0 => {}
        1 => done.push("put back 1 game save".to_string()),
        n => done.push(format!("put back {n} game saves")),
    }
    let mut text = if done.is_empty() {
        "Repaired the game folder: nothing of SAMML's was left in it.".to_string()
    } else {
        format!("Repaired the game folder: {}.", and_list(&done))
    };
    match report.set_aside.as_slice() {
        [] => {}
        [one] => text.push_str(&format!(
            " 1 backed-up game file couldn't be put back, because something else is in its place now. It is in .samml_unrestored in the game folder: {one}."
        )),
        many => text.push_str(&format!(
            " {} backed-up game files couldn't be put back, because something else is in their place now. They are in .samml_unrestored in the game folder: {}.",
            many.len(),
            short_list(many)
        )),
    }
    if !report.saves_unrestored.is_empty() {
        let (n, them) = match report.saves_unrestored.len() {
            1 => ("1 game save".to_string(), "It is"),
            n => (format!("{n} game saves"), "They are"),
        };
        text.push_str(&format!(
            " {n} set aside by SAMML couldn't be put back, because another save is in the same slot now. {them} in .samml_unrestored in the game's saves folder: {}.",
            slots_text(&report.saves_unrestored)
        ));
    }
    text
}

/// [`and_list`] of at most [`SHOWN_PATHS`] items, then how many more.
fn short_list(items: &[String]) -> String {
    if items.len() <= SHOWN_PATHS {
        return and_list(items);
    }
    format!(
        "{} and {} more",
        items[..SHOWN_PATHS].join(", "),
        items.len() - SHOWN_PATHS
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_manifest::{KeptPlan, PlannedMod};

    fn info(name: Option<&str>) -> DeployedInfo {
        DeployedInfo {
            slug: "other".into(),
            name: name.map(Into::into),
        }
    }

    fn drift(missing: &[&str], stale: &[&str], changed: &[&str]) -> DeployDrift {
        let list = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect();
        DeployDrift {
            missing: list(missing),
            stale: list(stale),
            changed: list(changed),
        }
    }

    fn planned(name: Option<&str>, active: bool, problem: Option<&str>) -> PlannedMod {
        PlannedMod {
            id: "mod-0001".into(),
            name: name.map(Into::into),
            active,
            deploys_to: Vec::new(),
            links: Vec::new(),
            problem: problem.map(Into::into),
        }
    }

    fn plan(state: DeployState, can_deploy: bool, mods: Vec<PlannedMod>) -> DeployPlan {
        DeployPlan {
            mods,
            conflicts: Vec::new(),
            state,
            can_deploy,
            kept: KeptPlan::default(),
        }
    }

    #[test]
    fn each_state_says_where_the_game_folder_stands() {
        let other = DeployState::OtherProfile {
            slug: Some("other".into()),
        };
        assert_eq!(
            state_text(&DeployState::NotDeployed, None),
            "No profile is in the game right now."
        );
        assert_eq!(
            state_text(&other, Some(&info(Some("Vanilla Plus")))),
            "\u{201c}Vanilla Plus\u{201d} is in the game right now, not this profile."
        );
        assert!(state_text(&other, Some(&info(None))).contains("since been deleted"));
        assert!(state_text(&other, None).starts_with("Another profile"));
        assert!(state_text(&DeployState::UpToDate, None).contains("up to date"));
        let out_of_date = DeployState::OutOfDate(drift(&["a", "b"], &["c"], &[]));
        assert!(state_text(&out_of_date, None).contains("(3 changes). Deploy it again"));
        let broken = DeployState::NeedsRepair {
            reason: "the record cannot be read".into(),
        };
        assert!(state_text(&broken, None).contains(": the record cannot be read. Repair"));
    }

    #[test]
    fn the_buttons_follow_the_state() {
        let other = DeployState::OtherProfile { slug: None };
        let out_of_date = DeployState::OutOfDate(DeployDrift::default());
        let broken = DeployState::NeedsRepair { reason: "x".into() };

        assert_eq!(deploy_label(&DeployState::NotDeployed), Some("Deploy"));
        assert_eq!(deploy_label(&other), Some("Deploy this profile instead"));
        assert_eq!(deploy_label(&out_of_date), Some("Deploy again"));
        assert_eq!(deploy_label(&DeployState::UpToDate), None);
        assert_eq!(deploy_label(&broken), None);

        assert_eq!(clean_label(&DeployState::NotDeployed, None), None);
        assert_eq!(clean_label(&broken, None), None);
        assert_eq!(
            clean_label(&DeployState::UpToDate, None).as_deref(),
            Some("Remove from the game")
        );
        assert_eq!(
            clean_label(&other, Some(&info(Some("Graphics")))).as_deref(),
            Some("Remove \u{201c}Graphics\u{201d} from the game")
        );
        assert_eq!(
            clean_label(&other, Some(&info(None))).as_deref(),
            Some("Remove it from the game")
        );
    }

    #[test]
    fn a_blocked_deploy_names_the_active_mods_to_fix() {
        let mods = vec![
            planned(Some("Ragdoll"), true, Some("its folder is missing")),
            planned(None, true, Some("it is not in the library")),
            planned(Some("Off"), false, Some("its folder is missing")),
            planned(Some("Fine"), true, None),
        ];
        let blocked = blocked_text(&plan(DeployState::NotDeployed, false, mods)).unwrap();
        assert_eq!(
            blocked,
            "Fix or turn off these mods before deploying: \u{201c}Ragdoll\u{201d} and \u{201c}Missing mod (mod-0001)\u{201d}. The list below says what is wrong."
        );

        let one = vec![planned(Some("Ragdoll"), true, Some("x"))];
        assert!(
            blocked_text(&plan(DeployState::NotDeployed, false, one))
                .unwrap()
                .starts_with("Fix or turn off \u{201c}Ragdoll\u{201d} before")
        );
        assert_eq!(
            blocked_text(&plan(DeployState::NotDeployed, true, vec![])),
            None
        );
        let broken = DeployState::NeedsRepair { reason: "x".into() };
        assert_eq!(
            blocked_text(&plan(broken, false, vec![])),
            None,
            "the repair is explained instead"
        );
    }

    #[test]
    fn conflicts_say_which_mod_wins() {
        let conflict = PlanConflict {
            path: "models/particle.txd".into(),
            mods: vec![
                "Full HD Water".into(),
                "Remastered".into(),
                "New Great Effects".into(),
            ],
        };
        assert_eq!(
            conflict_text(&conflict),
            "models/particle.txd: from Full HD Water, Remastered and New Great Effects; New Great Effects wins"
        );
        assert_eq!(
            conflicts_summary(1),
            "1 place in the game gets files from more than one mod"
        );
        assert!(conflicts_summary(4).starts_with("4 places"));
    }

    #[test]
    fn what_changed_is_grouped_and_long_lists_are_cut() {
        let groups = drift_groups(&drift(&["a"], &[], &["b", "c"]));
        assert_eq!(
            groups,
            [
                ("Deploying again adds", vec!["a".to_string()]),
                (
                    "Deploying again updates",
                    vec!["b".to_string(), "c".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn a_repair_says_what_it_did_and_what_needs_checking() {
        assert_eq!(
            repair_text(&RepairReport::default()),
            "Repaired the game folder: nothing of SAMML's was left in it."
        );
        let report = RepairReport {
            removed_links: vec!["a".into(), "b".into()],
            restored: vec!["data/x.dat".into()],
            set_aside: vec!["data/y.dat".into()],
            ..RepairReport::default()
        };
        assert_eq!(
            repair_text(&report),
            "Repaired the game folder: took out 2 of SAMML's links and put back 1 game file. 1 backed-up game file couldn't be put back, because something else is in its place now. It is in .samml_unrestored in the game folder: data/y.dat."
        );
        let report = RepairReport {
            set_aside: vec!["a.dat".into(), "b.dat".into()],
            ..RepairReport::default()
        };
        assert_eq!(
            repair_text(&report),
            "Repaired the game folder: nothing of SAMML's was left in it. 2 backed-up game files couldn't be put back, because something else is in their place now. They are in .samml_unrestored in the game folder: a.dat and b.dat."
        );
    }

    #[test]
    fn deploying_and_removing_say_what_was_kept_and_put_back() {
        let kept = KeptReport {
            slug: "old".into(),
            name: Some("Old".into()),
            kept: vec!["cleo.log".into(), "cleo/cleo_saves".into()],
            changed_in_library: vec!["modloader/modloader.log".into()],
            ..KeptReport::default()
        };
        let report = DeployReport {
            previous: Some(kept.clone()),
            put_back: 2,
            not_put_back: vec![KeptProblem {
                path: "x".into(),
                reason: "a mod puts a folder there".into(),
            }],
            ..DeployReport::default()
        };

        let text = deployed_text("New", &report);

        assert!(text.starts_with(
            "Kept what was made while playing for \u{201c}Old\u{201d}: cleo.log and cleo/cleo_saves. They go back in"
        ));
        assert!(text.contains("\u{201c}Old\u{201d} keeps its own copy from now on"));
        assert!(text.contains("2 files it kept from playing are back in too."));
        assert!(text.ends_with("stay kept: x (a mod puts a folder there)."));
        assert_eq!(
            deployed_text("New", &DeployReport::default()),
            "Deployed \u{201c}New\u{201d}: its mods are in the game."
        );

        assert_eq!(cleaned_text(None), CLEANED);
        let nothing = KeptReport {
            kept: vec![],
            changed_in_library: vec![],
            ..kept.clone()
        };
        assert_eq!(cleaned_text(Some(&nothing)), CLEANED);
        let deleted = KeptReport { name: None, ..kept };
        assert!(cleaned_text(Some(&deleted)).contains("for the deleted profile"));
    }

    #[test]
    fn deploying_and_removing_say_what_happened_to_the_game_saves() {
        let report = DeployReport {
            previous: Some(KeptReport {
                slug: "old".into(),
                name: Some("Old".into()),
                saves: vec!["GTASAsf1.b".into(), "GTASAsf3.b".into()],
                saves_restored: 1,
                ..KeptReport::default()
            }),
            saves_put_in: 2,
            saves_set_aside: 1,
            ..DeployReport::default()
        };
        let text = deployed_text("New", &report);
        assert!(text.contains("Kept the game saves in slots 1 and 3 for \u{201c}Old\u{201d}."));
        assert!(!text.contains("is back"), "it is set aside again at once");
        assert!(text.contains("Its 2 game saves are in too."));
        assert!(text.ends_with(
            "The game save from playing without a profile is set aside until you remove \u{201c}New\u{201d} from the game."
        ));
        assert!(
            cleaned_text(report.previous.as_ref())
                .ends_with("The game save from playing without a profile is back.")
        );

        let report = DeployReport {
            saves_not_swapped: Some("the game hasn't been started through Steam yet".into()),
            ..DeployReport::default()
        };
        assert!(deployed_text("New", &report).ends_with(
            "Game saves aren't kept per profile: the game hasn't been started through Steam yet. The saves there are shared, as without SAMML."
        ));

        let report = RepairReport {
            saves_restored: vec!["GTASAsf1.b".into()],
            saves_unrestored: vec!["GTASAsf2.b".into()],
            ..RepairReport::default()
        };
        assert_eq!(
            repair_text(&report),
            "Repaired the game folder: put back 1 game save. 1 game save set aside by SAMML couldn't be put back, because another save is in the same slot now. It is in .samml_unrestored in the game's saves folder: slot 2."
        );
    }

    #[test]
    fn the_plan_says_why_game_saves_are_not_swapped() {
        let mut p = plan(DeployState::NotDeployed, true, vec![]);
        assert_eq!(kept_plan_text(&p), None);
        p.kept.saves_not_swapped = Some("why".into());
        assert!(
            kept_plan_text(&p)
                .unwrap()
                .starts_with("Game saves aren't kept per profile: why.")
        );
    }

    #[test]
    fn the_plan_says_how_many_files_the_profile_keeps() {
        let mut p = plan(DeployState::NotDeployed, true, vec![]);
        assert_eq!(kept_plan_text(&p), None);
        p.kept.files = 3;
        assert!(
            kept_plan_text(&p)
                .unwrap()
                .starts_with("This profile keeps 3 files")
        );
        p.state = DeployState::UpToDate;
        assert!(
            kept_plan_text(&p)
                .unwrap()
                .starts_with("The 3 files this profile kept")
        );
        p.kept.cannot_place.push(KeptProblem {
            path: "x".into(),
            reason: "the game has a folder there".into(),
        });
        assert!(
            kept_plan_text(&p)
                .unwrap()
                .contains("x (the game has a folder there)")
        );
    }

    #[test]
    fn a_long_list_is_cut_short() {
        let many: Vec<String> = (0..SHOWN_PATHS + 2).map(|i| format!("f{i}")).collect();
        let text = short_list(&many);
        assert!(text.starts_with("f0, f1, "));
        assert!(text.ends_with(&format!("f{} and 2 more", SHOWN_PATHS - 1)));
    }
}
