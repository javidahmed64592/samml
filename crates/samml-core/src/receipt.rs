//! The deploy receipt: a record in `GAME_DIR` of exactly what a deploy
//! changed, so teardown can undo it and nothing else.
//!
//! Owns reading, writing and removing the receipt file. Knows nothing about
//! how links are made (that is `deploy`).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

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
    /// Every directory (relative to GAME_DIR) the deploy has to create to
    /// make room for a symlink, that did NOT already exist beforehand.
    /// Teardown removes them deepest first, whatever the order here.
    #[serde(default)]
    pub created_dirs: Vec<String>,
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
