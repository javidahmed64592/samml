//! The settings screen: changing the game folder and the SAMML folder once
//! SAMML is set up, with setup's form and checks, backing up, and About,
//! each in a card of its own.
//!
//! Saving switches the app to the new folders straight away; the other
//! screens load from them the next time they are shown. The backend
//! refuses while switching would leave something behind (a profile in the
//! game, a game folder that needs repair, a copy into the library), and the
//! screen says so before the player starts. Switching moves nothing: the
//! old SAMML folder keeps its mods and profiles, to switch back to.
//!
//! Below the form, `setup_zip` exports the setup to a zip and imports one,
//! which switches folders the same way.

use crate::about::About;
use crate::api;
use crate::import_form::Copies;
use crate::setup::{FolderForm, initial_form};
use crate::setup_zip::SetupZip;
use crate::widgets::{Hint, PageHeader};
use leptos::prelude::*;
use samml_manifest::{ConfigStatus, ConfigSuggestion};

/// What changing a folder does, by the heading.
const FOLDERS_HELP: &str = "Changing a folder moves nothing: your mods and profiles stay in the SAMML folder they are in, and you can switch back to it.";

/// Shown once the new folders are saved.
const SAVED: &str = "Saved. SAMML uses these folders now.";

/// What the screen starts from.
#[derive(Clone)]
struct Loaded {
    status: ConfigStatus,
    suggestion: ConfigSuggestion,
}

async fn load() -> Result<Loaded, String> {
    Ok(Loaded {
        status: api::config_status().await?,
        suggestion: api::suggest_config().await?,
    })
}

/// The settings screen.
#[component]
pub fn Settings() -> impl IntoView {
    let loaded = LocalResource::new(load);
    let copies = Copies::get();
    // Its own resource, so that checking again never rebuilds the form.
    let check = LocalResource::new(move || {
        // Checked again when a copy starts or finishes.
        copies.running();
        api::why_folders_cant_change()
    });
    let blocked = Signal::derive(move || match check.get() {
        Some(Ok(reason)) => reason,
        Some(Err(error)) => Some(error),
        None => None,
    });
    let saved = RwSignal::new(false);
    let on_saved = Callback::new(move |()| {
        saved.set(true);
        loaded.refetch();
        // The new game folder may hold a profile already.
        check.refetch();
    });
    let on_imported = Callback::new(move |()| {
        saved.set(false);
        loaded.refetch();
        check.refetch();
    });
    let samml_dir = Signal::derive(move || match loaded.get() {
        Some(Ok(Loaded {
            status: ConfigStatus::Ready { config },
            ..
        })) => Some(config.samml_dir),
        _ => None,
    });
    view! {
        <PageHeader title="Settings" />
        <div class="settings">
            <section class="settings-card">
                <h3>"Folders" <Hint text=FOLDERS_HELP /></h3>
                {move || saved.get().then(|| view! { <p class="done saved">{SAVED}</p> })}
                <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                    {move || {
                        loaded
                            .get()
                            .map(|result| match result {
                                Ok(Loaded { status, suggestion }) => {
                                    let current = match &status {
                                        ConfigStatus::Ready { config } => Some(config.clone()),
                                        _ => None,
                                    };
                                    let form = initial_form(&status, &suggestion);
                                    let found = suggestion.found_game_dirs;
                                    view! {
                                        <FolderForm
                                            form
                                            found
                                            submit_label="Save"
                                            current
                                            blocked
                                            on_saved
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                            })
                    }}
                </Transition>
            </section>
            <SetupZip samml_dir blocked on_imported />
            <About />
        </div>
    }
}
