//! A profile's play bar: Play, and what playing is doing.
//!
//! Play puts the profile's mods in the game and starts it through Steam;
//! the backend takes them out once the game closes, keeping what was made
//! while playing ([`Playing`] says how things stand). So the bar is Play
//! while nothing runs, "Starting…" with Cancel until the game is up, and
//! "Playing" until it closes; then it says what was kept. While another
//! profile is being played, this one waits. Repair, when the game folder
//! needs it, and "Take the mods out", when taking them out after a game
//! didn't finish, are the only other actions.
//!
//! It goes around the rest of the profile's page: what needs the player's
//! attention (what stops it being played, conflicts, the files it keeps)
//! above, and the bar held to the bottom of the window below, so Play is
//! always in reach. Everything shown comes from the profile's deploy plan,
//! which the bar loads again after every action and whenever the phase
//! changes, so it always shows the game folder as it is. Play waits while
//! files are still being copied into the library ([`Copies`]), so a mod is
//! never linked half copied.
//!
//! Conflicts (two active mods putting a file in the same place) are
//! warnings: the lower mod wins, and the bar lists them with the winner.

use crate::api;
use crate::icons::{Icon, icon};
use crate::import_form::Copies;
use crate::playing::Playing;
use crate::widgets::{DELETED_MOD, SHOWN_PATHS, problem_sentence, shown};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{
    DeployPlan, DeployState, DeployedInfo, KeptProblem, KeptReport, PlanConflict, PlayEnd,
    PlayFinished, PlayPhase, PlayStatus, RepairReport,
};

/// An action the bar runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Play,
    Cancel,
    TakeOut,
    Repair,
}

/// Where the bar stands with its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Standing {
    /// Nothing runs: Play.
    Ready,
    /// This profile's game is starting: Cancel.
    Starting,
    /// This profile is being played.
    Playing,
    /// Another profile is being played (its name, unless deleted).
    OtherPlaying(Option<String>),
    /// Mods a game left in, because taking them out didn't finish: this
    /// profile's (`None`), or another's (its name, unless deleted).
    LeftIn(Option<Option<String>>),
    /// The game folder needs repair, for this reason.
    NeedsRepair(String),
}

