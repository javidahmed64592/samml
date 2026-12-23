//! What deploying a profile would do, worked out without changing anything:
//! every mod's links, the conflicts between mods, and whether the game
//! directory already matches.
//!
//! Joins `resolve` (names and problems), `links` (which symlinks each mod
//! needs, with folders expanded into one link per file), `kept` (where the
//! profile's kept files go back, some in place of links) and `receipt` (what is
//! deployed now; `repair` says when it cannot be trusted). Read-only: the
//! UI shows the plan, and `deploy` then does it.

use crate::links::{self, LinkPair, ModFiles};
use crate::receipt::{self, Receipt};
use crate::{kept, library, profiles, repair, resolve, saves};
use anyhow::Result;
use samml_manifest::{
    AppConfig, DeployDrift, DeployMod, DeployPlan, DeployState, KeptPlan, PlanConflict,
    PlannedLink, PlannedMod, Profile, ProfileModView,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

fn relative(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// True if a file or folder that deploy did not create is at `rel`.
/// Anything reached through one of the deployed links is not: it is in
/// staging, and that link is removed before deploying. Nor is a kept file
/// or anything else made while the deployed profile was in.
fn replaces_game_file(game_dir: &Path, rel: &str, receipt: Option<&Receipt>) -> bool {
    let Ok(meta) = fs::symlink_metadata(game_dir.join(rel)) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return false;
    }
    let Some(receipt) = receipt else {
        return true;
    };
    if let Some(game_files) = &receipt.game_files {
        // What was there before the current deploy is the game's own;
        // anything else is ours or was made while playing.
        return game_files.contains(rel);
    }
    let ours = receipt.created_dirs.iter().any(|d| d == rel);
    let through_our_link = Path::new(rel)
        .ancestors()
        .skip(1)
        .any(|a| receipt.links.iter().any(|l| Path::new(l) == a));
    !(ours || through_our_link)
}

/// One profile entry's links (absolute paths), or the reason it has none.
/// `places` are where its rules put it, before folders are expanded into
/// one link per file.
struct Draft {
    places: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    links: Vec<LinkPair>,
    problem: Option<String>,
}

impl Draft {
    fn problem(problem: String) -> Self {
        Draft {
            places: Vec::new(),
            folders: Vec::new(),
            links: Vec::new(),
            problem: Some(problem),
        }
    }
}

fn draft_mod(view: &ProfileModView, rules: Option<&DeployMod>, app: &AppConfig) -> Draft {
    if let Some(problem) = &view.problem {
        return Draft::problem(problem.clone());
    }
    let Some(m) = rules else {
        return Draft::problem(library::DELETED.to_string());
    };
    match links::mod_links(m, &app.staging_dir(), &app.game_dir) {
        Ok(links) => Draft {
            places: links.iter().map(|(link, _)| link.clone()).collect(),
            folders: Vec::new(),
            links,
            problem: None,
        },
        Err(err) => Draft::problem(format!("{err:#}")),
    }
}

/// Mods without file rules (`needs_modloader`, one flag per entry) need
/// `modloader/` to exist by the time they are linked. Mirrors the check
/// `deploy` makes, so the plan can report it before anything is touched.
fn check_modloader_order(
    views: &[ProfileModView],
    drafts: &mut [Draft],
    needs_modloader: &[bool],
    app: &AppConfig,
    receipt: Option<&Receipt>,
) {
    let mut available = links::modloader_in_game(&app.game_dir, receipt);
    for ((view, draft), needs) in views.iter().zip(drafts.iter_mut()).zip(needs_modloader) {
        if !view.active || draft.problem.is_some() {
            continue;
        }
        if *needs && !available {
            *draft = Draft::problem(links::MODLOADER_MISSING.to_string());
            continue;
        }
        if draft
            .links
            .iter()
            .any(|(link, _)| links::touches_modloader(&app.game_dir, link))
        {
            available = true;
        }
    }
}

/// Expands folders into one link per file, as deploy does (see
/// `links::expand`), across the active mods without problems. A mod whose
/// files cannot be placed gets the reason as its problem, and the rest are
/// expanded without it. Inactive mods are expanded on their own, for the
/// "deploys to" column.
fn expand(
    views: &[ProfileModView],
    drafts: &mut [Draft],
    app: &AppConfig,
    receipt: Option<&Receipt>,
) {
    for (view, draft) in views.iter().zip(drafts.iter_mut()) {
        if view.active || draft.problem.is_some() {
            continue;
        }
        match links::expand(&app.game_dir, receipt, vec![draft.links.clone()]) {
            Ok(mut expanded) => draft.links = expanded.remove(0).links,
            Err((_, err)) => *draft = Draft::problem(format!("{err:#}")),
        }
    }
    let mut deployable: Vec<usize> = (0..drafts.len())
        .filter(|&i| views[i].active && drafts[i].problem.is_none())
        .collect();
    loop {
        let groups = deployable
            .iter()
            .map(|&i| drafts[i].links.clone())
            .collect();
        match links::expand(&app.game_dir, receipt, groups) {
            Ok(expanded) => {
                for (&i, files) in deployable.iter().zip(expanded) {
                    drafts[i].folders = files.folders;
                    drafts[i].links = files.links;
                }
                return;
            }
            Err((k, err)) => {
                let i = deployable.remove(k);
                drafts[i] = Draft::problem(format!("{err:#}"));
            }
        }
    }
}

/// The links as the plan shows them. `kept_copies` are the paths (relative
/// to GAME_DIR) where the profile's own kept copy goes instead, if the mod
/// is deployed.
fn describe_links(
    pairs: Vec<LinkPair>,
    app: &AppConfig,
    receipt: Option<&Receipt>,
    kept_copies: Option<&HashSet<PathBuf>>,
) -> Vec<PlannedLink> {
    pairs
        .into_iter()
        .map(|(link, target)| {
            let path = relative(&app.game_dir, &link);
            PlannedLink {
                replaces_game_file: replaces_game_file(&app.game_dir, &path, receipt),
                kept_copy: kept_copies.is_some_and(|k| k.contains(Path::new(&path))),
                path,
                source: relative(&app.staging_dir(), &target),
            }
        })
        .collect()
}

fn find_conflicts(mods: &[PlannedMod]) -> Vec<PlanConflict> {
    let mut writers: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for m in mods.iter().filter(|m| m.active) {
        for link in &m.links {
            writers
                .entry(&link.path)
                .or_default()
                .push(m.name.clone().unwrap_or_else(|| m.id.clone()));
        }
    }
    writers
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(path, mods)| PlanConflict {
            path: path.to_string(),
            mods,
        })
        .collect()
}

