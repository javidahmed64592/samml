//! SAMML's desktop app: a Tauri window around the Leptos frontend in `ui/`.
//!
//! The backend adds no logic of its own. `state` holds the `Manager`, and
//! each command in `commands` is a one-line call into it. `progress` thins
//! out a copy's progress reports to what the window can show. `rendering`
//! keeps the window from staying blank with NVIDIA graphics on X11.
//!
//! The window opens at the size and place it was closed at, maximised if it
//! was, which `tauri-plugin-window-state` keeps in
//! `~/.config/io.github.javidahmed64592.samml/.window-state.json`.

mod commands;
mod progress;
mod rendering;
mod state;

use anyhow::Context;
use samml_core::platform::PlatformDirs;
use state::AppState;
use tauri_plugin_window_state::StateFlags;

/// What the window remembers between runs.
const REMEMBERED: StateFlags = StateFlags::SIZE
    .union(StateFlags::POSITION)
    .union(StateFlags::MAXIMIZED);

fn main() -> anyhow::Result<()> {
    // SAFETY: nothing else has run yet, so no other thread exists.
    unsafe { rendering::apply_workaround() };
    let dirs = PlatformDirs::from_env()?;
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(REMEMBERED)
                .build(),
        )
        .manage(AppState::new(dirs))
        .invoke_handler(tauri::generate_handler![
            commands::config_status,
            commands::suggest_config,
            commands::check_config,
            commands::save_config,
            commands::why_folders_cant_change,
            commands::pick_folder,
            commands::pick_export_file,
            commands::pick_setup_zip,
            commands::export_setup,
            commands::import_setup,
            commands::import_first_setup,
            commands::list_profiles,
            commands::create_profile,
            commands::rename_profile,
            commands::duplicate_profile,
            commands::delete_profile,
            commands::deployed,
            commands::add_mod_to_profile,
            commands::remove_mod_from_profile,
            commands::set_profile_mod_active,
            commands::move_profile_mod,
            commands::plan,
            commands::profile_saves,
            commands::clean,
            commands::repair,
            commands::play,
            commands::cancel_play,
            commands::play_status,
            commands::list_mods,
            commands::profiles_using_mod,
            commands::rename_mod,
            commands::set_mod_files,
            commands::dismiss_mod_warning,
            commands::relink_choices,
            commands::relink_mod,
            commands::delete_mod,
            commands::list_mod_files,
            commands::pick_sources,
            commands::describe_sources,
            commands::unpack_archive,
            commands::discard_unpacked,
            commands::list_source_files,
            commands::missing_from_sources,
            commands::left_out_of_mod,
            commands::left_out_of_sources,
            commands::check_new_mod_names,
            commands::create_mod,
            commands::preview_import,
            commands::import_into_mod,
            commands::open_web_page,
        ])
        .run(tauri::generate_context!())
        .context("running the SAMML window")
}
