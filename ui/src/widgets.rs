//! Small pieces shared by the screens.

use crate::icons::{Icon, icon};
use leptos::prelude::*;
use samml_manifest::LeftOutItem;

/// A screen's header bar: its title on the left, under `children` if given
/// (such as a link back to the screen it came from), and the sunset scenery
/// on the right. The rest of the screen goes below it, so nothing covers the
/// scenery.
#[component]
pub fn PageHeader(
    /// The screen's title.
    #[prop(into)]
    title: String,
    /// A line under the title, such as where a profile stands. It follows
    /// the signals it reads.
    #[prop(optional, into)]
    below: ViewFn,
    /// What goes above the title.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="page-header">
            <div class="page-title">
                {children.map(|children| children())} <h2>{title}</h2> {move || below.run()}
            </div>
            <div class="page-art" aria-hidden="true"></div>
        </header>
    }
}

/// SAMML's mark: the app icon (`src-tauri/icons/icon.svg`, which Trunk
/// copies), beside the name in the menu, on the welcome screen and in About.
#[component]
pub fn BrandMark() -> impl IntoView {
    view! { <img class="brand-mark" src="icon.svg" alt="" /> }
}

/// What a profile calls an entry whose mod was deleted from the library.
pub const DELETED_MOD: &str = "Deleted mod";

/// A "?" that shows `text` while it is pointed at or has the focus: help
/// that would otherwise be a paragraph on the screen.
#[component]
pub fn Hint(#[prop(into)] text: String) -> impl IntoView {
    view! {
        <button type="button" class="hint" aria-label=text.clone() data-tip=text>
            "?"
        </button>
    }
}

/// How many mods a profile has, and how many are on: "No mods", "1 mod",
/// "4 mods" or "4 mods, 3 on".
pub fn mods_count(mods: usize, on: usize) -> String {
    match mods {
        0 => "No mods".into(),
        1 if on == 1 => "1 mod".into(),
        1 => "1 mod, off".into(),
        n if on == n => format!("{n} mods"),
        n => format!("{n} mods, {on} on"),
    }
}

/// How many paths a list shows before saying how many more.
pub const SHOWN_PATHS: usize = 20;

/// A one-line form for a name. With `on_cancel` it edits a row:
/// it takes the focus with its name selected, and Escape cancels.
#[component]
pub fn NameForm(
    name: RwSignal<String>,
    placeholder: &'static str,
    submit: &'static str,
    on_submit: Callback<String>,
    #[prop(optional)] on_cancel: Option<Callback<()>>,
    /// What is wrong with a name, checked as it is typed (such as one that
    /// is taken): shown under the box, and the form can't be sent.
    #[prop(optional)]
    check: Option<Callback<String, Option<String>>>,
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    let problem = Memo::new(move |_| check.and_then(|check| check.run(name.get())));
    if on_cancel.is_some() {
        // In the next frame, once the box is on screen with its value:
        // selecting any earlier doesn't stick.
        Effect::new(move |_| {
            if let Some(input) = input.get() {
                request_animation_frame(move || {
                    let _ = input.focus();
                    input.select();
                });
            }
        });
    }
    let send = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if problem.get_untracked().is_none() {
            on_submit.run(name.get_untracked());
        }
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
                placeholder=placeholder
                node_ref=input
                prop:value=move || name.get()
                on:input=move |event| name.set(event_target_value(&event))
                on:keydown=keydown
            />
            <button
                type="submit"
                disabled=move || name.get().trim().is_empty() || problem.with(Option::is_some)
            >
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
            {move || problem.get().map(|problem| view! { <p class="error">{problem}</p> })}
        </form>
    }
}

/// Why `name` can't be used when `others` already holds it (names are
/// unique ignoring case): the core's words for it, as a sentence. `kind` is
/// "mod" or "profile".
pub fn name_taken(kind: &str, name: &str, others: &[String]) -> Option<String> {
    let name = name.trim();
    let lower = name.to_lowercase();
    others
        .iter()
        .any(|other| other.to_lowercase() == lower)
        .then(|| {
            format!("There's already a {kind} called \u{201c}{name}\u{201d}: choose another name")
        })
}

