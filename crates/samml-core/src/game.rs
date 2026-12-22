//! The game as a program: starting it through Steam, and seeing whether it
//! is running, so that Play can take the mods out once it closes.
//!
//! The game runs under Proton, so it is found by its command line rather
//! than by a program name: any process with an argument whose file name is
//! `gta-sa.exe` (any case, after the last `/` or `\`), which covers the
//! Wine process and Steam's launch wrappers around it. This reads `/proc`,
//! which on Linux shows the processes of Flatpak's Steam too.
//!
//! [`Game`] is what `Manager` uses, so its tests can stand in for the game.

use anyhow::{Context, Result};
use samml_manifest::AppConfig;
use std::fs;
use std::path::Path;
use std::process::Command;

/// The game's program, as it appears in a command line.
const PROGRAM: &str = "gta-sa.exe";

/// Starting the game, and whether it runs.
pub trait Game: Send + Sync {
    /// True while the game is running.
    fn is_running(&self) -> bool;
    /// Asks the game to start, without waiting for it.
    fn launch(&self, config: &AppConfig) -> Result<()>;
}

/// The game installed through Steam, as found in `/proc`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SteamGame;

impl Game for SteamGame {
    fn is_running(&self) -> bool {
        running_in(Path::new("/proc"))
    }

    fn launch(&self, config: &AppConfig) -> Result<()> {
        launch(config)
    }
}

/// Asks Steam to start the game, without waiting for it. Fails if the
/// config has no `steam_app_id` or `steam` isn't on `PATH`.
pub fn launch(app: &AppConfig) -> Result<()> {
    let app_id = app
        .steam_app_id
        .context("steam_app_id is not set in the config")?;
    let mut child = Command::new("steam")
        .arg("-applaunch")
        .arg(app_id.to_string())
        .spawn()
        .context("failed to run 'steam' - is it on PATH?")?;
    // Waited for on its own thread, so it doesn't linger as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// True if a process listed in `proc_dir` (laid out as `/proc`) runs the
/// game. Processes that end while it looks are skipped.
pub fn running_in(proc_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(proc_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let is_process = entry
            .file_name()
            .to_str()
            .is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()));
        is_process && fs::read(entry.path().join("cmdline")).is_ok_and(|line| runs_the_game(&line))
    })
}

/// True if a command line (`/proc/<pid>/cmdline`: arguments ended by NUL)
/// has the game's program as an argument.
fn runs_the_game(cmdline: &[u8]) -> bool {
    cmdline.split(|&b| b == 0).any(|arg| {
        let arg = String::from_utf8_lossy(arg);
        let file = arg.rsplit(['/', '\\']).next().unwrap_or_default();
        file.eq_ignore_ascii_case(PROGRAM)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn process(proc_dir: &Path, pid: &str, args: &[&str]) {
        let dir = proc_dir.join(pid);
        fs::create_dir_all(&dir).unwrap();
        let mut line = args.join("\0").into_bytes();
        line.push(0);
        fs::write(dir.join("cmdline"), line).unwrap();
    }

    #[test]
    fn the_game_is_found_by_its_program_in_any_argument_and_case() {
        let proc_dir = TempDir::new().unwrap();
        process(proc_dir.path(), "1", &["/usr/lib/systemd/systemd"]);
        process(proc_dir.path(), "200", &["steam", "-applaunch", "12120"]);
        assert!(!running_in(proc_dir.path()));

        process(
            proc_dir.path(),
            "4242",
            &[r"Z:\home\me\Steam\steamapps\common\Grand Theft Auto San Andreas\GTA-SA.EXE"],
        );
        assert!(running_in(proc_dir.path()));
    }

    #[test]
    fn steams_wrapper_counts_and_names_that_only_contain_the_program_do_not() {
        let proc_dir = TempDir::new().unwrap();
        process(
            proc_dir.path(),
            "10",
            &["/home/me/notes/gta-sa.exe.txt", "--about=gta-sa.exe-mods"],
        );
        // Not a process: not a number.
        process(proc_dir.path(), "self", &["/games/gta-sa.exe"]);
        assert!(!running_in(proc_dir.path()));

        process(
            proc_dir.path(),
            "11",
            &[
                "/home/me/.steam/steam/ubuntu12_32/reaper",
                "SteamLaunch",
                "AppId=12120",
                "--",
                "/home/me/.steam/steam/steamapps/common/Proton 9.0/proton",
                "waitforexitandrun",
                "/home/me/.steam/steam/steamapps/common/Grand Theft Auto San Andreas/gta-sa.exe",
            ],
        );
        assert!(running_in(proc_dir.path()));
    }

    #[test]
    fn a_missing_proc_folder_means_not_running() {
        let root = TempDir::new().unwrap();
        assert!(!running_in(&root.path().join("nope")));
    }
}
