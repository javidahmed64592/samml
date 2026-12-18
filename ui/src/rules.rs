//! A mod's deploy rules in plain terms, so the player never sees the
//! rsync-style trailing-slash convention the library file uses.
//!
//! A mod goes to modloader (no rules), straight into the game folder (one
//! rule, `./` to `./`), or wherever its custom rules say. Each custom rule
//! is a choice of what to place (an item, or what is inside a folder) and
//! where (the game folder, inside a folder of the game, or at an exact
//! path). Converting both ways is lossless, so editing a hand-written rule
//! and saving it unchanged writes the same rule back.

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
    /// The item's path inside the mod folder, without a trailing slash
    /// (`""` for the mod folder itself).
    pub source: String,
    /// True to place what is inside the folder rather than the folder.
    pub contents: bool,
    /// Where it goes.
    pub place: Place,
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
    /// A new rule placing `source` in the game folder.
    pub fn new(source: String) -> Self {
        RuleForm {
            source,
            contents: false,
            place: Place::GameFolder,
        }
    }

    /// Reads a rule from the library file.
    pub fn from_rule(rule: &FileRule) -> Self {
        let contents = rule.source.ends_with('/');
        let source = rule.source.trim_end_matches('/');
        let source = if source == "." { "" } else { source };
        let place = match rule.target.strip_suffix('/') {
            Some("." | "") => Place::GameFolder,
            Some(folder) => Place::Inside(folder.into()),
            None => Place::At(rule.target.clone()),
        };
        RuleForm {
            source: source.into(),
            contents,
            place,
        }
    }

    /// The rule as the library file writes it.
    pub fn to_rule(&self) -> FileRule {
        let source = self.source.trim().trim_end_matches('/');
        let source = match (source, self.contents) {
            ("", _) => WHOLE_MOD.to_string(),
            (source, true) => format!("{source}/"),
            (source, false) => source.to_string(),
        };
        let target = match &self.place {
            Place::GameFolder => WHOLE_MOD.to_string(),
            Place::Inside(folder) => format!("{}/", folder.trim().trim_end_matches('/')),
            Place::At(path) => path.trim().to_string(),
        };
        FileRule { source, target }
    }

    /// The rule in a few words, for the library list.
    pub fn describe(&self) -> String {
        let what = match (self.source.as_str(), self.contents) {
            ("", _) => "everything in the mod".to_string(),
            (source, true) => format!("what's inside {source}"),
            (source, false) => source.to_string(),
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

    fn form(source: &str, contents: bool, place: Place) -> RuleForm {
        RuleForm {
            source: source.into(),
            contents,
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
            (rule("cleo", "./"), form("cleo", false, Place::GameFolder)),
            (
                rule("data/", "data/"),
                form("data", true, Place::Inside("data".into())),
            ),
            (
                rule("file.txt", "cleo/"),
                form("file.txt", false, Place::Inside("cleo".into())),
            ),
            (
                rule("a.cs", "cleo/b.cs"),
                form("a.cs", false, Place::At("cleo/b.cs".into())),
            ),
            (rule("dir/", "./"), form("dir", true, Place::GameFolder)),
            (rule("./", "x/"), form("", true, Place::Inside("x".into()))),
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
        let typed = form(" data/ ", true, Place::Inside(" data// ".into()));
        assert_eq!(typed.to_rule(), rule("data/", "data/"));
        let exact = form("a.cs", false, Place::At(" cleo/b.cs ".into()));
        assert_eq!(exact.to_rule(), rule("a.cs", "cleo/b.cs"));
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
