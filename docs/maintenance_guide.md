# Software Maintenance Guide

How to set up a development environment for this project.

## Requirements

- Linux, the only platform SAMML supports
- [Rust](https://rustup.rs/), the latest stable version, with the WASM target: `rustup target add wasm32-unknown-unknown`
- The system libraries for the desktop app: WebKitGTK 4.1 and D-Bus (`webkit2gtk-4.1` on Arch; `libwebkit2gtk-4.1-dev libdbus-1-dev` on Debian and Ubuntu)
- [Trunk](https://trunkrs.dev/), to build the app's frontend: `cargo install --locked trunk`
- The [Tauri CLI](https://v2.tauri.app/reference/cli/), to run and build the app: `cargo install --locked tauri-cli --version '^2'`
- [cargo-deny](https://embarkstudios.github.io/cargo-deny/), to check dependencies: `cargo install --locked cargo-deny`
- [dist](https://axodotdev.github.io/cargo-dist), only needed to change how releases are built

## Running

The workspace has these crates:

- `crates/samml-core`: all the logic
- `crates/samml-manifest`: the data types, shared by the core and the app's frontend (which can't depend on the core, because it is compiled to WASM)
- `crates/samml-cli`: the `samml` command
- `src-tauri` (`samml-gui`): the desktop app's backend, whose commands call the core
- `ui` (`samml-ui`): the desktop app's frontend, in Leptos, built by Trunk

Run the command with:

```sh
cargo run -p samml -- <command>
```

Without a command, it lists them. To try it without touching your real setup, point the XDG folders somewhere else, and use a stand-in game folder. `init` only needs it to hold a file called `gta-sa.exe`:

```sh
export XDG_CONFIG_HOME=/tmp/samml/config XDG_DATA_HOME=/tmp/samml/data
mkdir -p "/tmp/samml/Grand Theft Auto San Andreas"
touch "/tmp/samml/Grand Theft Auto San Andreas/gta-sa.exe"
cargo run -p samml -- init "/tmp/samml/Grand Theft Auto San Andreas"
cargo run -p samml -- list
```

Run the desktop app from the repository's root folder with:

```sh
cargo tauri dev
```

This serves the frontend with Trunk on port 1420 and opens the app, reloading when the code changes. It uses the same config as the command, so the XDG folders above work for it too. If the window stays blank (seen with NVIDIA graphics on X11), set `WEBKIT_DISABLE_DMABUF_RENDERER=1`.

`cargo tauri build --no-bundle` builds the app with its frontend built in, to `target/release/samml-gui`.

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

## Changing the Release Workflow

`.github/workflows/release.yml` is generated, so don't edit it by hand. Change `dist-workspace.toml`, then run:

```sh
dist generate
```

Releases contain only the `samml` command: the app's crates set `dist = false`, and `precise-builds` keeps dist from building them.
