//! The window: setup until SAMML has a config it can use, then the main
//! screens (profiles, library, and settings to change the folders).
//!
//! Screens load their data under `Transition`, not `Suspense`: a `Suspense`
//! swaps its content out while any resource under it reloads, which takes
//! the focus from whatever text box the player is typing in.

use crate::api;
use crate::file_drop::FileDrop;
use crate::import_form::Copies;
use crate::library::Library;
use crate::profiles::Profiles;
use crate::settings::Settings;
use crate::setup::Setup;
use leptos::prelude::*;
use samml_manifest::ConfigStatus;

/// The whole window.
#[component]
pub fn App() -> impl IntoView {
    FileDrop::listen();
    Copies::provide();
    let status = LocalResource::new(api::config_status);
    let on_saved = Callback::new(move |()| status.refetch());
    view! {
        <main>
            <h1>"SAMML"</h1>
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    status
                        .get()
                        .map(|result| match result {
                            Ok(ConfigStatus::Ready { .. }) => view! { <Screens /> }.into_any(),
                            Ok(status) => view! { <Setup status on_saved /> }.into_any(),
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
        </main>
    }
}

/// The main screens, once SAMML is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Profiles,
    Library,
    Settings,
}

/// The main screens, with tabs to switch between them.
#[component]
fn Screens() -> impl IntoView {
    let screen = RwSignal::new(Screen::Profiles);
    // Files are dropped to add them to the library, whichever screen is shown.
    let drop = FileDrop::get();
    Effect::new(move |_| {
        // Setting the screen it is already on would rebuild it, closing the
        // form that should take the drop.
        if drop.dropped.with(Option::is_some) && screen.get_untracked() != Screen::Library {
            screen.set(Screen::Library);
        }
    });
    let tab = move |value: Screen, label: &'static str| {
        view! {
            <button
                class="tab"
                class:selected=move || screen.get() == value
                on:click=move |_| screen.set(value)
            >
                {label}
            </button>
        }
    };
    view! {
        <nav class="tabs">{tab(Screen::Profiles, "Profiles")} {tab(Screen::Library, "Library")}
            {tab(Screen::Settings, "Settings")}
        </nav>
        <Show when=move || drop.hovering.get()>
            <div class="drop-overlay">
                <p>"Drop files and folders to add them to the library"</p>
            </div>
        </Show>
        {move || match screen.get() {
            Screen::Profiles => view! { <Profiles /> }.into_any(),
            Screen::Library => view! { <Library /> }.into_any(),
            Screen::Settings => view! { <Settings /> }.into_any(),
        }}
    }
}
