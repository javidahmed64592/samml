//! Files and folders dragged onto the window from the file manager.
//!
//! Tauri catches a drop before the page sees it and sends the native paths
//! as events (`tauri://drag-enter`, `tauri://drag-drop`,
//! `tauri://drag-leave`), so file contents never pass through the webview.
//! `FileDrop::listen` starts listening once, when the window opens; the
//! open import form takes the dropped paths, and the library opens one when
//! none is.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::path::PathBuf;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// Tauri's `listen` for events from the backend (`withGlobalTauri`).
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen, catch)]
    async fn tauri_listen(
        event: &str,
        handler: &Closure<dyn FnMut(JsValue)>,
    ) -> Result<JsValue, JsValue>;
}

/// A drag event as Tauri sends it. Leaving has no payload.
#[derive(Deserialize)]
struct DragEvent {
    payload: Option<DragPayload>,
}

#[derive(Deserialize)]
struct DragPayload {
    #[serde(default)]
    paths: Vec<PathBuf>,
}

/// What is being dragged onto the window, shared through the context.
#[derive(Debug, Clone, Copy)]
pub struct FileDrop {
    /// True while files are dragged over the window.
    pub hovering: RwSignal<bool>,
    /// Paths dropped that no import form has taken yet.
    pub dropped: RwSignal<Option<Vec<PathBuf>>>,
}

impl FileDrop {
    /// Starts listening for drops and puts the `FileDrop` in the context.
    /// Call once, from the top of the window.
    pub fn listen() {
        let drop = FileDrop {
            hovering: RwSignal::new(false),
            dropped: RwSignal::new(None),
        };
        provide_context(drop);
        spawn_local(async move {
            on("tauri://drag-enter", move |_| drop.hovering.set(true)).await;
            on("tauri://drag-leave", move |_| drop.hovering.set(false)).await;
            on("tauri://drag-drop", move |paths| {
                drop.hovering.set(false);
                if !paths.is_empty() {
                    drop.dropped.set(Some(paths));
                }
            })
            .await;
        });
    }

    /// The `FileDrop` from the context.
    pub fn get() -> Self {
        expect_context()
    }

    /// Takes the dropped paths, if any, so no other form takes them too.
    /// In an effect, this re-runs it on the next drop. It writes only when
    /// there is something to take: every write re-runs the effect.
    pub fn take(&self) -> Option<Vec<PathBuf>> {
        if self.dropped.with(Option::is_none) {
            return None;
        }
        self.dropped.try_update(Option::take).flatten()
    }
}

/// Calls `handler` with the paths of every `event`. The handler lives as
/// long as the window. Outside the app (e.g. in a browser) nothing happens.
async fn on(event: &str, mut handler: impl FnMut(Vec<PathBuf>) + 'static) {
    let closure = Closure::<dyn FnMut(JsValue)>::new(move |value: JsValue| {
        let paths = serde_wasm_bindgen::from_value::<DragEvent>(value)
            .ok()
            .and_then(|event| event.payload)
            .map(|payload| payload.paths)
            .unwrap_or_default();
        handler(paths);
    });
    if tauri_listen(event, &closure).await.is_ok() {
        closure.forget();
    }
}
