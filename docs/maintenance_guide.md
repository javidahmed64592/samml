# Software Maintenance Guide

How to set up a development environment for this project.

## Requirements

- Linux, the only platform SAMML supports
- [Rust](https://rustup.rs/), the latest stable version, with the WASM target: `rustup target add wasm32-unknown-unknown`
- The system libraries for the desktop app: WebKitGTK 4.1, D-Bus, and libarchive for `.7z` and `.rar` mods, found through pkg-config (`webkit2gtk-4.1 libarchive pkgconf` on Arch; `libwebkit2gtk-4.1-dev libdbus-1-dev libarchive-dev pkg-config` on Debian and Ubuntu)
- [Trunk](https://trunkrs.dev/), to build the app's frontend: `cargo install --locked trunk`
- The [Tauri CLI](https://v2.tauri.app/reference/cli/), to run and build the app: `cargo install --locked tauri-cli --version '^2'`
- [cargo-deny](https://embarkstudios.github.io/cargo-deny/), to check dependencies: `cargo install --locked cargo-deny`

## Running

The workspace has these crates:

- `crates/samml-core`: all the logic
- `crates/samml-manifest`: the data types, shared by the core and the app's frontend (which can't depend on the core, because it is compiled to WASM)
- `src-tauri` (`samml`): the desktop app's backend, whose commands call the core
- `ui` (`samml-ui`): the desktop app's frontend, in Leptos, built by Trunk

The [code's documentation](https://javidahmed64592.github.io/samml/), from the crates' and modules' doc comments, is published from `main` by `.github/workflows/docs.yml` each time something is merged. `cargo doc --no-deps --open` builds it locally.

Run the app from the repository's root folder with:

```sh
cargo tauri dev
```

This serves the frontend with Trunk on port 1420 and opens the app, reloading when the code changes.

With NVIDIA graphics on X11 (an X11 session, or XWayland with `GDK_BACKEND=x11`), WebKit's DMA-BUF renderer leaves the window blank, so the app sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` itself there (`src-tauri/src/rendering.rs`). Setting the variable yourself, to any value, overrides that.

To try it without touching your real setup, point the XDG folders somewhere else before running it, and use a stand-in game folder. Setup only needs it to hold a file called `gta-sa.exe`, so choose this folder on the setup screen:

```sh
export XDG_CONFIG_HOME=/tmp/samml/config XDG_DATA_HOME=/tmp/samml/data
mkdir -p "/tmp/samml/Grand Theft Auto San Andreas"
touch "/tmp/samml/Grand Theft Auto San Andreas/gta-sa.exe"
cargo tauri dev
```

For a setup with something in it, `docs/stand_in_setup.sh [folder]` (by default `/tmp/samml-stand-in`) makes a home folder with a stand-in game in a Steam library and its saves folder, a library of made-up mods, three profiles with saves and kept files, and a stand-in `steam` command, so **Play** starts a stand-in game that closes by itself after `$GAME_SECONDS` (30 by default). It prints the commands that start the built app against it, set up or at the setup screen. Running it again starts over.

## Screenshots

The README's screenshots are in `docs/images/`. Take them again after changing what they show:

1. `cargo tauri build --no-bundle`, then `docs/stand_in_setup.sh` with its default folder, so the paths on the setup screen are short.
2. Start the app as the script says, with `GDK_BACKEND=x11` added on Wayland so the window can be sized and captured, and make the window 1100×780: `xdotool search --name '^SAMML$' windowsize 1100 780`.
3. Take each with `import -window "$(xdotool search --name '^SAMML$')" docs/images/<name>.png` (ImageMagick), then `magick docs/images/<name>.png -strip docs/images/<name>.png`:
   - `setup.png`: the setup screen (the script's second command).
   - `profile.png`: the "Default" profile.
   - `add_mod.png`: **Library**, **Add a mod**, with `downloads/Sunset Glow.zip` from the stand-in folder dropped onto the form.
   - `playing.png`: the "Default" profile a few seconds after **Play**, while the stand-in game runs.
4. Stop the stand-in Steam: `pkill -f samml-stand-in-steam`.
5. After retaking `profile.png`, run `docs/social_preview.sh` to make `docs/images/social_preview.png` again (it needs ImageMagick, `rsvg-convert` and Python's fontTools with brotli), and upload it as the social preview in the repository's settings on GitHub (**Settings**, **General**, **Social preview**), which is the picture shown where the repository is linked.

## Building

`cargo tauri build --no-bundle` builds the app with its frontend built in, to `target/release/samml`.

`cargo tauri build` also makes the AppImage, .deb and .rpm that a release publishes, in `target/release/bundle/`. Their settings are under `bundle` in `src-tauri/tauri.conf.json`.

### The Icon

`src-tauri/icons/icon.svg` is the source of the app icon, and the frontend shows it as SAMML's mark. After changing it, make the PNGs again and keep only the sizes `bundle.icon` lists:

```sh
cd src-tauri
cargo tauri icon icons/icon.svg -o /tmp/samml-icons
cp /tmp/samml-icons/{32x32,64x64,128x128,icon}.png icons/
cp /tmp/samml-icons/128x128@2x.png icons/256x256.png
```

The first PNG in `bundle.icon` becomes the window's icon, so it is the 256 px one: X refuses the 512 px one as too large. The 256 px file is not named `128x128@2x.png`, which the bundles would install in a folder launchers don't look in.

### The Desktop Entry and AppStream Metadata

`src-tauri/linux/` holds what the bundles add for the desktop, as `bundle.linux` in `tauri.conf.json` sets up:

- `samml.desktop`: the template of the desktop entry (`SAMML.desktop`) the .deb and .rpm install, which the AppImage takes from the .deb's. It is Tauri's own template with a generic name and search keywords added.
- `io.github.javidahmed64592.samml.metainfo.xml`: the AppStream metadata that software centres such as GNOME Software and Discover show (summary, description, screenshots, releases), which every bundle installs in `/usr/share/metainfo/`. Its screenshots are the README's, from `main` on GitHub.

`src-tauri/tests/bundle.rs` checks them against `tauri.conf.json` and the version. After changing them, build the bundles and check what they install:

```sh
appstreamcli validate --no-net src-tauri/linux/io.github.javidahmed64592.samml.metainfo.xml
cargo tauri build --bundles deb
mkdir /tmp/samml-deb && cd /tmp/samml-deb
ar x ~-/target/release/bundle/deb/SAMML_*.deb && tar xf data.tar.gz
desktop-file-validate usr/share/applications/SAMML.desktop
appstreamcli validate-tree --no-net .
```

The release workflow validates the metadata before it builds anything.

## Testing, Linting and Formatting

CI runs these on every pull request:

```sh
# Check dependencies' licences and known vulnerabilities
cargo deny check

# Format code (add --check to only report problems)
cargo fmt --all

# Lint code
cargo clippy --workspace --all-targets -- -D warnings

# Lint the frontend for the target it runs on
cargo clippy -p samml-ui -p samml-manifest --target wasm32-unknown-unknown -- -D warnings

# Run tests
cargo test --workspace
```

Tests that use the file system work in temporary folders, and the shared fixtures are in `tests/`.

## Building Documentation

```sh
cargo doc --workspace --no-deps --open
```

This guide is part of the documentation. Its source is `docs/maintenance_guide.md`.

## Releasing

Before tagging, in the pull request that sets the version:

- Add a section at the top of `CHANGELOG.md`, headed `## <version> (<date>)`, saying what changed for players. It becomes the release's notes.
- Add the version at the top of `<releases>` in `src-tauri/linux/io.github.javidahmed64592.samml.metainfo.xml`, with the same date and a line or two on what changed: software centres show it.

A test fails until both name the workspace's version, on the same date.

Pushing a tag `v` followed by the version in the workspace's `Cargo.toml` (for example `v0.2.0`) runs `.github/workflows/release.yml`. It checks that the tag matches the version, creates a draft GitHub release with the changelog's section as its notes (under a screenshot and a link to the guide), builds the bundles on x86_64 and arm64 runners with [tauri-action](https://github.com/tauri-apps/tauri-action), uploads them, and publishes the release once every build has succeeded.

A pull request that changes the release workflow or the bundle settings runs the same builds without releasing anything, and keeps the bundles as the run's artifacts.
