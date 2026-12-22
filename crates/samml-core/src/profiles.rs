//! Profiles on disk: `PROFILES_DIR/<slug>.json`, one file per profile.
//!
//! Owns reading, listing, creating, saving, renaming, duplicating and
//! deleting profile files. The slug (the file stem) is the stable handle and
//! never changes when a profile is renamed. Names are unique ignoring case,
//! so the player can always tell profiles apart; slugs are made unique
//! separately, since different names can share a slug ("Same" and
//! "Same!"). Editing the mods inside a profile is not done here; that is
//! `profile_mods` (load, edit, then `save_profile`).
//!
//! Each profile also has a folder, `PROFILES_DIR/<slug>/`, for the files
//! it keeps from playing and its game saves (see `kept` and `saves`, which
//! fill and read it). It is copied with the profile and deleted with it.

use crate::slug;
use anyhow::{Context, Result, bail};
use samml_manifest::{Profile, ProfileInfo};
use std::fs;
use std::path::{Path, PathBuf};

const PROFILE_EXTENSION: &str = "json";

// --- Slugs ---------------------------------------------------------------

/// Picks a slug based on `base_slug` that no existing profile file or
/// folder uses, so a new profile never takes over files another one kept.
fn unique_slug(profiles_dir: &Path, base_slug: &str) -> String {
    slug::unique(base_slug, |candidate| {
        slug_path(profiles_dir, candidate).is_file()
            || fs::symlink_metadata(profiles_dir.join(candidate)).is_ok()
    })
}

/// Rejects anything that could name a file outside `profiles_dir`. Slugs
/// come from the UI, so they are never trusted.
fn validate_slug(slug: &str) -> Result<()> {
    if slug.is_empty() || slug.starts_with('.') || slug.contains(['/', '\\', '\0']) {
        bail!("invalid profile slug “{slug}”");
    }
    Ok(())
}

fn slug_path(profiles_dir: &Path, slug: &str) -> PathBuf {
    profiles_dir.join(format!("{slug}.{PROFILE_EXTENSION}"))
}

/// Path of an existing or future profile file, for a validated slug.
pub fn profile_path(profiles_dir: &Path, slug: &str) -> Result<PathBuf> {
    validate_slug(slug)?;
    Ok(slug_path(profiles_dir, slug))
}

/// The folder of the files a profile keeps from playing, for a validated
/// slug. It may not exist yet.
pub fn kept_dir(profiles_dir: &Path, slug: &str) -> Result<PathBuf> {
    validate_slug(slug)?;
    Ok(profiles_dir.join(slug))
}

/// Copies the folder `from` to `to`, which must not exist, without
/// following links (a link inside is refused).
fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to).with_context(|| format!("creating {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry.with_context(|| format!("reading {}", from.display()))?;
        let (source, dest) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_folder(&source, &dest)?;
        } else if kind.is_file() {
            fs::copy(&source, &dest)
                .with_context(|| format!("copying {} to {}", source.display(), dest.display()))?;
        } else {
            bail!("{} isn't a file or folder", source.display());
        }
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("profile name can't be empty");
    }
    Ok(name.to_string())
}

/// Refuses `name` if a profile other than `except` already has it,
/// ignoring case.
fn check_name_free(profiles_dir: &Path, name: &str, except: Option<&str>) -> Result<()> {
    let taken = load_all(profiles_dir)?.into_iter().any(|(slug, p)| {
        Some(slug.as_str()) != except && p.name.to_lowercase() == name.to_lowercase()
    });
    if taken {
        bail!("there's already a profile called “{name}”: choose another name");
    }
    Ok(())
}

// --- Reading -------------------------------------------------------------

/// Reads a profile file.
pub fn load_profile(path: &Path) -> Result<Profile> {
    let text =
        fs::read_to_string(path).with_context(|| format!("reading profile {}", path.display()))?;
    let profile: Profile = serde_json::from_str(&text)
        .with_context(|| format!("parsing profile {}", path.display()))?;
    Ok(profile)
}

