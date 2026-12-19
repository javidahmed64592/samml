//! Small pieces shared by the screens.

use leptos::prelude::*;
use samml_manifest::DeployState;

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

#[cfg(test)]
mod tests {
    use super::*;
    use samml_manifest::DeployDrift;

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