/// The play bar of the profile `slug` called `name`, whose deploy plan is
/// `plan`, around `children` (the rest of the profile's page); the bar
/// reloads the plan after each action.
#[component]
pub fn PlayBar(
    slug: String,
    name: String,
    plan: LocalResource<Result<DeployPlan, String>>,
    children: Children,
) -> impl IntoView {
    let slug = StoredValue::new(slug);
    let name = StoredValue::new(name);
    let playing = Playing::get();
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
    // The game folder changes as a game starts and closes.
    let phase = Memo::new(move |_| playing.phase());
    Effect::new(move |before: Option<PlayPhase>| {
        let now = phase.get();
        if before.is_some_and(|before| before != now) {
            reloading_after_action.set_value(true);
            plan.refetch();
            deployed.refetch();
        }
        now
    });

    let act = move |action: Action| {
        move |_| {
            let slug = slug.get_value();
            busy.set(Some(action));
            outcome.set(None);
            spawn_local(async move {
                let result = match action {
                    Action::Play => api::play(&slug).await.map(|()| None),
                    Action::Cancel => api::cancel_play().await.map(|()| None),
                    Action::TakeOut => api::clean()
                        .await
                        .map(|kept| Some(cleaned_text(kept.as_ref()))),
                    Action::Repair => api::repair().await.map(|report| Some(repair_text(&report))),
                };
                playing.refresh();
                // The player may have left the profile meanwhile.
                if busy.try_set(None).is_some() {
                    return;
                }
                outcome.set(result.transpose());
                reloading_after_action.set_value(true);
                plan.refetch();
                deployed.refetch();
            });
        }
    };
    // The main action is the big one, Play with its star.
    let button = move |action: Action, label: &'static str, main: bool, enabled: Signal<bool>| {
        let star = (action == Action::Play).then(|| icon(Icon::Star, 22));
        view! {
            <button
                class:big-action=main
                disabled=move || busy.get().is_some() || !enabled.get()
                on:click=act(action)
            >
                {star}
                <span>{move || if busy.get() == Some(action) { busy_label(action) } else { label }}</span>
            </button>
        }
    };

    // What needs the player's attention, above the page.
    let notes = move |plan: DeployPlan| {
        view! {
            {matches!(plan.state, DeployState::NeedsRepair { .. })
                .then(|| view! { <p class="help">{REPAIR_HELP}</p> })}
            {kept_plan_text(&plan).map(|text| view! { <p class="help">{text}</p> })}
            {blocked_text(&plan).map(|text| view! { <p class="error">{text}</p> })}
            {conflicts_view(&plan.conflicts)}
        }
    };

    let bar = move |plan: DeployPlan| {
        let status = playing.status();
        let info = deployed.get().and_then(Result::ok).flatten();
        let standing = standing(&status, &slug.get_value(), &plan.state, info.as_ref());
        let text = standing_text(&standing, &name.get_value());
        let can_play = plan.can_deploy;
        let (play, others) = match &standing {
            Standing::Ready | Standing::LeftIn(_) => (
                Some(button(
                    Action::Play,
                    "Play",
                    true,
                    Signal::derive(move || can_play && !copies.running()),
                )),
                matches!(standing, Standing::LeftIn(_)).then(|| {
                    button(
                        Action::TakeOut,
                        "Take the mods out",
                        false,
                        Signal::stored(true),
                    )
                }),
            ),
            Standing::Starting => (
                Some(button(
                    Action::Play,
                    "Starting…",
                    true,
                    Signal::stored(false),
                )),
                Some(button(
                    Action::Cancel,
                    "Cancel",
                    false,
                    Signal::stored(true),
                )),
            ),
            Standing::Playing => (
                Some(button(Action::Play, "Playing", true, Signal::stored(false))),
                None,
            ),
            Standing::OtherPlaying(_) => (
                Some(button(Action::Play, "Play", true, Signal::stored(false))),
                None,
            ),
            Standing::NeedsRepair(_) => (
                None,
                Some(button(
                    Action::Repair,
                    "Repair the game folder",
                    true,
                    Signal::stored(true),
                )),
            ),
        };
        let waiting = standing == Standing::Ready && can_play;
        view! {
            <div class="deploy-standing">
                {text.map(|text| view! { <p class="deploy-state">{text}</p> })}
                {move || {
                    (waiting && copies.running())
                        .then(|| {
                            view! {
                                <p class="help">
                                    "Files are being copied into the library. Play once they are in."
                                </p>
                            }
                        })
                }}
            </div>
            // The plain actions first, so the main one ends up on the right.
            <div class="deploy-actions">{others} {play}</div>
        }
    };

    // How this profile's last game ended, while nothing else is said.
    let finished = move || {
        let status = playing.status();
        let finished = status.finished.filter(|f| f.slug == slug.get_value())?;
        (status.phase == PlayPhase::Idle).then(|| finished_text(&finished))
    };

    view! {
        <div class="deploy-notes">{move || plan.get().and_then(Result::ok).map(notes)}</div>
        {children()}
        <div class="action-bar">
            {move || {
                match outcome.get().or_else(finished) {
                    Some(Ok(text)) => Some(view! { <p class="done">{text}</p> }.into_any()),
                    Some(Err(error)) => Some(view! { <p class="error">{error}</p> }.into_any()),
                    None => None,
                }
            }}
            <div class="action-row">{move || plan.get().and_then(Result::ok).map(bar)}</div>
        </div>
    }
}

/// What the action is doing, on its button.
fn busy_label(action: Action) -> &'static str {
    match action {
        Action::Play => "Starting…",
        Action::Cancel => "Cancelling…",
        Action::TakeOut => "Taking out…",
        Action::Repair => "Repairing…",
    }
}

/// Where the profile `slug` stands: from playing's `status` while a game
/// runs, else from its plan's `state` and the profile `deployed`.
fn standing(
    status: &PlayStatus,
    slug: &str,
    state: &DeployState,
    deployed: Option<&DeployedInfo>,
) -> Standing {
    let played = status.profile.as_ref();
    match status.phase {
        PlayPhase::Starting | PlayPhase::Playing if played.is_some_and(|p| p.slug != slug) => {
            return Standing::OtherPlaying(played.and_then(|p| p.name.clone()));
        }
        PlayPhase::Starting => return Standing::Starting,
        PlayPhase::Playing => return Standing::Playing,
        PlayPhase::Idle => {}
    }
    let left_in = match state {
        DeployState::NeedsRepair { reason } => return Standing::NeedsRepair(reason.clone()),
        DeployState::NotDeployed => return Standing::Ready,
        DeployState::UpToDate | DeployState::OutOfDate(_) => slug.to_string(),
        DeployState::OtherProfile { slug } => match slug {
            Some(slug) => slug.clone(),
            None => return Standing::Ready,
        },
    };
    // Taken out at the end of the last game: the plan isn't loaded again yet.
    if status
        .finished
        .as_ref()
        .is_some_and(|f| f.error.is_none() && f.slug == left_in)
    {
        return Standing::Ready;
    }
    if left_in == slug {
        Standing::LeftIn(None)
    } else {
        Standing::LeftIn(Some(deployed.and_then(|d| d.name.clone())))
    }
}

