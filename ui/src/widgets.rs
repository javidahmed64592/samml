//! Small pieces shared by the screens.

use leptos::prelude::*;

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
