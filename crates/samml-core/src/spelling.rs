//! Spelling paths in the game folder the way they are already spelled,
//! ignoring case, because that is how the game sees them.
//!
//! Mods are made on Windows, where `Data` and `data` are one folder. The
//! game runs under Wine (Proton), which looks a path up one part at a
//! time: the exact spelling if it is there, or else the first entry that
//! matches ignoring case, without looking in any other. So a mod's `Data/`
//! made beside the game's `data/` splits the folder in two: the game reads
//! one of them, depending on the order they are listed in, and never sees
//! what is in the other. A mod's `vorbisfile.dll` beside the game's
//! `vorbisFile.dll` is a second file rather than a replacement, so the
//! stock one is neither backed up nor replaced.
//!
//! [`Spelling`] takes each part of a path, in order, as it is spelled by:
//! the game folder, exactly; else a path already spelled (an earlier
//! mod's, in deploy order); else the game folder, ignoring case; else as
//! given. `links::expand` spells every folder and link of a deploy this
//! way, so `plan` and `deploy` see the same paths, and conflicts, backups
//! and clashes then compare spelled paths. `kept::placement` spells kept
//! files the same way.
//!
//! The game folder counts as it is before a deploy: given the receipt of
//! the one in it, what that deploy put in (or what was made while it was
//! in) is left out, since tearing it down takes those out first. Links are
//! never the game's. Depends on `receipt`.

use crate::receipt::Receipt;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// A name as it compares ignoring case.
fn folded(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

/// Spells paths in `game_dir` the way the game folder, and the paths
/// spelled before them, already spell them (see the module docs).
#[derive(Debug)]
pub struct Spelling<'a> {
    game_dir: &'a Path,
    receipt: Option<&'a Receipt>,
    /// The game's own names in each folder (relative to `game_dir`), as
    /// listed, sorted.
    listed: HashMap<PathBuf, Vec<OsString>>,
    /// The spelling chosen for a name, by the folder it is in (spelled,
    /// relative to `game_dir`) and the name ignoring case.
    chosen: HashMap<(PathBuf, String), OsString>,
}

impl<'a> Spelling<'a> {
    /// Spells paths against `game_dir`, as it is without what `receipt`'s
    /// deploy put there (all of it, with no receipt).
    pub fn new(game_dir: &'a Path, receipt: Option<&'a Receipt>) -> Self {
        Self {
            game_dir,
            receipt,
            listed: HashMap::new(),
            chosen: HashMap::new(),
        }
    }

    /// The game's own names in `dir` (relative to `game_dir`), sorted.
    fn names_in(&mut self, dir: &Path) -> &[OsString] {
        if !self.listed.contains_key(dir) {
            let mut names: Vec<OsString> = fs::read_dir(self.game_dir.join(dir))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_symlink()))
                .map(|entry| entry.file_name())
                .filter(|name| {
                    let rel = dir.join(name).to_string_lossy().into_owned();
                    self.receipt
                        .is_none_or(|receipt| receipt.was_there_before(&rel))
                })
                .collect();
            names.sort();
            self.listed.insert(dir.to_path_buf(), names);
        }
        &self.listed[dir]
    }

    /// `name` in `dir` (spelled, relative to `game_dir`), spelled.
    fn spell_name(&mut self, dir: &Path, name: &OsStr) -> OsString {
        let key = (dir.to_path_buf(), folded(name));
        let names = self.names_in(dir);
        if names.iter().any(|n| n == name) {
            return name.to_os_string();
        }
        let in_game = names.iter().find(|n| folded(n) == key.1).cloned();
        let spelled = match self.chosen.get(&key) {
            Some(chosen) => chosen.clone(),
            None => in_game.unwrap_or_else(|| name.to_os_string()),
        };
        self.chosen.entry(key).or_insert_with(|| spelled.clone());
        spelled
    }

    /// `rel` (relative to `game_dir`), spelled. Later paths follow its
    /// spelling where the game folder has none of its own.
    pub fn spell_relative(&mut self, rel: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for part in rel.components() {
            match part {
                Component::Normal(name) => {
                    let spelled = self.spell_name(&out, name);
                    out.push(spelled);
                }
                other => out.push(other),
            }
        }
        out
    }

    /// `path`, spelled if it is in `game_dir`, as it is otherwise.
    pub fn spell(&mut self, path: &Path) -> PathBuf {
        match path.strip_prefix(self.game_dir) {
            Ok(rel) => {
                let rel = self.spell_relative(rel);
                self.game_dir.join(rel)
            }
            Err(_) => path.to_path_buf(),
        }
    }
}