/// What the bar says about `standing`, for the profile `name`.
fn standing_text(standing: &Standing, name: &str) -> Option<String> {
    let quoted = |name: &str| format!("\u{201c}{name}\u{201d}");
    Some(match standing {
        Standing::Ready => return None,
        Standing::Starting => format!("Starting GTA: San Andreas with {}…", quoted(name)),
        Standing::Playing => format!(
            "Playing with {}. Its mods come out when you close the game.",
            quoted(name)
        ),
        Standing::OtherPlaying(Some(other)) => format!(
            "You are playing with {}. Close the game to play this profile.",
            quoted(other)
        ),
        Standing::OtherPlaying(None) => {
            "You are playing GTA: San Andreas. Close the game to play this profile.".into()
        }
        Standing::LeftIn(whose) => {
            let whose = match whose {
                None => quoted(name),
                Some(Some(other)) => quoted(other),
                Some(None) => "a deleted profile".into(),
            };
            format!(
                "The mods of {whose} are still in the game: taking them out after playing didn't finish."
            )
        }
        Standing::NeedsRepair(reason) => format!(
            "SAMML can't trust its record of what it put in the game folder: {reason}. Repair the game folder before playing."
        ),
    })
}

/// How the last game ended, as `Ok` when the mods came out and `Err` when
/// they couldn't.
fn finished_text(finished: &PlayFinished) -> Result<String, String> {
    if let Some(error) = &finished.error {
        return Err(format!(
            "The game has closed, but its mods couldn't be taken out: {error}"
        ));
    }
    let first = match finished.how {
        PlayEnd::Closed => "The game has closed and its mods are out.",
        PlayEnd::Cancelled => "Cancelled, and the mods are out again.",
        PlayEnd::FoundOnStart => {
            "SAMML was closed while you played. The game has closed, so its mods are out now."
        }
    };
    let mut text = vec![first.to_string()];
    text.extend(
        finished
            .kept
            .as_ref()
            .and_then(|kept| kept_text(kept, true)),
    );
    Ok(text.join(" "))
}

/// What repairing does, said before the player chooses it.
const REPAIR_HELP: &str = "Repair takes SAMML's links out of the game folder and puts back the game files and game saves it moved aside. Any it can't put back, because something else is in their place now, are moved to .samml_unrestored (in the game folder, or the saves folder) for you to check. Nothing else is touched.";

/// The conflicts, folded away under how many there are.
fn conflicts_view(conflicts: &[PlanConflict]) -> Option<impl IntoView + use<>> {
    if conflicts.is_empty() {
        return None;
    }
    let lines: Vec<String> = conflicts.iter().map(conflict_text).collect();
    Some(view! {
        <details class="conflicts">
            <summary>{icon(Icon::Chevron, 16)} {conflicts_summary(conflicts.len())}</summary>
            <p class="help">
                "The mod lower in the list wins. That is often what you want, such as one texture pack over another; move mods up or down to change which one wins."
            </p>
            <ul class="paths">
                {shown(&lines).into_iter().map(|line| view! { <li>{line}</li> }).collect_view()}
            </ul>
        </details>
    })
}

