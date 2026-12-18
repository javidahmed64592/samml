//! SAMML's frontend: Leptos, compiled to WASM by Trunk and shown in the
//! Tauri window.
//!
//! It holds no logic of its own. `api` calls the backend's commands, which
//! call `Manager`, and the screens show what they return:
//! - `app`: the window, choosing between setup and the main screens
//! - `setup`: choosing the game folder and the SAMML folder
//! - `profiles`: the profile list (create, rename, duplicate, delete)

mod api;
mod app;
mod profiles;
mod setup;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