fn points_at(game_dir: &Path, rel: &str, expected: &Path) -> bool {
    fs::read_link(game_dir.join(rel)).is_ok_and(|actual| actual == expected)
}

/// Compares what is deployed (the receipt and the links on disk) with the
/// links the profile's active mods need.
fn deploy_state(
    app: &AppConfig,
    profile_slug: &str,
    mods: &[PlannedMod],
    receipt: Option<&Receipt>,
) -> DeployState {
    let Some(receipt) = receipt else {
        return DeployState::NotDeployed;
    };
    if receipt.profile.as_deref() != Some(profile_slug) {
        return DeployState::OtherProfile {
            slug: receipt.profile.clone(),
        };
    }

    let deployed: HashSet<&str> = receipt.links.iter().map(String::as_str).collect();
    let mut wanted: HashMap<&str, PathBuf> = HashMap::new();
    let mut order = Vec::new();
    let links = mods
        .iter()
        .filter(|m| m.active)
        .flat_map(|m| &m.links)
        .filter(|link| !link.kept_copy);
    for link in links {
        if wanted
            .insert(&link.path, app.staging_dir().join(&link.source))
            .is_none()
        {
            order.push(link.path.as_str());
        }
    }

    let mut drift = DeployDrift::default();
    for path in order {
        if !deployed.contains(path) {
            drift.missing.push(path.to_string());
        } else if !points_at(&app.game_dir, path, &wanted[path]) {
            drift.changed.push(path.to_string());
        }
    }
    drift.stale = receipt
        .links
        .iter()
        .filter(|l| !wanted.contains_key(l.as_str()))
        .cloned()
        .collect();

    if drift == DeployDrift::default() {
        DeployState::UpToDate
    } else {
        DeployState::OutOfDate(drift)
    }
}