/// Looks up a profile by its on-disk slug (the app's stable handle),
/// e.g. `find_profile_by_slug(dir, "default_profile")` reads
/// `dir/default_profile.json`.
pub fn find_profile_by_slug(profiles_dir: &Path, slug: &str) -> Result<Option<Profile>> {
    let path = profile_path(profiles_dir, slug)?;
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(load_profile(&path)?))
}

/// Like `find_profile_by_slug`, but a missing profile is an error.
fn require_profile(profiles_dir: &Path, slug: &str) -> Result<Profile> {
    find_profile_by_slug(profiles_dir, slug)?
        .with_context(|| format!("profile “{slug}” not found in {}", profiles_dir.display()))
}

/// Every profile in `profiles_dir` with its slug, sorted by name. A missing
/// directory has no profiles.
pub fn load_all(profiles_dir: &Path) -> Result<Vec<(String, Profile)>> {
    let mut profiles = Vec::new();
    if !profiles_dir.is_dir() {
        return Ok(profiles);
    }
    for entry in fs::read_dir(profiles_dir)
        .with_context(|| format!("reading profiles directory {}", profiles_dir.display()))?
    {
        let entry = entry.with_context(|| {
            format!(
                "reading entry in profiles directory {}",
                profiles_dir.display()
            )
        })?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some(PROFILE_EXTENSION) {
            let slug = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            profiles.push((slug, load_profile(&path)?));
        }
    }
    profiles.sort_by_cached_key(|(slug, p)| (p.name.to_lowercase(), slug.clone()));
    Ok(profiles)
}

/// Lists every profile in `profiles_dir`, sorted by name. Reads each file to
/// get its canonical `name` - cheap at the scale of a handful of profile
/// files, and the only way to show accurate names without assuming the
/// filename matches them.
pub fn list_profiles(profiles_dir: &Path) -> Result<Vec<ProfileInfo>> {
    Ok(load_all(profiles_dir)?
        .into_iter()
        .map(|(slug, profile)| info(slug, &profile))
        .collect())
}

/// The list entry of `profile`, whose file is `<slug>.json`: its name, and
/// how many mods it lists and has on.
pub fn info(slug: String, profile: &Profile) -> ProfileInfo {
    ProfileInfo {
        slug,
        name: profile.name.clone(),
        mods: profile.mods.len(),
        active: profile.mods.iter().filter(|m| m.active).count(),
    }
}

// --- Writing -------------------------------------------------------------

/// Writes `profile` to `<slug>.json` atomically (temp file in the same
/// directory, then rename) so a crash never leaves a half-written profile.
/// Creates the profile if it does not exist yet.
pub fn save_profile(profiles_dir: &Path, slug: &str, profile: &Profile) -> Result<()> {
    let path = profile_path(profiles_dir, slug)?;
    fs::create_dir_all(profiles_dir)
        .with_context(|| format!("creating {}", profiles_dir.display()))?;
    let tmp = profiles_dir.join(format!(".{slug}.{PROFILE_EXTENSION}.tmp"));
    fs::write(&tmp, serde_json::to_string_pretty(profile)?)
        .with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("saving {}", path.display()))
}

/// Writes `profile` under a fresh slug derived from `name`.
fn save_as_new(profiles_dir: &Path, name: &str, profile: &Profile) -> Result<(String, PathBuf)> {
    let slug = unique_slug(profiles_dir, &slug::slugify(name));
    save_profile(profiles_dir, &slug, profile)?;
    let path = slug_path(profiles_dir, &slug);
    Ok((slug, path))
}

/// Creates a new, empty profile named `name`, returning its slug (the
/// handle to pass to deploy/launch/run) and the path it was written to.
pub fn create_profile(profiles_dir: &Path, name: &str) -> Result<(String, PathBuf)> {
    let name = validate_name(name)?;
    check_name_free(profiles_dir, &name, None)?;
    let profile = Profile {
        name: name.clone(),
        mods: Vec::new(),
    };
    save_as_new(profiles_dir, &name, &profile)
}

/// Changes a profile's display name. The slug (and so the file) is unchanged.
pub fn rename_profile(profiles_dir: &Path, slug: &str, new_name: &str) -> Result<()> {
    let name = validate_name(new_name)?;
    let mut profile = require_profile(profiles_dir, slug)?;
    check_name_free(profiles_dir, &name, Some(slug))?;
    profile.name = name;
    save_profile(profiles_dir, slug, &profile)
}

