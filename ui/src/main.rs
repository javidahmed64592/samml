//! SAMML's frontend: Leptos, compiled to WASM by Trunk and shown in the
//! Tauri window.
//!
//! It holds no logic of its own. `api` calls the backend's commands, which
//! call `Manager`, and `app` shows what they return.

mod api;
mod app;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