/// What deploying `profile` (whose slug is `profile_slug`) would do.
pub fn plan_deploy(app: &AppConfig, profile_slug: &str, profile: &Profile) -> Result<DeployPlan> {
    let views = resolve::describe_profile(&app.staging_dir(), profile)?;
    let library = library::load_library(&app.staging_dir())?;
    let repair_reason = repair::needs_repair(app);
    let receipt = match repair_reason {
        Some(_) => None,
        None => receipt::read(&app.game_dir)?,
    };

    let mut drafts: Vec<Draft> = views
        .iter()
        .map(|view| {
            let rules = library.mods.get(&view.id).map(|s| DeployMod {
                name: s.name.clone(),
                files: s.files.clone(),
            });
            draft_mod(view, rules.as_ref(), app)
        })
        .collect();
    let needs_modloader: Vec<bool> = views
        .iter()
        .map(|v| library.mods.get(&v.id).is_some_and(|s| s.files.is_none()))
        .collect();
    check_modloader_order(&views, &mut drafts, &needs_modloader, app, receipt.as_ref());
    expand(&views, &mut drafts, app, receipt.as_ref());

    let deployed_files: Vec<ModFiles> = views
        .iter()
        .zip(&drafts)
        .filter(|(view, draft)| view.active && draft.problem.is_none())
        .map(|(_, draft)| ModFiles {
            folders: draft.folders.clone(),
            links: draft.links.clone(),
        })
        .collect();
    let profile_dir = profiles::kept_dir(&app.profiles_dir(), profile_slug)?;
    let kept = kept::read(&profile_dir)?;
    let placement = kept::placement(&app.game_dir, &kept, &deployed_files, receipt.as_ref());

    let mods: Vec<PlannedMod> = views
        .into_iter()
        .zip(drafts)
        .map(|(view, draft)| PlannedMod {
            id: view.id,
            name: view.name,
            active: view.active,
            deploys_to: draft
                .places
                .iter()
                .map(|place| relative(&app.game_dir, place))
                .collect(),
            links: describe_links(
                draft.links,
                app,
                receipt.as_ref(),
                view.active.then_some(&placement.replaced_links),
            ),
            problem: draft.problem,
        })
        .collect();
    let conflicts = find_conflicts(&mods);
    let state = match repair_reason {
        Some(reason) => DeployState::NeedsRepair { reason },
        None => deploy_state(app, profile_slug, &mods, receipt.as_ref()),
    };
    let can_deploy = !matches!(state, DeployState::NeedsRepair { .. })
        && mods
            .iter()
            .filter(|m| m.active)
            .all(|m| m.problem.is_none());
    Ok(DeployPlan {
        mods,
        conflicts,
        state,
        can_deploy,
        kept: KeptPlan {
            files: kept.files.len(),
            saves_not_swapped: saves::folder(app).err(),
            cannot_place: placement.cannot,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{deploy, profile_mods};
    use samml_manifest::{FileRule, KeptProblem, ProfileMod};
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Env {
        _root: TempDir,
        app: AppConfig,
        profile: Profile,
    }

    fn rule(source: &str, target: &str) -> FileRule {
        FileRule {
            source: source.into(),
            target: target.into(),
        }
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let app = AppConfig {
                game_dir: root.path().join("game"),
                samml_dir: root.path().join("samml"),
                steam_app_id: None,
            };
            fs::create_dir_all(&app.game_dir).unwrap();
            Env {
                _root: root,
                app,
                profile: Profile {
                    name: "P".into(),
                    mods: Vec::new(),
                },
            }
        }

        /// Adds a mod to the library (with the given files, each holding
        /// its own path as contents) and to the profile. Returns its id.
        fn add(&mut self, name: &str, files: &[&str], rules: Option<Vec<FileRule>>) -> String {
            let (id, dir) =
                library::add_finished_mod(&self.app.staging_dir(), name, rules).unwrap();
            for f in files {
                let path = dir.join(f);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, f).unwrap();
            }
            profile_mods::add_mod(&mut self.profile, &id).unwrap();
            id
        }

        /// A Modloader mod whose rules create `modloader/`, as in real use.
        fn add_modloader(&mut self) -> String {
            self.add(
                "Modloader",
                &["modloader/.data/x", "modloader.asi"],
                Some(vec![
                    rule("modloader", "modloader"),
                    rule("modloader.asi", "modloader.asi"),
                ]),
            )
        }

        fn plan(&self) -> DeployPlan {
            plan_deploy(&self.app, "p", &self.profile).unwrap()
        }

        fn deploy(&self) {
            let mods = resolve::resolve_profile(&self.app.staging_dir(), &self.profile).unwrap();
            deploy::deploy(&self.app, "p", &mods).unwrap();
        }

        fn write_game(&self, rel: &str, contents: &str) {
            let path = self.app.game_dir.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
    }

    fn link_paths(m: &PlannedMod) -> Vec<&str> {
        m.links.iter().map(|l| l.path.as_str()).collect()
    }

    // --- links ---

    #[test]
    fn plans_each_mods_links_in_profile_order() {
        let mut env = Env::new();
        env.add_modloader();
        env.add("Cool Cars", &["car.dff"], None);
        env.add(
            "Ruled",
            &["a.txt", "dir/b.txt"],
            Some(vec![rule("a.txt", "x/"), rule("dir/", "merged/")]),
        );

        let plan = env.plan();

        assert!(plan.can_deploy);
        // folders are expanded into one link per file, as deploy does, but
        // "deploys to" keeps the places the rules name
        assert_eq!(
            link_paths(&plan.mods[0]),
            ["modloader/.data/x", "modloader.asi"]
        );
        assert_eq!(plan.mods[0].deploys_to, ["modloader", "modloader.asi"]);
        assert_eq!(plan.mods[0].links[0].source, "Modloader/modloader/.data/x");
        assert_eq!(link_paths(&plan.mods[1]), ["modloader/Cool Cars/car.dff"]);
        assert_eq!(plan.mods[1].deploys_to, ["modloader/Cool Cars"]);
        assert_eq!(plan.mods[1].links[0].source, "Cool Cars/car.dff");
        assert_eq!(link_paths(&plan.mods[2]), ["x/a.txt", "merged/b.txt"]);
        assert_eq!(plan.mods[2].links[1].source, "Ruled/dir/b.txt");
        assert!(plan.conflicts.is_empty());
    }

    #[test]
    fn the_plan_matches_what_deploy_really_links() {
        let mut env = Env::new();
        env.add_modloader();
        env.add("Cool Cars", &["car.dff"], None);
        env.add(
            "Ruled",
            &["a.txt", "dir/b.txt", "dir/c.txt"],
            Some(vec![rule("a.txt", "x/"), rule("dir/", "merged/")]),
        );
        let plan = env.plan();

        env.deploy();

        let mut planned: Vec<_> = plan
            .mods
            .iter()
            .flat_map(|m| m.links.iter().map(|l| l.path.clone()))
            .collect();
        let mut deployed = receipt::read(&env.app.game_dir).unwrap().unwrap().links;
        planned.sort();
        deployed.sort();
        assert_eq!(planned, deployed);
    }

    #[test]
    fn inactive_mods_are_planned_but_do_not_count() {
        let mut env = Env::new();
        env.add_modloader();
        let off = env.add("Off", &["f.txt"], Some(vec![rule("f.txt", "f.txt")]));
        env.add("Other", &["f.txt"], Some(vec![rule("f.txt", "f.txt")]));
        profile_mods::set_mod_active(&mut env.profile, &off, false).unwrap();

        let plan = env.plan();

        assert!(!plan.mods[1].active);
        assert_eq!(link_paths(&plan.mods[1]), ["f.txt"], "still shown");
        assert!(plan.conflicts.is_empty(), "but not a conflict");
    }

    #[test]
    fn links_that_replace_game_files_are_flagged() {
        let mut env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.add(
            "M",
            &["stock.dat", "new.dat"],
            Some(vec![
                rule("stock.dat", "data/stock.dat"),
                rule("new.dat", "data/new.dat"),
            ]),
        );

        let plan = env.plan();

        let flags: Vec<_> = plan.mods[0]
            .links
            .iter()
            .map(|l| l.replaces_game_file)
            .collect();
        assert_eq!(flags, [true, false]);
    }

    #[test]
    fn our_own_links_and_directories_are_not_stock_files() {
        let mut env = Env::new();
        env.add("M", &["a.txt"], Some(vec![rule("a.txt", "new_dir/a.txt")]));
        env.deploy();

        let plan = env.plan();

        assert!(!plan.mods[0].links[0].replaces_game_file);
    }

    // --- modloader ordering ---

    #[test]
    fn default_mods_need_modloader_earlier_in_the_profile() {
        let mut env = Env::new();
        env.add("Early", &["f"], None);
        env.add_modloader();
        env.add("Late", &["f"], None);

        let plan = env.plan();

        let problem = plan.mods[0].problem.as_ref().unwrap();
        assert_eq!(problem, links::MODLOADER_MISSING);
        assert!(plan.mods[0].links.is_empty());
        assert!(plan.mods[2].problem.is_none());
        assert!(!plan.can_deploy);
    }

    #[test]
    fn a_rule_placing_files_in_modloader_also_creates_it() {
        let mut env = Env::new();
        env.add(
            "Ragdoll",
            &["CLEO/script.cs"],
            Some(vec![rule("CLEO/", "modloader/Ragdoll/")]),
        );
        env.add("After", &["f"], None);

        assert!(env.plan().can_deploy);
        env.deploy();
    }

    #[test]
    fn a_modloader_left_by_an_earlier_deploy_does_not_count() {
        let mut env = Env::new();
        env.add_modloader();
        env.add("Cool Cars", &["f"], None);
        env.deploy();
        // reorder so the mod comes first: the old deployment is removed
        // before deploying, so modloader/ will not be there for it
        let second = env.profile.mods[1].id.clone();
        profile_mods::move_mod(&mut env.profile, &second, 0).unwrap();

        let plan = env.plan();

        assert!(plan.mods[0].problem.is_some());
        assert!(env.app.game_dir.join("modloader").exists());
    }

    #[test]
    fn a_modloader_folder_that_was_already_in_the_game_counts() {
        let mut env = Env::new();
        fs::create_dir(env.app.game_dir.join("modloader")).unwrap();
        env.add("Cool Cars", &["f"], None);

        assert!(env.plan().can_deploy);
    }

    #[test]
    fn a_modloader_spelled_in_another_case_counts() {
        let mut env = Env::new();
        env.add(
            "Modloader",
            &["ModLoader/.data/x"],
            Some(vec![rule("ModLoader", "ModLoader")]),
        );
        env.add("Cool Cars", &["f"], None);

        let plan = env.plan();

        assert!(plan.can_deploy);
        assert_eq!(link_paths(&plan.mods[1]), ["ModLoader/Cool Cars/f"]);
    }

    // --- spelling ---

    #[test]
    fn paths_take_the_game_folders_spelling_ignoring_case() {
        let mut env = Env::new();
        env.write_game("data/stock.dat", "original");
        env.add(
            "A",
            &["Stock.dat"],
            Some(vec![rule("Stock.dat", "DATA/STOCK.DAT")]),
        );
        env.add("B", &["stock.dat"], Some(vec![rule("stock.dat", "Data/")]));

        let plan = env.plan();

        assert_eq!(link_paths(&plan.mods[0]), ["data/stock.dat"]);
        assert_eq!(link_paths(&plan.mods[1]), ["data/stock.dat"]);
        assert!(plan.mods[0].links[0].replaces_game_file);
        assert_eq!(
            plan.conflicts,
            [PlanConflict {
                path: "data/stock.dat".into(),
                mods: vec!["A".into(), "B".into()],
            }]
        );
    }

    #[test]
    fn the_plan_spells_paths_as_the_next_deploy_will() {
        let mut env = Env::new();
        let upper = env.add("Upper", &["CLEO/a.cs"], Some(vec![rule("CLEO", "./")]));
        env.add("Lower", &["cleo/b.cs"], Some(vec![rule("cleo", "./")]));
        assert_eq!(link_paths(&env.plan().mods[1]), ["CLEO/b.cs"]);
        env.deploy();
        assert_eq!(env.plan().state, DeployState::UpToDate);

        // The deployed CLEO/ is the last deploy's, not the game's: with
        // Lower first, the next deploy spells it cleo/.
        profile_mods::move_mod(&mut env.profile, &upper, 1).unwrap();
        let plan = env.plan();
        assert_eq!(link_paths(&plan.mods[0]), ["cleo/b.cs"]);
        assert_eq!(link_paths(&plan.mods[1]), ["cleo/a.cs"]);
        assert!(matches!(plan.state, DeployState::OutOfDate(_)));
        env.deploy();
        assert_eq!(env.plan().state, DeployState::UpToDate);
    }

    // --- kept files ---

    #[test]
    fn a_kept_copy_goes_in_place_of_the_link_and_is_up_to_date_once_deployed() {
        let mut env = Env::new();
        env.add("M", &["x.ini", "y.ini"], Some(vec![rule("./", "./")]));
        let kept = env.app.profiles_dir().join("p/game");
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join("x.ini"), "mine").unwrap();

        let plan = env.plan();

        let copies: Vec<_> = plan.mods[0].links.iter().map(|l| l.kept_copy).collect();
        assert_eq!(copies, [true, false]);
        assert_eq!(plan.kept.files, 1);
        env.deploy();
        let plan = env.plan();
        assert_eq!(plan.state, DeployState::UpToDate);
        assert!(
            !plan.mods[0].links[0].replaces_game_file,
            "the kept copy in the game is the profile's, not the game's"
        );
        assert_eq!(
            fs::read_to_string(env.app.game_dir.join("x.ini")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn kept_files_that_cannot_go_back_are_in_the_plan_but_do_not_block() {
        let mut env = Env::new();
        env.add("M", &["dir/f"], Some(vec![rule("dir", "./")]));
        let kept = env.app.profiles_dir().join("p/game");
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join("dir"), "a file once").unwrap();

        let plan = env.plan();

        assert_eq!(
            plan.kept.cannot_place,
            [KeptProblem {
                path: "dir".into(),
                reason: "a mod puts a folder there".into(),
            }]
        );
        assert!(plan.can_deploy);
    }

    // --- conflicts ---

    #[test]
    fn two_mods_writing_the_same_path_are_a_conflict() {
        let mut env = Env::new();
        env.add("First", &["x.dat"], Some(vec![rule("x.dat", "data/x.dat")]));
        env.add(
            "Second",
            &["y.dat"],
            Some(vec![rule("y.dat", "data/x.dat")]),
        );
        env.add("Third", &["z.dat"], Some(vec![rule("z.dat", "data/z.dat")]));

        let plan = env.plan();

        assert_eq!(
            plan.conflicts,
            [PlanConflict {
                path: "data/x.dat".into(),
                mods: vec!["First".into(), "Second".into()],
            }]
        );
        assert!(plan.can_deploy, "conflicts warn, they don't block");
    }

    #[test]
    fn mods_deploying_the_same_folder_conflict_only_on_the_files_both_have() {
        let mut env = Env::new();
        let both = |name: &str, own: &'static str| {
            (
                name.to_string(),
                [own, "cleo/both.ini"],
                Some(vec![rule("cleo", "./")]),
            )
        };
        for (name, files, rules) in [both("A", "cleo/a.cs"), both("B", "cleo/b.cs")] {
            env.add(&name, &files, rules);
        }

        let plan = env.plan();

        assert_eq!(
            plan.conflicts,
            [PlanConflict {
                path: "cleo/both.ini".into(),
                mods: vec!["A".into(), "B".into()],
            }]
        );
    }

    #[test]
    fn placing_files_inside_another_mods_folder_link_is_not_a_conflict() {
        let mut env = Env::new();
        env.add_modloader();
        env.add(
            "Ragdoll",
            &["CLEO/s.cs"],
            Some(vec![rule("CLEO/", "modloader/Ragdoll/")]),
        );
        env.add("Cars", &["f"], None);

        assert!(env.plan().conflicts.is_empty());
    }

    #[test]
    fn replacing_a_file_inside_another_mods_folder_is_a_conflict() {
        let mut env = Env::new();
        env.add_modloader();
        env.add("Tweak", &["x"], Some(vec![rule("x", "modloader/.data/x")]));

        let plan = env.plan();

        assert_eq!(
            plan.conflicts,
            [PlanConflict {
                path: "modloader/.data/x".into(),
                mods: vec!["Modloader".into(), "Tweak".into()],
            }]
        );
        assert!(!plan.mods[1].links[0].replaces_game_file);
    }

    #[test]
    fn a_link_inside_a_linked_file_is_a_problem_for_the_inner_mod() {
        let mut env = Env::new();
        env.add("A", &["file"], Some(vec![rule("file", "thing")]));
        env.add("B", &["inner"], Some(vec![rule("inner", "thing/inner")]));
        env.add("C", &["c"], Some(vec![rule("c", "c")]));

        let plan = env.plan();

        let problems: Vec<_> = plan.mods.iter().map(|m| m.problem.is_some()).collect();
        assert_eq!(problems, [false, true, false]);
        assert!(plan.mods[1].links.is_empty());
        assert!(!plan.can_deploy);
    }

    #[test]
    fn items_reached_through_a_folder_link_of_an_older_deploy_are_not_stock_files() {
        let mut env = Env::new();
        env.add_modloader();
        // older versions linked whole folders
        fs::create_dir_all(&env.app.game_dir).unwrap();
        symlink(
            env.app.staging_dir().join("Modloader/modloader"),
            env.app.game_dir.join("modloader"),
        )
        .unwrap();
        let old = Receipt {
            profile: Some("p".into()),
            links: vec!["modloader".into()],
            ..Receipt::default()
        };
        receipt::write(&env.app.game_dir, &old).unwrap();
        env.add("Cars", &["f"], None);

        let plan = env.plan();

        assert!(plan.mods[0].links.iter().all(|l| !l.replaces_game_file));
        let DeployState::OutOfDate(drift) = plan.state else {
            panic!("a folder link is drift now");
        };
        assert_eq!(drift.stale, ["modloader"]);
    }

    // --- problems ---

    #[test]
    fn broken_mods_get_a_problem_and_the_rest_are_still_planned() {
        let mut env = Env::new();
        env.add_modloader();
        let bad = env.add("BadRule", &["a"], None);
        // a hand-edited library can hold rules the app would have refused
        let mut lib = library::load_library(&env.app.staging_dir()).unwrap();
        lib.mods.get_mut(&bad).unwrap().files = Some(vec![rule("a", "../../evil")]);
        fs::write(
            env.app.staging_dir().join(library::LIBRARY_FILE),
            serde_json::to_string(&lib).unwrap(),
        )
        .unwrap();
        env.add("NoSource", &["a"], Some(vec![rule("missing.txt", "x")]));
        let gone = env.add("Gone", &["a"], None);
        fs::remove_dir_all(env.app.staging_dir().join("Gone")).unwrap();
        profile_mods::add_mod(&mut env.profile, "unknown-0000").unwrap();
        env.add("Fine", &["a"], None);

        let plan = env.plan();

        let problems: Vec<_> = plan.mods.iter().map(|m| m.problem.is_some()).collect();
        assert_eq!(problems, [false, true, true, true, true, false]);
        assert!(
            plan.mods[1]
                .problem
                .as_ref()
                .unwrap()
                .contains("invalid file rules")
        );
        assert!(
            plan.mods[2]
                .problem
                .as_ref()
                .unwrap()
                .contains("source doesn't exist")
        );
        assert_eq!(plan.mods[3].id, gone);
        assert!(
            plan.mods[4]
                .problem
                .as_ref()
                .unwrap()
                .contains("no longer in the library")
        );
        assert!(!plan.can_deploy);
    }

    #[test]
    fn problems_in_inactive_mods_do_not_block_deploying() {
        let mut env = Env::new();
        env.add_modloader();
        env.profile.mods.push(ProfileMod {
            id: "unknown-0000".into(),
            active: false,
        });

        let plan = env.plan();

        assert!(plan.mods[1].problem.is_some());
        assert!(plan.can_deploy);
    }

    // --- deployed state ---

    #[test]
    fn state_follows_the_deployment_lifecycle() {
        let mut env = Env::new();
        env.add_modloader();
        env.add("Cool Cars", &["f"], None);
        assert_eq!(env.plan().state, DeployState::NotDeployed);

        env.deploy();
        assert_eq!(env.plan().state, DeployState::UpToDate);

        let other = plan_deploy(&env.app, "other", &env.profile).unwrap();
        assert_eq!(
            other.state,
            DeployState::OtherProfile {
                slug: Some("p".into())
            }
        );

        deploy::clean(&env.app).unwrap();
        assert_eq!(env.plan().state, DeployState::NotDeployed);
    }

    #[test]
    fn renaming_a_mod_makes_the_deployment_out_of_date() {
        let mut env = Env::new();
        env.add_modloader();
        let id = env.add("Old Name", &["f"], None);
        env.deploy();

        library::rename_mod(&env.app.staging_dir(), &id, "New Name").unwrap();
        let plan = env.plan();

        assert_eq!(
            plan.state,
            DeployState::OutOfDate(DeployDrift {
                missing: vec!["modloader/New Name/f".into()],
                stale: vec!["modloader/Old Name/f".into()],
                changed: vec![],
            })
        );
        env.deploy();
        assert_eq!(env.plan().state, DeployState::UpToDate);
        assert!(env.app.game_dir.join("modloader/New Name/f").is_symlink());
    }

    #[test]
    fn adding_removing_and_re_ruling_mods_are_all_drift() {
        let mut env = Env::new();
        env.add_modloader();
        let a = env.add("A", &["a.txt"], Some(vec![rule("a.txt", "a.txt")]));
        env.deploy();

        env.add("B", &["b"], None);
        let DeployState::OutOfDate(drift) = env.plan().state else {
            panic!("adding a mod should be drift");
        };
        assert_eq!(drift.missing, ["modloader/B/b"]);
        assert!(drift.stale.is_empty());

        fs::write(env.app.staging_dir().join("B/new"), "new").unwrap();
        let DeployState::OutOfDate(drift) = env.plan().state else {
            panic!("a file added to a deployed mod's folder should be drift");
        };
        assert_eq!(drift.missing, ["modloader/B/b", "modloader/B/new"]);

        env.deploy();
        library::set_mod_files(
            &env.app.staging_dir(),
            &a,
            Some(vec![rule("a.txt", "moved.txt")]),
        )
        .unwrap();
        let DeployState::OutOfDate(drift) = env.plan().state else {
            panic!("changed rules should be drift");
        };
        assert_eq!(
            (drift.missing, drift.stale),
            (vec!["moved.txt".into()], vec!["a.txt".into()])
        );

        env.deploy();
        profile_mods::set_mod_active(&mut env.profile, &a, false).unwrap();
        let DeployState::OutOfDate(drift) = env.plan().state else {
            panic!("deactivating a mod should be drift");
        };
        assert_eq!(drift.stale, ["moved.txt"]);
    }

    #[test]
    fn a_game_folder_that_needs_repair_is_reported_and_blocks_deploying() {
        let mut env = Env::new();
        env.add("M", &["a.txt"], Some(vec![rule("a.txt", "a.txt")]));
        env.deploy();
        fs::write(env.app.game_dir.join(receipt::RECEIPT_FILE), "{").unwrap();

        let plan = env.plan();

        assert!(matches!(plan.state, DeployState::NeedsRepair { .. }));
        assert!(!plan.can_deploy);
        assert!(
            plan.mods[0].problem.is_none(),
            "the mods themselves are fine"
        );

        repair::repair(&env.app).unwrap();
        let plan = env.plan();
        assert_eq!(plan.state, DeployState::NotDeployed);
        assert!(plan.can_deploy);
    }

    #[test]
    fn a_link_pointing_somewhere_else_is_reported_as_changed() {
        let mut env = Env::new();
        env.add("M", &["a.txt"], Some(vec![rule("a.txt", "a.txt")]));
        env.deploy();
        let link = env.app.game_dir.join("a.txt");
        fs::remove_file(&link).unwrap();
        symlink(env.app.staging_dir().join("M"), &link).unwrap();

        let DeployState::OutOfDate(drift) = env.plan().state else {
            panic!("a redirected link should be drift");
        };

        assert_eq!(drift.changed, ["a.txt"]);
    }

    #[test]
    fn planning_changes_nothing() {
        let mut env = Env::new();
        env.add_modloader();
        env.add("Cool Cars", &["f"], None);

        env.plan();

        assert_eq!(fs::read_dir(&env.app.game_dir).unwrap().count(), 0);
    }
}
