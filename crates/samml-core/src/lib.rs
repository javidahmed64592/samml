//! SAMML core: everything the desktop app does, with no user interface of its
//! own.
//!
//! The data types (app config, library, profiles) are in the `samml-manifest`
//! crate, which the app's WASM frontend shares.
//!
//! Entry point
//! - `manager`: every player action as one method; what the app calls
//!
//! Data and files
//! - `config`: the app config: load, check, save, first-run status
//! - `platform`: XDG locations and finding the game in Steam libraries
//! - `library`: the mods in staging and their deploy rules
//! - `profiles`: profile files on disk (list, create, save, rename, ...)
//! - `receipt`: record of what a deploy changed
//! - `backups`: stock game files moved aside while a mod replaces them
//!
//! Operations
//! - `import`: copying files and folders into a mod's folder
//! - `browse`: listing what is inside a mod's folder, or the files chosen for a new one
//! - `left_out`: what in a mod's folder none of its rules deploys
//! - `profile_mods`: editing which mods a profile uses (in memory)
//! - `usage`: who uses a mod, and deleting a mod from the library and every profile
//! - `resolve`: a profile's active mods joined with their deploy rules
//! - `links`: which symlinks a mod needs (shared by `plan` and `deploy`)
//! - `spelling`: paths in the game folder spelled as it spells them, ignoring case
//! - `plan`: what deploying a profile would do, and whether the game matches
//! - `deploy`: symlink mods into the game directory and undo it
//! - `kept`: the files a profile keeps from playing, put back when it is deployed
//! - `saves`: the game's saves, one set per profile, swapped at deploy and clean
//! - `repair`: put the game directory back when the receipt cannot be used
//! - `game`: start the game through Steam, and see whether it is running
//! - `web`: SAMML's pages on the web, opened in the player's browser
//! - `setup_zip`: the whole setup (the SAMML folder) as one zip, written and unpacked
//! - `unzip`: unpacking zips safely, and unpacking a mod's zip, .7z or .rar to import it
//! - `archives`: reading .7z and .rar archives through the system's libarchive
//!
//! Helpers
//! - `rules`: validating deploy rules
//! - `paths`: validating and joining user-supplied relative paths
//! - `slug`: display name -> filename-safe handle
//!
//! See [`how_it_works`] for the folders and files SAMML keeps and what it does
//! to the game folder, and the [`maintenance_guide`] for how to set up a
//! development environment.

pub mod archives;
pub mod backups;
pub mod browse;
pub mod config;
pub mod deploy;
pub mod game;
pub mod import;
pub mod kept;
pub mod left_out;
pub mod library;
pub mod links;
pub mod manager;
pub mod paths;
pub mod plan;
pub mod platform;
pub mod profile_mods;
pub mod profiles;
pub mod receipt;
pub mod repair;
pub mod resolve;
pub mod rules;
pub mod saves;
pub mod setup_zip;
pub mod slug;
pub mod spelling;
pub mod unzip;
pub mod usage;
pub mod web;

#[cfg(doc)]
#[doc = include_str!("../../../docs/how_it_works.md")]
pub mod how_it_works {}

#[cfg(doc)]
#[doc = include_str!("../../../docs/maintenance_guide.md")]
pub mod maintenance_guide {}
