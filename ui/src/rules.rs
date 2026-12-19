//! A mod's deploy rules in plain terms, so the player never sees the
//! rsync-style trailing-slash convention the library file uses.
//!
//! A mod goes to modloader (no rules), straight into the game folder (one
//! rule, `./` to `./`), or wherever its custom rules say. Each custom rule
//! is a choice of what to place (an item, what is inside a folder, or
//! everything in the mod) and where (the game folder, inside a folder of
//! the game, or at an exact path). Converting both ways is lossless, so
//! editing a hand-written rule and saving it unchanged writes the same rule
//! back.
//!
//! An empty path never stands for anything: a rule whose item or game
//! path hasn't been filled in has a [`RuleForm::problem`] and is not saved,
//! so a half-filled rule can't send the whole mod into the game folder.

use samml_manifest::FileRule;

/// Where a mod's files go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deployment {
    /// The whole mod folder goes to `modloader/<name>`: no rules.
    Modloader,
    /// Everything in the mod folder goes straight into the game folder.
    GameFolder,
    /// Each rule places one item, or a folder's contents.
    Custom(Vec<RuleForm>),
}

/// One custom rule, as the editor shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleForm {
    /// What part of the mod it places.
    pub part: Part,
    /// The item's path inside the mod folder, without a trailing slash.
    /// Not used for [`Part::WholeMod`], but kept so switching back and
    /// forth doesn't lose what was typed.
    pub source: String,
    /// Where it goes.
    pub place: Place,
}

/// What part of the mod a custom rule places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The file or folder at `source`, as one item.
    Item,
    /// What is inside the folder at `source`.
    Contents,
    /// Everything in the mod folder.
    WholeMod,
}

/// Where a custom rule puts its item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Directly in the game folder, keeping its name.
    GameFolder,
    /// Inside this folder of the game, keeping its name.
    Inside(String),
    /// At exactly this path in the game, which may rename it.
    At(String),
}

/// The rule that sends the whole mod into the game folder.
const WHOLE_MOD: &str = "./";

impl Deployment {
    /// How the library's rules read in plain terms.
    pub fn from_files(files: Option<&[FileRule]>) -> Self {
        match files {
            None | Some([]) => Deployment::Modloader,
            Some([rule]) if rule.source == WHOLE_MOD && rule.target == WHOLE_MOD => {
                Deployment::GameFolder
            }
            Some(rules) => Deployment::Custom(rules.iter().map(RuleForm::from_rule).collect()),
        }
    }

    /// The rules to save. No custom rules is the same as modloader, as in
    /// the library file.
    pub fn to_files(&self) -> Option<Vec<FileRule>> {
        match self {
            Deployment::Modloader => None,
            Deployment::GameFolder => Some(vec![FileRule {
                source: WHOLE_MOD.into(),
                target: WHOLE_MOD.into(),
            }]),
            Deployment::Custom(rules) if rules.is_empty() => None,
            Deployment::Custom(rules) => Some(rules.iter().map(RuleForm::to_rule).collect()),
        }
    }
}

impl RuleForm {
    /// A new rule, with the item still to be chosen, placed in the game
    /// folder.
    pub fn new() -> Self {
        RuleForm {
            part: Part::Item,
            source: String::new(),
            place: Place::GameFolder,
        }
    }

    /// Reads a rule from the library file.
    pub fn from_rule(rule: &FileRule) -> Self {
        let source = rule.source.trim_end_matches('/');
        let (part, source) = match source {
            "." | "" => (Part::WholeMod, ""),
            _ if rule.source.ends_with('/') => (Part::Contents, source),
            _ => (Part::Item, source),
        };
        let place = match rule.target.strip_suffix('/') {
            Some("." | "") => Place::GameFolder,
            Some(folder) => Place::Inside(folder.into()),
            None => Place::At(rule.target.clone()),
        };
        RuleForm {
            part,
            source: source.into(),
            place,
        }
    }

