//! The window: setup until SAMML has a config it can use, then the main
//! screens.
//!
//! Screens load their data under `Transition`, not `Suspense`: a `Suspense`
//! swaps its content out while any resource under it reloads, which takes
//! the focus from whatever text box the player is typing in.

use crate::api;
use crate::profiles::Profiles;
use crate::setup::Setup;
use leptos::prelude::*;
use samml_manifest::ConfigStatus;

/// The whole window.
#[component]
pub fn App() -> impl IntoView {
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
                            Ok(ConfigStatus::Ready { .. }) => view! { <Profiles /> }.into_any(),
                            Ok(status) => view! { <Setup status on_saved /> }.into_any(),
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
        </main>
    }
}
