# SAMML - San Andreas Mod Manager Linux

A Linux-only mod manager for GTA: San Andreas (v1.0, Steam), in Rust.
Mods are symlinked from a staging folder into the game folder, file by file in real folders; nothing is copied at deploy time.

The core library and the desktop app (Tauri + Leptos) are done. SAMML is the app only: there is no command-line interface.
Open work and its requirements are in the backlog (project `samml`), not in this file.

## Product Goal

The UI manages everything: players never open mod folders, the config file or profile files.
So every player action is a `Manager` method, and every problem is reported in words the player can act on.

## Where to Look

- `README.md`: the player's guide, in the order a new player goes (install, first start, adding mods, profiles and Play, saves, backups, troubleshooting), with screenshots from `docs/images/`. Update it when player-facing behaviour changes, and retake a screenshot when what it shows changes (`docs/maintenance_guide.md` says how).
- `docs/how_it_works.md`: the reference page, linked from the README and the app's About: the folders, the file formats (config, library file, profiles), deploy rules with the rsync-style trailing-slash convention, what makes a valid mod name, kept files, saves, the receipt, backups and repair. Keep it true when any of those change.
- `crates/samml-core/src/lib.rs`: one line per module. Each module's top doc comment says what it owns, how it behaves and what it depends on. Read it before changing the module, and keep it true.
- `CHANGELOG.md`: what changed for players in each version, newest first; each section is that release's notes.
- `docs/maintenance_guide.md`: development setup, how to run the app against a stand-in setup (`docs/stand_in_setup.sh`) without touching a real one, how to retake the screenshots, how to build the bundles, and how releases work.
- `tests/`: fixtures shared by tests (`config.json`, `profiles/`, `library/`).

## Layout

- `crates/samml-core/`: all logic. `manager.rs` is the facade: what the app calls.
- `crates/samml-manifest/`: the data types, used as `samml_manifest::...` everywhere. Its own crate so the WASM frontend can use them; it depends only on serde.
- `src-tauri/` (package and program `samml`): Tauri commands, each a one-line call into `Manager`, which `state.rs` opens on first use. `src-tauri/linux/` has the desktop entry template and AppStream metadata the bundles install.
- `ui/` (`samml-ui`): Leptos frontend, compiled to WASM with Trunk. `api.rs` has one typed function per command; it never depends on `samml-core`.

Modules depend one way:
`samml-manifest` (data types) <- helpers (`rules`, `paths`, `slug`)
<- data and files (`manifest`, `config`, `platform`, `library`, `profiles`, `receipt`, `backups`)
<- operations (`import`, `archives`, `unzip`, `browse`, `profile_mods`, `usage`, `resolve`, `links`, `kept`, `saves`, `plan`, `deploy`, `repair`, `game`)
<- `manager`.
`library` and `profile_mods` don't know about each other; `usage` and `resolve` are where they meet.

## Commands

