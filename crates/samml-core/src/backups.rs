//! Stock game files moved aside while a mod's link (or a profile's kept
//! copy) takes their place: `GAME_DIR/.samml_backups/<path relative to
//! GAME_DIR>`.
//!
//! Owns where backups live, moving a game file aside, whether any are
//! left, and tidying the backup folder. Putting them back is done by
//! `deploy` (by receipt) and `repair` (without one).

use anyhow::{Context, Result, bail};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The folder in GAME_DIR where stock files are kept while a mod replaces them.
pub const BACKUP_DIR: &str = ".samml_backups";

/// The backup folder.
pub fn root(game_dir: &Path) -> PathBuf {
    game_dir.join(BACKUP_DIR)
}

/// Where the game's item at `rel` is kept while a link replaces it.
pub fn path_for(game_dir: &Path, rel: &str) -> PathBuf {
    root(game_dir).join(rel)
}

/// Makes room at `path` (in GAME_DIR) for a link or a kept file: removes
/// a link that is there, or moves a real file or folder into the backups,
/// refusing if a backup of it is already there.
pub fn move_aside(game_dir: &Path, path: &Path) -> Result<()> {
    if path.is_symlink() {
        return fs::remove_file(path).with_context(|| format!("removing {}", path.display()));
    }
    if !path.exists() {
        return Ok(());
    }
    let rel = path.strip_prefix(game_dir).unwrap_or(path);
    let backup = path_for(game_dir, &rel.to_string_lossy());
    if backup.exists() {
        bail!(
            "a backup already exists at {} but {} is not a symlink - \
             refusing to proceed, this looks like a leftover inconsistent state",
            backup.display(),
            path.display()
        );
    }
    if let Some(parent) = backup.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(path, &backup)
        .with_context(|| format!("backing up {} -> {}", path.display(), backup.display()))
}

fn collect_files(dir: &Path, rel: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let rel = rel.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            collect_files(&entry.path(), &rel, out)?;
        } else {
            out.push(rel.to_string_lossy().into_owned());
        }
    }
    Ok(())
}

/// Every backed-up file (paths relative to GAME_DIR, sorted), ignoring
/// empty folders. A backed-up game folder is listed by the files in it.
pub fn files(game_dir: &Path) -> Result<Vec<String>> {
    let root = root(game_dir);
    let mut out = Vec::new();
    match fs::symlink_metadata(&root) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", root.display())),
        Ok(meta) if !meta.is_dir() => out.push(BACKUP_DIR.to_string()),
        Ok(_) => collect_files(&root, Path::new(""), &mut out)?,
    }
    out.sort();
    Ok(out)
}

/// True if any backed-up file is waiting to be put back.
pub fn any(game_dir: &Path) -> Result<bool> {
    Ok(!files(game_dir)?.is_empty())
}

/// Removes every empty folder inside `dir` (deepest first), then `dir`
/// itself if it ended up empty. Never follows symlinks and never removes
/// anything that holds a file.
fn remove_empty_folders(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        if entry.file_type()?.is_dir() {
            remove_empty_folders(&entry.path())?;
        }
    }
    match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if matches!(e.kind(), ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound) => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", dir.display())),
    }
}

/// Removes the folders left empty in the backup folder once its items have
/// been put back, and the backup folder itself if nothing is left.
pub fn tidy(game_dir: &Path) -> Result<()> {
    let root = root(game_dir);
    if root.is_dir() && !root.is_symlink() {
        remove_empty_folders(&root)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn empty_folders_are_not_backups() {
        let game = TempDir::new().unwrap();
        assert!(!any(game.path()).unwrap());

        fs::create_dir_all(root(game.path()).join("data/sub")).unwrap();
        assert!(!any(game.path()).unwrap());

        fs::write(path_for(game.path(), "data/sub/stock.dat"), "x").unwrap();
        assert!(any(game.path()).unwrap());
        assert_eq!(files(game.path()).unwrap(), ["data/sub/stock.dat"]);
    }

    #[test]
    fn tidy_removes_only_empty_folders() {
        let game = TempDir::new().unwrap();
        fs::create_dir_all(root(game.path()).join("empty/deeper")).unwrap();
        fs::create_dir_all(root(game.path()).join("full")).unwrap();
        fs::write(path_for(game.path(), "full/f"), "x").unwrap();

        tidy(game.path()).unwrap();

        assert!(!root(game.path()).join("empty").exists());
        assert!(path_for(game.path(), "full/f").is_file());

        fs::remove_file(path_for(game.path(), "full/f")).unwrap();
        tidy(game.path()).unwrap();
        assert!(!root(game.path()).exists());
    }
}