    /// The path of the item or folder in the mod that the rule places, or
    /// `None` for everything in the mod or when none is chosen yet.
    pub fn item(&self) -> Option<&str> {
        let source = clean_path(&self.source);
        (self.part != Part::WholeMod && !source.is_empty()).then_some(source)
    }

    /// What is missing before the rule can be saved, in words for the
    /// player. `None` when it is complete.
    pub fn problem(&self) -> Option<&'static str> {
        if self.part != Part::WholeMod && clean_path(&self.source).is_empty() {
            return Some(
                "Choose the file or folder in the mod to place, or choose \u{201c}everything in the mod\u{201d}.",
            );
        }
        match &self.place {
            Place::Inside(folder) if clean_path(folder).is_empty() => Some(
                "Type the game folder to put it in, or choose \u{201c}in the game folder\u{201d}.",
            ),
            Place::At(path) if clean_path(path).is_empty() => {
                Some("Type the path in the game to put it at.")
            }
            _ => None,
        }
    }

    /// The rule as the library file writes it. Only meaningful when
    /// [`RuleForm::problem`] is `None`.
    pub fn to_rule(&self) -> FileRule {
        let source = clean_path(&self.source);
        let source = match self.part {
            Part::WholeMod => WHOLE_MOD.to_string(),
            Part::Contents => format!("{source}/"),
            Part::Item => source.to_string(),
        };
        let target = match &self.place {
            Place::GameFolder => WHOLE_MOD.to_string(),
            Place::Inside(folder) => format!("{}/", clean_path(folder)),
            Place::At(path) => path.trim().to_string(),
        };
        FileRule { source, target }
    }

    /// The rule in a few words, for the library list.
    pub fn describe(&self) -> String {
        let what = match self.part {
            Part::WholeMod => "everything in the mod".to_string(),
            Part::Contents => format!("what's inside {}", self.source),
            Part::Item => self.source.clone(),
        };
        let place = match &self.place {
            Place::GameFolder => "the game folder".to_string(),
            Place::Inside(folder) => format!("the game's {folder} folder"),
            Place::At(path) => format!("{path} in the game"),
        };
        match self.place {
            Place::At(_) => format!("{what} as {place}"),
            _ => format!("{what} into {place}"),
        }
    }
}

impl Default for RuleForm {
    fn default() -> Self {
        Self::new()
    }
}

/// A typed path without stray spaces or trailing slashes.
fn clean_path(path: &str) -> &str {
    path.trim().trim_end_matches('/')
}

