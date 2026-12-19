//! SAMML's frontend: Leptos, compiled to WASM by Trunk and shown in the
//! Tauri window.
//!
//! It holds no logic of its own. `api` calls the backend's commands, which
//! call `Manager`, and the screens show what they return:
//! - `app`: the window, choosing between setup and the main screens
//! - `setup`: choosing the game folder and the SAMML folder
//! - `profiles`: the profile list (create, rename, duplicate, delete)
//! - `profile_detail`: one profile's mods (add, remove, on/off, order)
//! - `library`: every mod (rename, where its files go, delete)
//! - `rule_editor` and `rules`: where a mod's files go, in plain choices
//! - `widgets`: small pieces the screens share

mod api;
mod app;
mod library;
mod profile_detail;
mod profiles;
mod rule_editor;
mod rules;
mod setup;
mod widgets;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
