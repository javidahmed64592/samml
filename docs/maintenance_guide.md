# Software Maintenance Guide

How to set up a development environment for this project.

## Requirements

- Linux, the only platform SAMML supports
- [Rust](https://rustup.rs/), the latest stable version
- [cargo-deny](https://embarkstudios.github.io/cargo-deny/), to check dependencies: `cargo install --locked cargo-deny`
- [dist](https://axodotdev.github.io/cargo-dist), only needed to change how releases are built

## Running

The workspace has two crates: `samml-core`, with all the logic, and `samml-cli`, the `samml` command. Run the command with:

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

## Testing, Linting and Formatting

CI runs these on every pull request:

```sh
# Check dependencies' licences and known vulnerabilities
cargo deny check

# Format code (add --check to only report problems)
cargo fmt --all

# Lint code
cargo clippy --workspace --all-targets -- -D warnings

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