/// Where a mod's files go, in a few words, for the library list.
pub fn describe(files: Option<&[FileRule]>, mod_name: &str) -> Vec<String> {
    match Deployment::from_files(files) {
        Deployment::Modloader => vec![format!("modloader/{mod_name}")],
        Deployment::GameFolder => vec!["everything into the game folder".into()],
        Deployment::Custom(rules) => rules.iter().map(RuleForm::describe).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(source: &str, target: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: target.into(),
        }
    }

    fn form(source: &str, part: Part, place: Place) -> RuleForm {
        RuleForm {
            part,
            source: source.into(),
            place,
        }
    }

    #[test]
    fn no_rules_or_an_empty_list_mean_modloader() {
        assert_eq!(Deployment::from_files(None), Deployment::Modloader);
        assert_eq!(Deployment::from_files(Some(&[])), Deployment::Modloader);
        assert_eq!(Deployment::Modloader.to_files(), None);
        assert_eq!(Deployment::Custom(vec![]).to_files(), None);
    }

    #[test]
    fn the_whole_mod_into_the_game_folder_is_one_rule() {
        let files = [rule("./", "./")];
        assert_eq!(Deployment::from_files(Some(&files)), Deployment::GameFolder);
        assert_eq!(Deployment::GameFolder.to_files(), Some(files.to_vec()));
    }

    #[test]
    fn every_kind_of_rule_reads_as_plain_choices() {
        let cases = [
            (
                rule("cleo", "./"),
                form("cleo", Part::Item, Place::GameFolder),
            ),
            (
                rule("data/", "data/"),
                form("data", Part::Contents, Place::Inside("data".into())),
            ),
            (
                rule("file.txt", "cleo/"),
                form("file.txt", Part::Item, Place::Inside("cleo".into())),
            ),
            (
                rule("a.cs", "cleo/b.cs"),
                form("a.cs", Part::Item, Place::At("cleo/b.cs".into())),
            ),
            (
                rule("dir/", "./"),
                form("dir", Part::Contents, Place::GameFolder),
            ),
            (
                rule("./", "x/"),
                form("", Part::WholeMod, Place::Inside("x".into())),
            ),
        ];
        for (rule, expected) in cases {
            assert_eq!(RuleForm::from_rule(&rule), expected, "{rule:?}");
            assert_eq!(expected.to_rule(), rule, "round trip of {rule:?}");
        }
    }

    #[test]
    fn custom_rules_round_trip_through_the_library_file() {
        let files = vec![rule("data/", "data/"), rule("new-mod.asi", "new-mod.asi")];
        let deployment = Deployment::from_files(Some(&files));
        assert_eq!(deployment.to_files(), Some(files));
    }

    #[test]
    fn typed_paths_lose_stray_spaces_and_slashes() {
        let typed = form(" data/ ", Part::Contents, Place::Inside(" data// ".into()));
        assert_eq!(typed.to_rule(), rule("data/", "data/"));
        let exact = form("a.cs", Part::Item, Place::At(" cleo/b.cs ".into()));
        assert_eq!(exact.to_rule(), rule("a.cs", "cleo/b.cs"));
    }

    #[test]
    fn a_new_rule_is_incomplete_until_its_item_is_chosen() {
        let new = RuleForm::new();
        assert!(new.problem().unwrap().contains("Choose the file or folder"));
        let spaces = form(" / ", Part::Contents, Place::GameFolder);
        assert!(spaces.problem().is_some(), "only spaces and slashes");
        assert_eq!(form("cleo", Part::Item, Place::GameFolder).problem(), None);
    }

    #[test]
    fn everything_in_the_mod_needs_no_item() {
        // The typed path is kept, but not used.
        let whole = form("leftover", Part::WholeMod, Place::Inside("x".into()));
        assert_eq!(whole.problem(), None);
        assert_eq!(whole.to_rule(), rule("./", "x/"));
    }

    #[test]
    fn a_game_folder_or_path_must_be_typed_when_asked_for() {
        let inside = form("a.cs", Part::Item, Place::Inside(" / ".into()));
        assert!(
            inside
                .problem()
                .unwrap()
                .contains("game folder to put it in")
        );
        let at = form("a.cs", Part::Item, Place::At(" ".into()));
        assert!(at.problem().unwrap().contains("path in the game"));
    }

    #[test]
    fn the_item_a_rule_places_is_its_cleaned_path() {
        assert_eq!(
            form(" data/ ", Part::Contents, Place::GameFolder).item(),
            Some("data")
        );
        assert_eq!(
            form("a.cs", Part::Item, Place::GameFolder).item(),
            Some("a.cs")
        );
        assert_eq!(form("x", Part::WholeMod, Place::GameFolder).item(), None);
        assert_eq!(RuleForm::new().item(), None);
    }

    #[test]
    fn a_dot_source_reads_as_the_whole_mod() {
        assert_eq!(
            RuleForm::from_rule(&rule(".", "x")),
            form("", Part::WholeMod, Place::At("x".into()))
        );
    }

    #[test]
    fn rules_are_described_in_plain_words() {
        assert_eq!(describe(None, "Ragdoll"), ["modloader/Ragdoll"]);
        assert_eq!(
            describe(Some(&[rule("./", "./")]), "CLEO"),
            ["everything into the game folder"]
        );
        assert_eq!(
            describe(
                Some(&[
                    rule("data/", "data/"),
                    rule("cleo", "./"),
                    rule("a.cs", "cleo/b.cs")
                ]),
                "M"
            ),
            [
                "what's inside data into the game's data folder",
                "cleo into the game folder",
                "a.cs as cleo/b.cs in the game",
            ]
        );
    }
}
