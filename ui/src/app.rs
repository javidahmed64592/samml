//! The window: setup until SAMML has a config it can use, then the main
//! screens (profiles, library, and settings to change the folders).
//!
//! Setup stands on its own, as the first thing a new player sees. Every
//! other state of the window is drawn in the same shell: a side menu with
//! the SAMML mark (a bar across the top when the window is narrow), and the
//! screen beside it. Each screen starts with its own header bar
//! (`widgets::PageHeader`), with the sunset scenery on its right. The menu
//! lists the screens only once SAMML is set up.
//!
//! Screens load their data under `Transition`, not `Suspense`: a `Suspense`
//! swaps its content out while any resource under it reloads, which takes
//! the focus from whatever text box the player is typing in.

use crate::api;
use crate::file_drop::FileDrop;
use crate::import_form::Copies;
use crate::library::Library;
use crate::playing::Playing;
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
        <Transition fallback=|| {
            view! {
                <Shell>
                    <p class="muted">"Loading…"</p>
                </Shell>
            }
        }>
            {move || {
                status
                    .get()
                    .map(|result| match result {
                        Ok(ConfigStatus::Ready { .. }) => view! { <Screens /> }.into_any(),
                        Ok(status) => view! { <Setup status on_saved /> }.into_any(),
                        Err(error) => {
                            view! {
                                <Shell>
                                    <p class="error">{error}</p>
                                </Shell>
                            }
                                .into_any()
                        }
                    })
            }}
        </Transition>
    }
}

/// The frame around every screen: the side menu, with the SAMML mark above
/// `nav` (the links to the screens, if any), and the screen itself.
#[component]
fn Shell(
    /// The links to the screens, under the SAMML mark.
    #[prop(optional, into)]
    nav: ViewFn,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="app">
            <aside class="sidebar">
                <h1 class="brand">
                    <span class="brand-mark" aria-hidden="true">
                        "SA"
                    </span>
                    "SAMML"
                </h1>
                {nav.run()}
            </aside>
            <main class="content">{children()}</main>
        </div>
    }
}

/// The main screens, once SAMML is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// The profile list, and one profile opened from it.
    Profiles,
    /// Every mod.
    Library,
    /// The folders, backup and About.
    Settings,
}

/// Switches between the main screens, for a screen that sends the player
/// to another, such as an empty profile to the library.
#[derive(Debug, Clone, Copy)]
pub struct Navigate(RwSignal<Screen>);

impl Navigate {
    /// The main screens' switch, if they are shown.
    pub fn get() -> Option<Self> {
        use_context()
    }

    /// Shows `screen`.
    pub fn show(self, screen: Screen) {
        self.0.set(screen);
    }
}

/// The main screens, with tabs to switch between them.
#[component]
fn Screens() -> impl IntoView {
    let screen = RwSignal::new(Screen::Profiles);
    provide_context(Navigate(screen));
    Playing::provide();
    // Files are dropped to add them to the library, whichever screen is shown.
    let drop = FileDrop::get();
    Effect::new(move |_| {
        // Setting the screen it is already on would rebuild it, closing the
        // form that should take the drop.
        if drop.dropped.with(Option::is_some) && screen.get_untracked() != Screen::Library {
            screen.set(Screen::Library);
        }
    });
    let item = move |value: Screen, label: &'static str| {
        view! {
            <button
                class="nav-item"
                aria-current=move || (screen.get() == value).then_some("page")
                on:click=move |_| screen.set(value)
            >
                {label}
            </button>
        }
    };
    let nav = move || {
        view! {
            <nav class="nav" aria-label="Screens">
                {item(Screen::Profiles, "Profiles")} {item(Screen::Library, "Library")}
                {item(Screen::Settings, "Settings")}
            </nav>
        }
    };
    view! {
        <Shell nav>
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
        </Shell>
    }
}