/// A mod's problem, as the core words it to follow the mod's name ("it is
/// not in the library"), made to stand on its own under the name.
pub fn problem_sentence(problem: &str) -> String {
    let mut chars = problem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The first few items, then how many more.
pub fn shown(items: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = items.iter().take(SHOWN_PATHS).cloned().collect();
    if items.len() > SHOWN_PATHS {
        lines.push(format!("and {} more", items.len() - SHOWN_PATHS));
    }
    lines
}

/// What a mod's rules leave out of the game, as a line that unfolds into
/// the list. It stays open or closed as `items` change.
#[component]
pub fn LeftOutList(#[prop(into)] items: Signal<Vec<LeftOutItem>>) -> impl IntoView {
    view! {
        <details class="left-out">
            <summary>
                {icon(Icon::Chevron, 14)} {move || items.with(|items| left_out_summary(items))}
            </summary>
            <LeftOutPaths items />
        </details>
    }
}

/// The items a mod's rules leave out, one per line.
#[component]
pub fn LeftOutPaths(#[prop(into)] items: Signal<Vec<LeftOutItem>>) -> impl IntoView {
    view! {
        <ul class="paths">
            {move || {
                items
                    .with(|items| left_out_lines(items))
                    .into_iter()
                    .map(|line| view! { <li>{line}</li> })
                    .collect_view()
            }}
        </ul>
    }
}

/// The items a mod's rules leave out, one line each: the first few, then
/// how many more.
pub fn left_out_lines(items: &[LeftOutItem]) -> Vec<String> {
    shown(&items.iter().map(left_out_text).collect::<Vec<_>>())
}

/// "3 files left out".
pub fn left_out_summary(items: &[LeftOutItem]) -> String {
    match items.iter().map(|item| item.files).sum::<usize>() {
        1 => "1 file left out".into(),
        n => format!("{n} files left out"),
    }
}

/// "readme.txt", or "docs (folder, 2 files)".
fn left_out_text(item: &LeftOutItem) -> String {
    match (item.is_dir, item.files) {
        (false, _) => item.path.clone(),
        (true, 1) => format!("{} (folder, 1 file)", item.path),
        (true, n) => format!("{} (folder, {n} files)", item.path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_taken_whatever_its_case() {
        let others = ["Ragdoll".to_string(), "SkyGfx".to_string()];
        assert_eq!(
            name_taken("mod", " ragdoll ", &others).as_deref(),
            Some("There's already a mod called \u{201c}ragdoll\u{201d}: choose another name")
        );
        assert_eq!(name_taken("profile", "Ragdoll 2", &others), None);
        assert_eq!(name_taken("mod", "anything", &[]), None);
    }

    #[test]
    fn a_mod_count_says_how_many_are_on_only_when_some_are_off() {
        assert_eq!(mods_count(0, 0), "No mods");
        assert_eq!(mods_count(1, 1), "1 mod");
        assert_eq!(mods_count(1, 0), "1 mod, off");
        assert_eq!(mods_count(4, 4), "4 mods");
        assert_eq!(mods_count(4, 3), "4 mods, 3 on");
    }

    #[test]
    fn a_long_list_shows_the_first_few_then_how_many_more() {
        let many: Vec<String> = (0..25).map(|n| n.to_string()).collect();
        let lines = shown(&many);
        assert_eq!(lines.len(), SHOWN_PATHS + 1);
        assert_eq!(lines.last().unwrap(), "and 5 more");
    }

    #[test]
    fn left_out_items_count_files_and_name_folders() {
        let item = |path: &str, is_dir, files| LeftOutItem {
            path: path.into(),
            is_dir,
            files,
        };
        let items = [item("docs", true, 2), item("readme.txt", false, 1)];
        assert_eq!(left_out_summary(&items), "3 files left out");
        assert_eq!(left_out_summary(&items[1..]), "1 file left out");
        assert_eq!(left_out_text(&items[0]), "docs (folder, 2 files)");
        assert_eq!(
            left_out_text(&item("cleo", true, 1)),
            "cleo (folder, 1 file)"
        );
        assert_eq!(left_out_text(&items[1]), "readme.txt");
    }

    #[test]
    fn a_problem_starts_with_a_capital() {
        assert_eq!(
            problem_sentence("it isn't in the library"),
            "It isn't in the library"
        );
        assert_eq!(problem_sentence(""), "");
    }
}