/// Copies a profile's mod list and the files it keeps under a new name,
/// returning the new slug and path. Mod folders in staging are shared, not
/// copied. If the kept files cannot be copied, no new profile is made.
pub fn duplicate_profile(
    profiles_dir: &Path,
    slug: &str,
    new_name: &str,
) -> Result<(String, PathBuf)> {
    let name = validate_name(new_name)?;
    let mut profile = require_profile(profiles_dir, slug)?;
    check_name_free(profiles_dir, &name, None)?;
    let original = std::mem::replace(&mut profile.name, name.clone());
    let kept = kept_dir(profiles_dir, slug)?;
    let new_slug = unique_slug(profiles_dir, &slug::slugify(&name));
    if kept.is_dir() {
        let new_kept = profiles_dir.join(&new_slug);
        if let Err(err) = copy_folder(&kept, &new_kept) {
            let _ = fs::remove_dir_all(&new_kept);
            return Err(err.context(format!(
                "copying the files \u{201c}{original}\u{201d} keeps from playing"
            )));
        }
    }
    save_profile(profiles_dir, &new_slug, &profile)?;
    let path = slug_path(profiles_dir, &new_slug);
    Ok((new_slug, path))
}

/// Deletes the profile file and the files it keeps from playing; staged
/// mod files are untouched. Callers that know about deployment must refuse
/// to delete the deployed profile (its files are still in the game).
pub fn delete_profile(profiles_dir: &Path, slug: &str) -> Result<()> {
    let path = profile_path(profiles_dir, slug)?;
    if !path.is_file() {
        bail!("profile “{slug}” not found in {}", profiles_dir.display());
    }
    fs::remove_file(&path).with_context(|| format!("deleting {}", path.display()))?;
    let kept = kept_dir(profiles_dir, slug)?;
    if fs::symlink_metadata(&kept).is_ok() {
        fs::remove_dir_all(&kept).with_context(|| format!("deleting {}", kept.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_manifest::ProfileMod;
    use tempfile::TempDir;

    fn repo_path(relative: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(relative)
    }

    fn a_mod(id: &str) -> ProfileMod {
        ProfileMod {
            id: id.into(),
            active: true,
        }
    }

    // --- fixtures in tests/profiles ---

    #[test]
    fn loads_profile() {
        let profile = load_profile(&repo_path("tests/profiles/test_profile.json")).unwrap();
        assert_eq!(profile.name, "Test Profile");
        assert_eq!(profile.mods.len(), 4);
    }

    #[test]
    fn load_profile_reports_missing_file() {
        let err = load_profile(&repo_path("tests/does_not_exist.json")).unwrap_err();
        assert!(err.to_string().contains("reading profile"));
    }

    #[test]
    fn lists_profiles() {
        let profiles = list_profiles(&repo_path("tests/profiles")).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].slug, "test_profile");
        assert_eq!(profiles[0].name, "Test Profile");
        assert_eq!((profiles[0].mods, profiles[0].active), (4, 4));
    }

    #[test]
    fn a_listed_profile_counts_its_mods_and_the_ones_on() {
        let dir = TempDir::new().unwrap();
        let (slug, _) = create_profile(dir.path(), "Some Off").unwrap();
        let off = ProfileMod {
            active: false,
            ..a_mod("ragdoll-0004")
        };
        let profile = Profile {
            name: "Some Off".into(),
            mods: vec![a_mod("cleo-0001"), off, a_mod("modloader-0002")],
        };
        save_profile(dir.path(), &slug, &profile).unwrap();

        let listed = list_profiles(dir.path()).unwrap();

        assert_eq!((listed[0].mods, listed[0].active), (3, 2));
        assert_eq!(listed[0], info(slug, &profile));
    }

    #[test]
    fn lists_no_profiles_for_missing_dir() {
        let profiles = list_profiles(&repo_path("tests/no_such_dir")).unwrap();
        assert!(profiles.is_empty());
    }

    #[test]
    fn finds_profile_by_slug() {
        let profile = find_profile_by_slug(&repo_path("tests/profiles"), "test_profile")
            .unwrap()
            .expect("test_profile should exist");
        assert_eq!(profile.name, "Test Profile");
    }

    #[test]
    fn find_profile_by_slug_returns_none_for_unknown_slug() {
        let profile =
            find_profile_by_slug(&repo_path("tests/profiles"), "no_such_profile").unwrap();
        assert!(profile.is_none());
    }

    // --- slugs ---

    #[test]
    fn unique_slug_appends_number() {
        let unique = unique_slug(&repo_path("tests/profiles"), "test_profile");
        assert_eq!(unique, "test_profile_2");
    }

    #[test]
    fn unique_slug_returns_base_if_available() {
        let unique = unique_slug(&repo_path("tests/profiles"), "new_profile");
        assert_eq!(unique, "new_profile");
    }

    #[test]
    fn rejects_slugs_that_could_escape_the_profiles_dir() {
        let dir = TempDir::new().unwrap();
        for bad in ["", "..", ".hidden", "a/b", "../x", "a\\b"] {
            assert!(profile_path(dir.path(), bad).is_err(), "{bad:?}");
            assert!(find_profile_by_slug(dir.path(), bad).is_err(), "{bad:?}");
            assert!(delete_profile(dir.path(), bad).is_err(), "{bad:?}");
        }
    }

    // --- writing (temp dir) ---

    #[test]
    fn creates_an_empty_profile() {
        let dir = TempDir::new().unwrap();
        let profiles_dir = dir.path().join("profiles");

        let (slug, path) = create_profile(&profiles_dir, "  My Profile ").unwrap();

        assert_eq!(slug, "my_profile");
        assert_eq!(path, profiles_dir.join("my_profile.json"));
        let profile = load_profile(&path).unwrap();
        assert_eq!(profile.name, "My Profile");
        assert!(profile.mods.is_empty());
    }

    #[test]
    fn create_gives_names_with_the_same_slug_distinct_slugs() {
        let dir = TempDir::new().unwrap();
        let (a, _) = create_profile(dir.path(), "Same").unwrap();
        let (b, _) = create_profile(dir.path(), "Same!").unwrap();
        assert_eq!((a.as_str(), b.as_str()), ("same", "same_2"));
    }

    #[test]
    fn names_are_unique_ignoring_case() {
        let dir = TempDir::new().unwrap();
        let (vanilla, _) = create_profile(dir.path(), "Vanilla Plus").unwrap();
        let (other, _) = create_profile(dir.path(), "Other").unwrap();

        let refused = [
            create_profile(dir.path(), "vanilla plus").map(|_| ()),
            rename_profile(dir.path(), &other, " VANILLA PLUS "),
            duplicate_profile(dir.path(), &other, "Vanilla plus").map(|_| ()),
            duplicate_profile(dir.path(), &vanilla, "Vanilla Plus").map(|_| ()),
        ];

        for result in refused {
            let err = result.unwrap_err().to_string();
            assert!(err.contains("already a profile called"), "{err}");
        }
        let names: Vec<_> = list_profiles(dir.path())
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Other", "Vanilla Plus"], "nothing changed");
    }

    #[test]
    fn a_profile_can_be_renamed_to_its_own_name_in_other_case() {
        let dir = TempDir::new().unwrap();
        let (slug, _) = create_profile(dir.path(), "vanilla plus").unwrap();

        rename_profile(dir.path(), &slug, "Vanilla Plus").unwrap();

        let profile = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        assert_eq!(profile.name, "Vanilla Plus");
    }

    #[test]
    fn rejects_blank_names() {
        let dir = TempDir::new().unwrap();
        assert!(create_profile(dir.path(), "   ").is_err());
        let (slug, _) = create_profile(dir.path(), "Real").unwrap();
        assert!(rename_profile(dir.path(), &slug, "").is_err());
        assert!(duplicate_profile(dir.path(), &slug, " ").is_err());
    }

    #[test]
    fn save_round_trips_and_leaves_no_temp_file() {
        let dir = TempDir::new().unwrap();
        let (slug, _) = create_profile(dir.path(), "P").unwrap();
        let mut profile = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        profile.mods = vec![a_mod("One"), a_mod("Two")];

        save_profile(dir.path(), &slug, &profile).unwrap();

        let loaded = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        let names: Vec<_> = loaded.mods.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(names, ["One", "Two"]);
        let files: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 1, "only the profile file remains");
    }

    #[test]
    fn rename_changes_the_name_but_not_the_slug() {
        let dir = TempDir::new().unwrap();
        let (slug, _) = create_profile(dir.path(), "Old").unwrap();
        let mut profile = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        profile.mods = vec![a_mod("Keep")];
        save_profile(dir.path(), &slug, &profile).unwrap();

        rename_profile(dir.path(), &slug, "New Name").unwrap();

        let loaded = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        assert_eq!(loaded.name, "New Name");
        assert_eq!(loaded.mods.len(), 1, "mods are kept");
        assert_eq!(list_profiles(dir.path()).unwrap().len(), 1);
    }

    #[test]
    fn rename_unknown_profile_is_an_error() {
        let dir = TempDir::new().unwrap();
        let err = rename_profile(dir.path(), "ghost", "X").unwrap_err();
        assert!(err.to_string().contains("not found"));
    }

    #[test]
    fn duplicate_copies_mods_under_a_new_slug() {
        let dir = TempDir::new().unwrap();
        let (slug, _) = create_profile(dir.path(), "Original").unwrap();
        let mut profile = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        profile.mods = vec![a_mod("One")];
        save_profile(dir.path(), &slug, &profile).unwrap();

        let (copy_slug, _) = duplicate_profile(dir.path(), &slug, "Copy").unwrap();

        assert_eq!(copy_slug, "copy");
        let copy = find_profile_by_slug(dir.path(), &copy_slug)
            .unwrap()
            .unwrap();
        assert_eq!(copy.name, "Copy");
        assert_eq!(copy.mods.len(), 1);
        let original = find_profile_by_slug(dir.path(), &slug).unwrap().unwrap();
        assert_eq!(original.name, "Original", "source is untouched");
    }

    #[test]
    fn delete_removes_only_that_profile() {
        let dir = TempDir::new().unwrap();
        let (a, _) = create_profile(dir.path(), "A").unwrap();
        let (b, _) = create_profile(dir.path(), "B").unwrap();

        delete_profile(dir.path(), &a).unwrap();

        assert!(find_profile_by_slug(dir.path(), &a).unwrap().is_none());
        assert!(find_profile_by_slug(dir.path(), &b).unwrap().is_some());
        assert!(delete_profile(dir.path(), &a).is_err(), "already gone");
    }

    #[test]
    fn a_profiles_kept_files_are_copied_with_it_and_deleted_with_it() {
        let dir = TempDir::new().unwrap();
        let (slug, _) = create_profile(dir.path(), "Original").unwrap();
        let kept = kept_dir(dir.path(), &slug)
            .unwrap()
            .join("game/cleo/cleo_saves");
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join("cs0.sav"), "save").unwrap();
        fs::create_dir_all(kept.join("empty")).unwrap();

        let (copy, _) = duplicate_profile(dir.path(), &slug, "Copy").unwrap();

        let copied = kept_dir(dir.path(), &copy)
            .unwrap()
            .join("game/cleo/cleo_saves");
        assert_eq!(fs::read_to_string(copied.join("cs0.sav")).unwrap(), "save");
        assert!(copied.join("empty").is_dir());
        delete_profile(dir.path(), &slug).unwrap();
        assert!(!kept_dir(dir.path(), &slug).unwrap().exists());
        assert!(copied.join("cs0.sav").is_file(), "the copy keeps its own");
    }

    #[test]
    fn a_new_profile_never_takes_over_a_leftover_folder() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("vanilla/game")).unwrap();

        let (slug, _) = create_profile(dir.path(), "Vanilla").unwrap();

        assert_ne!(slug, "vanilla");
    }

    #[test]
    fn lists_profiles_sorted_by_name() {
        let dir = TempDir::new().unwrap();
        for name in ["zebra", "Apple", "mango"] {
            create_profile(dir.path(), name).unwrap();
        }
        let names: Vec<_> = list_profiles(dir.path())
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Apple", "mango", "zebra"]);
    }
}