All of these must pass before a PR:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p samml-ui -p samml-manifest --target wasm32-unknown-unknown -- -D warnings
cargo test --workspace
cargo deny check
```

## Rules That Are Easy to Break

- **The version is in the workspace's `Cargo.toml` and must match `Cargo.lock`**, the newest release in `src-tauri/linux/io.github.javidahmed64592.samml.metainfo.xml`, and the newest section of `CHANGELOG.md`, on the same date (a test checks it). The release's notes are that section.
- **Pushing a version tag publishes a release.** Merging doesn't. The tag is `v` plus the workspace version (`v0.2.0`); the release workflow refuses any other.
- **Doc comments on every public item, and a top doc comment on every module.** `missing_docs` is a warning and CI treats warnings as errors.
- **Repository files such as the CI workflows come from [template-rust](https://github.com/javidahmed64592/template-rust).** This project has its own copies; copy changes across by hand, in both directions. The exception is `release.yml`: the template releases with dist, this project with tauri-action, so don't copy release changes either way.

## Conventions

- Core never prints and never reads `std::env::args`; it returns data or `anyhow::Result`.
- Core functions take explicit paths or `&AppConfig`; no global state.
- One concern per module. New logic goes in the module for that concern; don't grow `lib.rs` beyond the module list.
- `samml-manifest` holds data types only, and must keep compiling to WASM (no filesystem, no Unix APIs). Types that cross the Tauri boundary derive `Serialize` and `Deserialize`.
- Tauri commands are `#[tauri::command(async, rename_all = "snake_case")]`, so they run off the main thread and take the frontend's snake_case argument names, and return `Result<_, String>` with the whole error chain (`state::message`).
- The look is dark only: near-black, gold and white, Anton for titles and the menu, Inter for the rest. Colours and fonts are the variables at the top of `ui/styles.css`; use them rather than new colours. Fonts and images are bundled (`ui/fonts/` with their licences, `ui/images/`), since the CSP allows nothing from the network. No art, logos or fonts of Rockstar's.
- In the frontend, load data under `<Transition>`, not `<Suspense>`: a `Suspense` swaps its content out whenever a resource under it reloads, which takes the focus from the text box the player is typing in. Checks that run while typing (like setup's `check_config`) go into a signal from an effect, not a resource.
- Slugs and any other UI-supplied names are validated before they touch a path.
- Every behaviour change has a test. Filesystem tests use `tempfile`.
- Linux is the only platform; Unix-only APIs (symlinks) are fine.
- Nothing user-specific is in the repo. The config lives at `~/.config/samml/config.json`; `config.example.json` is the committed template.

## Terms

- **GAME_DIR**, **SAMML_DIR**: the two paths in the config (`AppConfig`).
- **STAGING_DIR** = `SAMML_DIR/staging`, the mod library; **PROFILES_DIR** = `SAMML_DIR/profiles`. Derived by `AppConfig::staging_dir()` / `profiles_dir()`, so one folder holds everything the player owns (and is what export will zip).
- **Library file**: `STAGING_DIR/.samml_library.json`, the single source of truth for mods: `{ "mods": { "<id>": { "name", "files"?, "unfinished"? } } }`; `unfinished` marks a mod while files are copied into it, so a copy the app was closed during is known on the next start (`"new_mod"` is a problem, `"added_files"` a warning). Every visible folder directly inside STAGING_DIR is a mod; a folder dropped in gets an id the next time the library is listed.
- **Mod id**: slug of the name plus four random hex digits (`widescreen_fix-9906`). Assigned once, never changed. Profiles refer to mods by id.
- **Kept files**: `PROFILES_DIR/<slug>/game/<path>`, what was made in GAME_DIR while the profile was deployed (and library files the game changed through a link), saved before teardown and put back by its next deploy (`kept`). Copied when the profile is duplicated, deleted with it.
- **Saves folder**: the game's `Documents/GTA San Andreas User Files` in its Proton prefix (`<library>/steamapps/compatdata/<app id>/pfx/drive_c/users/steamuser/`), found from GAME_DIR (`saves::folder`). **Profile saves**: `PROFILES_DIR/<slug>/saves/GTASAsf<n>.b`, swapped in at deploy and copied back at teardown (`saves`); saves there before the deploy wait in `.samml_saves_aside` inside the saves folder. `gta_sa.set`, Gallery and User Tracks are shared.
- **Profile**: `PROFILES_DIR/<slug>.json`, an ordered list of `{ id, active }`. The slug is the stable handle and doesn't change on rename. Names are unique ignoring case (slugs are made unique separately). List order is deploy order; CLEO and Modloader must come before mods that deploy into `modloader/`.
- **Receipt**: `GAME_DIR/.samml_receipt.json`, every symlink and created folder of the last deploy, the deployed profile's slug, what GAME_DIR held before (so teardown knows what is new), the linked library files' stamps, the kept files it put back, and the saves it set aside and put in.
- **Unzipped**: `SAMML_DIR/.samml_unzipped/<random>/<archive name>/`, a mod's `.zip`, `.7z` or `.rar` unpacked to import from like a folder (`unzip`, with `archives` for `.7z`/`.rar`); the archive's one folder if it has only one. Removed once imported, when the form drops it, and when the app starts.
- **Backups**: `GAME_DIR/.samml_backups/`, stock files moved aside while a mod replaces them. **Unrestored**: `GAME_DIR/.samml_unrestored/`, backups that repair could not put back.

## Invariants

The code and tests rely on these; a change that breaks one is a bug.

- **A failed or interrupted deploy can always be undone by `clean`.** Deploy works out and checks everything first, writes the whole receipt (atomically, flushed to disk), and only then changes the game folder. Every teardown step is safe whether or not its deploy step happened.
- **Deploying never changes STAGING_DIR, and playing only through a linked file.** Only files are links: every folder a mod deploys is a real folder in GAME_DIR (`links::expand`), so what the game writes lands there, not in the library. A library file the game rewrites through its link changes once; teardown keeps a copy for the profile, which uses it instead of the link from then on. A link whose folder leads into the library is refused before anything changes.
- **Kept files are never lost.** Teardown builds the profile's new set beside the old one and swaps it in before removing anything from the game, and the receipt's `placed_done` / `kept_saved` flags make a teardown stopped at any point safe to run again. Deleting the deployed profile is refused.
- **Saves are never lost.** A save leaves the saves folder only once it is copied to the profile, a profile's saves are only added to or replaced, and saves set aside are put back without overwriting anything. Which saves are the profile's is worked out from the receipt and the aside folder, so teardown can be run again after a stop at any point.
- **What the plan shows is what deploy does.** Both get their links from `links::mod_links`.
- **An untrustworthy receipt blocks deploy and clean.** If the receipt is unreadable, or backups or set-aside saves exist that it doesn't mention, the state is `NeedsRepair` and both refuse, pointing to repair. Repair doesn't trust the receipt, only touches links into STAGING_DIR, folders they leave empty, backups and set-aside saves, and never overwrites or deletes a backup or a save.
- **Deleting or renaming never touches the game folder.** The plan reports `OutOfDate`, and redeploying (which tears down first) fixes it.
- **User-supplied paths are relative, without `..`, and can't escape STAGING_DIR or GAME_DIR.** Deploy checks them again, because the files can be edited by hand.
- **Every change to the library, a profile or the game folder runs under `Manager`'s one lock.** Reads and `import_into_mod` don't, so a long copy never freezes the app. `Manager` stays `Send + Sync` so Tauri can hold it as shared state.
- **A saved config is always one the app can start with.** `save_config` refuses a config with problems and writes atomically.

## Decisions

Settled with the owner; don't reopen them without asking.

- **Play does the deploying.** Play puts the profile in and starts the game through Steam; SAMML watches for `gta-sa.exe` and takes the mods out when it closes. There are no manual deploy or remove buttons; Repair, and "Take the mods out" after a teardown that didn't finish, are the only other actions. A profile found in the game on start is taken out (or watched, if the game still runs). Nothing waits on Steam's process, so the window stays usable while playing.
- **Mods are independent of profiles.** Profiles only choose from the library; a mod is edited (renamed, rules changed, deleted) once, in the library.
- **Profiles refer to mods by id**, so renaming a mod is one folder rename plus one atomic library-file write (rolled back if the write fails). No profile is rewritten.
- **Name = folder = in-game name.** A mod's name is its staging folder and its `modloader/<name>` folder. Invalid names are rejected with the reason, never silently cleaned; names are unique ignoring case. Renaming may reset that mod's modloader settings; that is accepted.
- **A folder renamed by hand becomes a new mod with a new id.** The old entry shows "folder missing", and profiles show the mod as missing, until the player relinks it: the old entry takes the folder of a mod no profile uses (its name too) and keeps its id and rules, and that mod's entry is removed (`library::relink_mod`; any profile using it is switched to the old id).
- **Removing a mod from a profile keeps its files.** Deleting a mod from the library is a separate, confirmed action: the UI lists the profiles using it, and deleting removes it from all of them.
- **Problems are reported, not hidden.** A profile entry whose id isn't in the library, or whose folder is missing or unusable, is shown with the reason. `can_deploy` is false while any active mod has a problem, and deploy names every such mod.
- **Conflicts are warnings, not blockers.** Two active mods linking the same file: the later one wins. Mods placing files in the same folder (`modloader/Ragdoll/...` inside Modloader's `modloader`) is intended and isn't a conflict, and a folder deployed onto one that exists merges into it. Something inside another mod's linked *file* is a problem for the inner mod; a file where another mod deploys a folder is a problem for the later mod.
- **Inactive mods** appear in the plan with their links (for the "deploys to" column) but take no part in conflicts, ordering checks or the deployed state.
- **Rules:** an empty `files` list means the same as none (the whole mod goes to `modloader/<name>`). A target of `./` means the game folder itself. The UI hides the trailing-slash convention behind plain choices.
- **Imports copy on the Rust side from native paths** (Tauri dialog and drag-and-drop give paths), so file bytes never pass through the webview. Symlinks in a source are refused.
- **Config location:** `$XDG_CONFIG_HOME/samml/config.json`, default SAMML folder `$XDG_DATA_HOME/samml`; XDG variables are used only when absolute. The app uses only the standard location; there is no other lookup. The SAMML folder must not be inside the game folder or contain it.
- **Game detection** checks the native, `~/.steam` and Flatpak Steam roots plus every library in `libraryfolders.vdf`, for `steamapps/common/Grand Theft Auto San Andreas` containing `gta-sa.exe` (any case).
- **Releases:** the app is released with tauri-action as an AppImage, a .deb and an .rpm, for x86_64 and arm64; no dist, shell installer or Homebrew formula.
- **Archives:** zips are read with the `zip` crate; `.7z` and `.rar` with the system's libarchive (`compress-tools`), a dependency of the .deb and .rpm and carried in the AppImage. `unrar` isn't used, since its licence isn't free.