/// Why the profile can't be played, naming the mods to fix, unless the
/// reason is that the game folder needs a repair (said separately).
fn blocked_text(plan: &DeployPlan) -> Option<String> {
    if plan.can_deploy || matches!(plan.state, DeployState::NeedsRepair { .. }) {
        return None;
    }
    let names: Vec<String> = plan
        .mods
        .iter()
        .filter(|m| m.active && m.problem.is_some())
        .map(|m| m.name.clone().unwrap_or_else(|| DELETED_MOD.to_string()))
        .collect();
    Some(match names.as_slice() {
        [] => "This profile can't be played right now.".into(),
        [one] => format!(
            "Fix or turn off \u{201c}{one}\u{201d} before playing: the list below says what is wrong."
        ),
        _ => format!(
            "Fix or turn off these mods before playing: {}. The list below says what is wrong.",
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
            "This profile keeps 1 file from playing, which goes back in when you play it."
                .to_string(),
        ),
        (n, false) => text.push(format!(
            "This profile keeps {n} files from playing, which go back in when you play it."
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

/// What taking out the mods a game left in did, and what was kept from
/// playing.
fn cleaned_text(kept: Option<&KeptReport>) -> String {
    let mut text = vec![CLEANED.to_string()];
    text.extend(kept.and_then(|kept| kept_text(kept, true)));
    text.join(" ")
}

/// What taking out the mods a game left in did.
const CLEANED: &str = "Took the mods out of the game and put back the game files they replaced.";

/// What was kept for a profile as it left the game, if anything was, and
/// whether the saves from before it went in are back (`restored`).
fn kept_text(report: &KeptReport, restored: bool) -> Option<String> {
    let whose = match &report.name {
        Some(name) => format!("\u{201c}{name}\u{201d}"),
        None => "the deleted profile".into(),
    };
    let subject = problem_sentence(&whose);
    let mut text = Vec::new();
    if !report.kept.is_empty() {
        let back = if report.kept.len() == 1 {
            "It goes"
        } else {
            "They go"
        };
        text.push(format!(
            "{subject} kept what was made while playing: {}. {back} back in when you play it again.",
            short_list(&report.kept)
        ));
    }
    if !report.changed_in_library.is_empty() {
        text.push(format!(
            "The game changed {} in the mod library, so {whose} keeps its own copy from now on.",
            short_list(&report.changed_in_library)
        ));
    }
    match report.saves.len() {
        0 => {}
        1 => text.push(format!(
            "{subject} kept its save in {}.",
            slots_text(&report.saves)
        )),
        _ => text.push(format!(
            "{subject} kept its saves in {}.",
            slots_text(&report.saves)
        )),
    }
    match report.saves_restored {
        _ if !restored => {}
        0 => {}
        1 => text.push("Your save from playing without mods is back.".into()),
        n => text.push(format!(
            "Your {n} saves from playing without mods are back."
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

    fn status(phase: PlayPhase, slug: &str, name: Option<&str>) -> PlayStatus {
        PlayStatus {
            phase,
            profile: (phase != PlayPhase::Idle).then(|| DeployedInfo {
                slug: slug.into(),
                name: name.map(Into::into),
            }),
            finished: None,
        }
    }

    fn finished(how: PlayEnd, error: Option<&str>) -> PlayFinished {
        PlayFinished {
            slug: "this".into(),
            name: Some("This".into()),
            how,
            kept: None,
            error: error.map(Into::into),
        }
    }

    #[test]
    fn a_game_running_decides_before_the_game_folder() {
        let not = DeployState::NotDeployed;
        let idle = PlayStatus::default();
        assert_eq!(standing(&idle, "this", &not, None), Standing::Ready);
        let starting = status(PlayPhase::Starting, "this", Some("This"));
        assert_eq!(
            standing(&starting, "this", &DeployState::UpToDate, None),
            Standing::Starting
        );
        let playing = status(PlayPhase::Playing, "this", Some("This"));
        assert_eq!(
            standing(&playing, "this", &DeployState::UpToDate, None),
            Standing::Playing
        );
        let other = status(PlayPhase::Playing, "other", Some("Graphics"));
        assert_eq!(
            standing(&other, "this", &not, None),
            Standing::OtherPlaying(Some("Graphics".into()))
        );
        let broken = DeployState::NeedsRepair { reason: "x".into() };
        assert_eq!(
            standing(&idle, "this", &broken, None),
            Standing::NeedsRepair("x".into())
        );
    }

    #[test]
    fn mods_left_in_are_said_unless_the_last_game_took_them_out() {
        let idle = PlayStatus::default();
        assert_eq!(
            standing(&idle, "this", &DeployState::UpToDate, None),
            Standing::LeftIn(None)
        );
        let other = DeployState::OtherProfile {
            slug: Some("other".into()),
        };
        let graphics = info(Some("Graphics"));
        assert_eq!(
            standing(&idle, "this", &other, Some(&graphics)),
            Standing::LeftIn(Some(Some("Graphics".into())))
        );

        // The plan from before the game closed, not loaded again yet.
        let done = PlayStatus {
            finished: Some(finished(PlayEnd::Closed, None)),
            ..PlayStatus::default()
        };
        assert_eq!(
            standing(&done, "this", &DeployState::UpToDate, None),
            Standing::Ready
        );
        let failed = PlayStatus {
            finished: Some(finished(PlayEnd::Closed, Some("busy"))),
            ..PlayStatus::default()
        };
        assert_eq!(
            standing(&failed, "this", &DeployState::UpToDate, None),
            Standing::LeftIn(None)
        );
    }

    #[test]
    fn the_bar_says_what_playing_is_doing() {
        assert_eq!(standing_text(&Standing::Ready, "This"), None);
        assert_eq!(
            standing_text(&Standing::Starting, "This").unwrap(),
            "Starting GTA: San Andreas with \u{201c}This\u{201d}…"
        );
        assert!(
            standing_text(&Standing::Playing, "This")
                .unwrap()
                .ends_with("Its mods come out when you close the game.")
        );
        assert_eq!(
            standing_text(&Standing::OtherPlaying(Some("Graphics".into())), "This").unwrap(),
            "You are playing with \u{201c}Graphics\u{201d}. Close the game to play this profile."
        );
        assert!(
            standing_text(&Standing::LeftIn(None), "This")
                .unwrap()
                .starts_with("The mods of \u{201c}This\u{201d} are still in the game")
        );
        assert!(
            standing_text(&Standing::LeftIn(Some(None)), "This")
                .unwrap()
                .starts_with("The mods of a deleted profile")
        );
        assert!(
            standing_text(&Standing::NeedsRepair("x".into()), "This")
                .unwrap()
                .contains(": x. Repair the game folder before playing.")
        );
    }

    #[test]
    fn the_end_of_a_game_says_what_was_kept_and_put_back() {
        assert_eq!(
            finished_text(&finished(PlayEnd::Closed, None)).unwrap(),
            "The game has closed and its mods are out."
        );
        assert!(
            finished_text(&finished(PlayEnd::Cancelled, None))
                .unwrap()
                .starts_with("Cancelled")
        );
        assert!(
            finished_text(&finished(PlayEnd::FoundOnStart, None))
                .unwrap()
                .starts_with("SAMML was closed while you played")
        );
        let error = finished_text(&finished(PlayEnd::Closed, Some("disk full"))).unwrap_err();
        assert!(
            error.ends_with("couldn't be taken out: disk full"),
            "{error}"
        );

        let kept = KeptReport {
            slug: "this".into(),
            name: Some("This".into()),
            kept: vec!["cleo.log".into(), "cleo/cleo_saves".into()],
            changed_in_library: vec!["modloader/modloader.log".into()],
            saves: vec!["GTASAsf1.b".into(), "GTASAsf3.b".into()],
            saves_restored: 1,
        };
        let text = finished_text(&PlayFinished {
            kept: Some(kept.clone()),
            ..finished(PlayEnd::Closed, None)
        })
        .unwrap();
        assert!(text.contains(
            "\u{201c}This\u{201d} kept what was made while playing: cleo.log and cleo/cleo_saves. They go back in when you play it again."
        ));
        assert!(text.contains("\u{201c}This\u{201d} keeps its own copy from now on"));
        assert!(text.contains("\u{201c}This\u{201d} kept its saves in slots 1 and 3."));
        assert!(text.ends_with("Your save from playing without mods is back."));

        assert_eq!(cleaned_text(None), CLEANED);
        let deleted = KeptReport { name: None, ..kept };
        assert!(cleaned_text(Some(&deleted)).contains("The deleted profile kept"));
    }

    #[test]
    fn the_saves_of_a_repair_are_said_by_slot() {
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
    fn a_blocked_profile_names_the_active_mods_to_fix() {
        let mods = vec![
            planned(Some("Ragdoll"), true, Some("its folder is missing")),
            planned(None, true, Some("it's no longer in the library")),
            planned(Some("Off"), false, Some("its folder is missing")),
            planned(Some("Fine"), true, None),
        ];
        let blocked = blocked_text(&plan(DeployState::NotDeployed, false, mods)).unwrap();
        assert_eq!(
            blocked,
            "Fix or turn off these mods before playing: \u{201c}Ragdoll\u{201d} and \u{201c}Deleted mod\u{201d}. The list below says what is wrong."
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
