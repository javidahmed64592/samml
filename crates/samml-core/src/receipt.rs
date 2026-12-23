//! The deploy receipt: a record in `GAME_DIR` of exactly what a deploy
//! changed, so teardown can undo it and nothing else.
//!
//! Owns reading, writing and removing the receipt file. Knows nothing about
//! how links are made (that is `deploy`).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub(crate) const RECEIPT_FILE: &str = ".samml_receipt.json";

/// The record of a deploy, `GAME_DIR/.samml_receipt.json`, which `clean` uses to undo it.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Receipt {
    /// Slug of the profile this deploy came from.
    #[serde(default)]
    pub profile: Option<String>,
    /// Every symlink path (relative to GAME_DIR) the deploy creates, in
    /// creation order. Written before any of them is made.
    pub links: Vec<String>,
    /// Every directory (relative to GAME_DIR) the deploy has to create for
    /// the mods' files, that did NOT already exist beforehand. Teardown
    /// removes them deepest first, whatever the order here.
    #[serde(default)]
    pub created_dirs: Vec<String>,
    /// Every real file and folder in GAME_DIR (relative to it, not SAMML's
    /// own) before the deploy changed anything. Whatever else is there at
    /// teardown was made while the profile was in, and is kept for it.
    /// `None` in receipts from versions that kept nothing.
    #[serde(default)]
    pub game_files: Option<BTreeSet<String>>,
    /// For each link, the size and change time of the library file it
    /// points at when deployed, so teardown can tell which the game changed.
    #[serde(default)]
    pub library_stamps: BTreeMap<String, Stamp>,
    /// The profile's kept files deploy puts into GAME_DIR, by path.
    #[serde(default)]
    pub placed_files: Vec<String>,
    /// The profile's kept folders deploy creates in GAME_DIR, by path.
    #[serde(default)]
    pub placed_folders: Vec<String>,
    /// Set once every kept file and folder has been put in. Until then,
    /// a kept item missing from the game was never put there, rather than
    /// removed while playing.
    #[serde(default)]
    pub placed_done: bool,
    /// Set once teardown has saved the kept files, so that if it is stopped
    /// before it finishes, running it again does not save them twice.
    #[serde(default)]
    pub kept_saved: bool,
    /// The game saves deploy swaps (see `saves`), or `None` if it swaps
    /// none: the saves folder was not found, or the receipt is from a
    /// version that did not swap saves.
    #[serde(default)]
    pub saves: Option<SavesRecord>,
}

impl Receipt {
    /// True if `rel` (relative to GAME_DIR) was there before this deploy
    /// changed anything: the game's own, not something the deploy made or
    /// something made while it was in, which tearing it down takes out.
    pub fn was_there_before(&self, rel: &str) -> bool {
        match &self.game_files {
            Some(files) => files.contains(rel),
            None => !self.created_dirs.iter().any(|dir| dir == rel),
        }
    }
}

/// What a deploy does with the game saves, by file name in the saves
/// folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavesRecord {
    /// Saves that were there before the deploy, which it moves aside so
    /// they are not mixed with the profile's, and teardown puts back.
    pub set_aside: Vec<String>,
    /// The profile's saves deploy puts in.
    pub placed: Vec<String>,
}

/// A file's size and last change time, to tell whether it has changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    /// Size in bytes.
    pub len: u64,
    /// Last modification, in nanoseconds since the Unix epoch.
    pub modified_ns: u64,
}

impl Stamp {
    /// The stamp of the file at `path` (following links), or `None` if it
    /// cannot be read.
    pub fn of(path: &Path) -> Option<Stamp> {
        let meta = fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Stamp {
            len: meta.len(),
            modified_ns: u64::try_from(modified.as_nanos()).ok()?,
        })
    }
}

fn receipt_path(game_dir: &Path) -> PathBuf {
    game_dir.join(RECEIPT_FILE)
}

fn tmp_path(game_dir: &Path) -> PathBuf {
    game_dir.join(format!("{RECEIPT_FILE}.tmp"))
}

/// Returns `None` when nothing is currently deployed.
pub fn read(game_dir: &Path) -> Result<Option<Receipt>> {
    let path = receipt_path(game_dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let receipt = serde_json::from_str(&text)
        .with_context(|| format!("parsing receipt {}", path.display()))?;
    Ok(Some(receipt))
}

/// Atomic and flushed to disk before returning: deploy writes the receipt
/// before changing the game directory, and a crash or power cut must not
/// leave it half-written or missing while the changes are there.
pub fn write(game_dir: &Path, receipt: &Receipt) -> Result<()> {
    let path = receipt_path(game_dir);
    let tmp = tmp_path(game_dir);
    let text = serde_json::to_string_pretty(receipt)?;
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, &path)?;
        fs::File::open(game_dir)?.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

/// Removes the receipt, and any temporary file a failed write left behind.
pub fn remove(game_dir: &Path) -> Result<()> {
    let _ = fs::remove_file(tmp_path(game_dir));
    let path = receipt_path(game_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}
