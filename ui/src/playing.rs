//! Where playing stands, for every screen: whether a game started by Play
//! is starting or running, with which profile, and how the last one ended.
//!
//! The backend watches the game and takes the mods out when it closes, so
//! the window only asks how things stand: every second and a half, and
//! straight after Play or Cancel ([`Playing::refresh`]). A screen that
//! shows what the game folder holds reloads when the phase changes.

use crate::api;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{PlayPhase, PlayStatus};
use std::time::Duration;

/// How often the window asks how playing stands.
const EVERY: Duration = Duration::from_millis(1500);

/// Where playing stands, shared by the main screens.
#[derive(Clone, Copy)]
pub struct Playing(RwSignal<PlayStatus>);

impl Playing {
    /// Makes it available to the main screens, and keeps it up to date
    /// while they are shown.
    pub fn provide() {
        let playing = Playing(RwSignal::new(PlayStatus::default()));
        provide_context(playing);
        playing.refresh();
        if let Ok(handle) = set_interval_with_handle(move || playing.refresh(), EVERY) {
            on_cleanup(move || handle.clear());
        }
    }

    /// The main screens' copy.
    pub fn get() -> Self {
        expect_context()
    }

    /// Where playing stands now.
    pub fn status(&self) -> PlayStatus {
        self.0.get()
    }

    /// What playing is doing now.
    pub fn phase(&self) -> PlayPhase {
        self.0.with(|status| status.phase)
    }

    /// Asks the backend again now. A failed ask leaves things as they were.
    pub fn refresh(self) {
        spawn_local(async move {
            if let Ok(status) = api::play_status().await {
                // Unchanged, it is left alone, so nothing redraws.
                if self.0.try_with_untracked(|old| *old != status) == Some(true) {
                    self.0.try_set(status);
                }
            }
        });
    }
}