/// `path` as it compares ignoring case: two paths the game sees as one
/// fold to the same.
pub fn fold(path: &Path) -> String {
    folded(path.as_os_str())
}

/// True if `name` is `expected`, ignoring case.
pub fn same_name(name: &OsStr, expected: &str) -> bool {
    folded(name) == expected.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use tempfile::TempDir;

    fn game(items: &[&str]) -> TempDir {
        let game = TempDir::new().unwrap();
        for item in items {
            let path = game.path().join(item);
            if item.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "x").unwrap();
            }
        }
        game
    }

    fn spell(spelling: &mut Spelling, rel: &str) -> String {
        spelling
            .spell_relative(Path::new(rel))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn a_path_takes_the_game_folders_spelling() {
        let game = game(&["data/handling.cfg", "vorbisFile.dll", "data/Icons/"]);
        let mut spelling = Spelling::new(game.path(), None);
        assert_eq!(
            spell(&mut spelling, "DATA/HANDLING.CFG"),
            "data/handling.cfg"
        );
        assert_eq!(spell(&mut spelling, "vorbisfile.dll"), "vorbisFile.dll");
        assert_eq!(spell(&mut spelling, "Data/icons/x.png"), "data/Icons/x.png");
    }

    #[test]
    fn what_the_game_folder_lacks_follows_the_first_spelling() {
        let game = game(&["data/"]);
        let mut spelling = Spelling::new(game.path(), None);
        assert_eq!(spell(&mut spelling, "CLEO/a.cs"), "CLEO/a.cs");
        assert_eq!(spell(&mut spelling, "cleo/b.cs"), "CLEO/b.cs");
        assert_eq!(spell(&mut spelling, "Cleo/A.cs"), "CLEO/a.cs");
        assert_eq!(spell(&mut spelling, "DATA/CLEO/x"), "data/CLEO/x");
    }

    #[test]
    fn an_exact_match_wins_where_the_game_has_two_spellings() {
        let game = game(&["data/", "Data/"]);
        let mut spelling = Spelling::new(game.path(), None);
        assert_eq!(spell(&mut spelling, "Data/x"), "Data/x");
        assert_eq!(spell(&mut spelling, "data/y"), "data/y");
        // Neither exactly: the first listed, as for any other match.
        assert_eq!(spell(&mut spelling, "DATA/z"), "Data/z");
    }

    #[test]
    fn links_and_what_a_deploy_made_are_not_the_games() {
        let game = game(&["data/", "CLEO/", "made/"]);
        std::os::unix::fs::symlink("/nowhere", game.path().join("Linked.asi")).unwrap();
        let receipt = Receipt {
            created_dirs: vec!["CLEO".into()],
            game_files: Some(BTreeSet::from(["data".to_string()])),
            ..Receipt::default()
        };
        let mut spelling = Spelling::new(game.path(), Some(&receipt));
        assert_eq!(spell(&mut spelling, "cleo/a.cs"), "cleo/a.cs");
        assert_eq!(spell(&mut spelling, "MADE/x"), "MADE/x");
        assert_eq!(spell(&mut spelling, "linked.asi"), "linked.asi");
        assert_eq!(spell(&mut spelling, "Data/x"), "data/x");

        // An older receipt, without a snapshot, names only its folders.
        let old = Receipt {
            created_dirs: vec!["CLEO".into()],
            ..Receipt::default()
        };
        let mut spelling = Spelling::new(game.path(), Some(&old));
        assert_eq!(spell(&mut spelling, "cleo/a.cs"), "cleo/a.cs");
        assert_eq!(spell(&mut spelling, "MADE/x"), "made/x");
    }

    #[test]
    fn paths_outside_the_game_folder_are_left_alone() {
        let game = game(&["data/"]);
        let mut spelling = Spelling::new(game.path(), None);
        assert_eq!(
            spelling.spell(Path::new("/elsewhere/Data")),
            Path::new("/elsewhere/Data")
        );
        assert_eq!(
            spelling.spell(&game.path().join("Data/x")),
            game.path().join("data/x")
        );
    }

    #[test]
    fn names_compare_ignoring_case() {
        assert!(same_name(OsStr::new("ModLoader"), "modloader"));
        assert!(!same_name(OsStr::new("modloaders"), "modloader"));
        assert_eq!(
            fold(Path::new("CLEO/Cleo.log")),
            fold(Path::new("cleo/cleo.LOG"))
        );
    }
}
