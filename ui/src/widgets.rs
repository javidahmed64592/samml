//! Small pieces shared by the screens.

use leptos::prelude::*;
use samml_manifest::{DeployState, LeftOutItem};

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
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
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
                placeholder=placeholder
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

/// A mod's problem, as the core words it to follow the mod's name ("it is
/// not in the library"), made to stand on its own under the name.
pub fn problem_sentence(problem: &str) -> String {
    let mut chars = problem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What to say about the deployed profile `name` in `state`.
pub fn redeploy_message(name: &str, state: &DeployState) -> Option<String> {
    matches!(state, DeployState::OutOfDate(_)).then(|| {
        format!(
            "The game no longer matches the deployed profile \u{201c}{name}\u{201d}. Deploy it again to bring the changes into the game."
        )
    })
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
            <summary>{move || items.with(|items| left_out_summary(items))}</summary>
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

/// "3 files aren't deployed".
pub fn left_out_summary(items: &[LeftOutItem]) -> String {
    match items.iter().map(|item| item.files).sum::<usize>() {
        1 => "1 file isn't deployed".into(),
        n => format!("{n} files aren't deployed"),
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
    use samml_manifest::DeployDrift;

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
        assert_eq!(left_out_summary(&items), "3 files aren't deployed");
        assert_eq!(left_out_summary(&items[1..]), "1 file isn't deployed");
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
            problem_sentence("it is not in the library"),
            "It is not in the library"
        );
        assert_eq!(problem_sentence(""), "");
    }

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
}
