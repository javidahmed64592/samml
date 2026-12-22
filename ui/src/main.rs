//! SAMML's frontend: Leptos, compiled to WASM by Trunk and shown in the
//! Tauri window.
//!
//! It holds no logic of its own. `api` calls the backend's commands, which
//! call `Manager`, and the screens show what they return:
//! - `app`: the window, choosing between setup and the main screens
//! - `setup`: choosing the game folder and the SAMML folder
//! - `settings`: changing them later
//! - `setup_zip`: exporting the whole setup to a zip, and importing one
//! - `about`: the version, SAMML's pages on the web, and who made it
//! - `profiles`: the profile list (create, rename, duplicate, delete)
//! - `profile_detail`: one profile's mods (add, remove, on/off, order)
//! - `play_bar`: Play, what playing is doing, and repair
//! - `playing`: whether a game started by Play runs, for every screen
//! - `save_slots`: a profile's game saves, by slot
//! - `library`: every mod (add, add files, rename, where its files go,
//!   delete)
//! - `import_form` and `file_drop`: choosing or dropping files to add, and
//!   what adding them would do
//! - `rule_editor` and `rules`: where a mod's files go, in plain choices
//! - `widgets` and `icons`: small pieces the screens share

mod about;
mod api;
mod app;
mod file_drop;
mod icons;
mod import_form;
mod library;
mod play_bar;
mod playing;
mod profile_detail;
mod profiles;
mod rule_editor;
mod rules;
mod save_slots;
mod settings;
mod setup;
mod setup_zip;
mod widgets;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
