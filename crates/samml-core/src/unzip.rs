//! Unpacking zips safely: the checks and the writing that unpacking a setup
//! (`setup_zip`) and a downloaded mod share, and unpacking a mod's zip,
//! `.7z` or `.rar` so it can be imported like a folder. Zips are read with
//! the `zip` crate; `.7z` and `.rar` through `archives`, with the same
//! checks.
//!
//! An entry is only ever written inside the folder it is unpacked into: one
//! with an absolute path or `..` is refused (as `paths` refuses such paths
//! from the player), and so is a link. Each file
//! keeps its permissions (always readable and writable by the player) and,
//! if the zip says, when it was last changed.
//!
//! A mod's archive is unpacked into a folder of its own in
//! `SAMML_DIR/.samml_unzipped`, named after the archive, and imported from
//! there like any other folder (see `import`). If everything in the zip is
//! in one folder, as most mods are packed, that folder is what is imported.
//! The `__MACOSX` folder that macOS adds to zips is left out. The whole
//! zip is checked before anything is written, and a zip that fails to
//! unpack leaves nothing behind. What was unpacked is removed with
//! `discard` once it has been imported or is no longer wanted, and
//! `clear` removes whatever is left when the app starts. The folder is
//! hidden and outside STAGING_DIR, so it is never taken for a mod or put in
//! a setup zip.

use crate::{archives, paths, slug};
use anyhow::{Context, Result, bail};
use samml_manifest::ImportProgress;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::read::ZipFile;
use zip::{ExtraField, ZipArchive};

/// The hidden folder in the SAMML folder that mods' zips are unpacked into.
pub const AREA: &str = ".samml_unzipped";

/// The folder of file details that macOS adds to the zips it makes.
const MAC_DETAILS: &str = "__MACOSX";

// --- Any zip -----------------------------------------------------------------

/// Opens the zip at `path` for reading.
pub fn open(path: &Path) -> Result<ZipArchive<BufReader<File>>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    ZipArchive::new(BufReader::new(file))
        .with_context(|| format!("{} isn't a zip that can be read", path.display()))
}

/// Where the entry goes, relative to the folder it is unpacked into.
/// Refuses an entry whose name is absolute or has `..` in it, even where
/// that would still lead inside the folder.
pub fn entry_path<R: Read>(entry: &ZipFile<'_, R>) -> Result<PathBuf> {
    let name = entry.name()?;
    // Zips made on Windows may separate folders with `\`.
    let relative = paths::validate_relative(&name.replace('\\', "/")).is_ok();
    match entry.enclosed_name() {
        Some(path) if relative => Ok(path),
        _ => bail!("“{name}” in the zip would be put outside the folder"),
    }
}

/// Unpacks every entry of `archive` that `keep` accepts (given its path
/// inside the zip) into `into`, which must exist, reporting each file to
/// `progress`. Refuses entries that would go outside `into`, and links.
pub fn unpack_entries<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    into: &Path,
    keep: impl Fn(&Path) -> bool,
    mut progress: impl FnMut(&ImportProgress),
) -> Result<()> {
    let mut done = ImportProgress {
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
    };
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let kept = entry.enclosed_name().is_some_and(|path| keep(&path));
        if kept && !entry.is_dir() {
            done.files_total += 1;
            done.bytes_total += entry.size();
        }
    }
    progress(&done);

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let relative = entry_path(&entry)?;
        if !keep(&relative) {
            continue;
        }
        if entry.is_symlink() {
            bail!(
                "“{}” in the zip is a link, which SAMML doesn't unpack",
                entry.name()?
            );
        }
        let out = into.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let mut file = File::create(&out).with_context(|| format!("creating {}", out.display()))?;
        io::copy(&mut entry, &mut file)
            .with_context(|| format!("unpacking {}", relative.display()))?;
        if let Some(modified) = modified_time(&entry) {
            file.set_modified(modified)
                .with_context(|| format!("dating {}", out.display()))?;
        }
        if let Some(mode) = entry.unix_mode() {
            // The player must always be able to read, change and delete
            // their own files.
            let mode = (mode & 0o777) | 0o600;
            fs::set_permissions(&out, fs::Permissions::from_mode(mode))
                .with_context(|| format!("setting the permissions of {}", out.display()))?;
        }
        done.files_done += 1;
        done.bytes_done += entry.size();
        progress(&done);
    }
    Ok(())
}

/// When the entry's file was last changed, if the zip says.
fn modified_time<R: Read>(entry: &ZipFile<'_, R>) -> Option<SystemTime> {
    entry.extra_data_fields().find_map(|field| match field {
        ExtraField::ExtendedTimestamp(stamp) => stamp
            .mod_time()
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs.into())),
        _ => None,
    })
}

// --- A mod's zip -------------------------------------------------------------

/// True if `path` is named like a zip.
fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

/// True if `path` is named like an archive a mod is unpacked from (a zip,
/// `.7z` or `.rar`), rather than imported as a file.
pub fn is_mod_archive(path: &Path) -> bool {
    is_zip(path) || archives::is_archive(path)
}

/// The folder that the SAMML folder `samml_dir` unpacks mods' zips into.
pub fn area(samml_dir: &Path) -> PathBuf {
    samml_dir.join(AREA)
}

/// True for what macOS adds to a zip, which is no part of the mod.
fn is_mac_details(path: &Path) -> bool {
    path.components().next() == Some(Component::Normal(MAC_DETAILS.as_ref()))
}

/// Checks every entry of a mod's zip before anything is unpacked.
fn check_mod_entries<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Result<()> {
    let mut holds_something = false;
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let path = entry_path(&entry)?;
        if is_mac_details(&path) {
            continue;
        }
        if entry.is_symlink() {
            bail!(
                "“{}” in the zip is a link: symbolic links aren't supported",
                entry.name()?
            );
        }
        holds_something = true;
    }
    if !holds_something {
        bail!("the zip is empty");
    }
    Ok(())
}

/// A new, empty folder of its own in `area`.
fn new_work_folder(area: &Path) -> Result<PathBuf> {
    fs::create_dir_all(area).with_context(|| format!("creating {}", area.display()))?;
    loop {
        let name: String = (0..4).map(|_| slug::random_suffix()).collect();
        let work = area.join(name);
        match fs::create_dir(&work) {
            Ok(()) => return Ok(work),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("creating {}", work.display()));
            }
        }
    }
}

/// The folder to import from `unpacked`: the one folder it holds, if it
/// holds nothing else, or else `unpacked` itself.
fn mod_folder(unpacked: &Path) -> Result<PathBuf> {
    let entries = fs::read_dir(unpacked)
        .with_context(|| format!("reading {}", unpacked.display()))?
        .collect::<io::Result<Vec<_>>>()
        .with_context(|| format!("reading {}", unpacked.display()))?;
    if let [only] = entries.as_slice()
        && only.file_type()?.is_dir()
    {
        return Ok(only.path());
    }
    Ok(unpacked.to_path_buf())
}

/// Unpacks the mod's archive at `from` (a zip, `.7z` or `.rar`, by its
/// name) into a new folder in the SAMML folder's [`area`], reporting each
/// file to `progress`, and returns the folder to import the mod from (see
/// the module's description). All or nothing: if anything is wrong with
/// the archive, nothing is left. Errors are worded to follow the archive's
/// name, which the player was shown.
pub fn unpack_mod(
    samml_dir: &Path,
    from: &Path,
    progress: impl FnMut(&ImportProgress),
) -> Result<PathBuf> {
    let keep = |path: &Path| !is_mac_details(path);
    let mut zip = if is_zip(from) {
        let file = File::open(from).with_context(|| format!("opening {}", from.display()))?;
        let mut archive =
            ZipArchive::new(BufReader::new(file)).context("it isn't a zip that can be read")?;
        check_mod_entries(&mut archive)?;
        Some(archive)
    } else {
        archives::check(from, keep)?;
        None
    };
    let name = from
        .file_stem()
        .filter(|stem| !stem.is_empty())
        .unwrap_or("mod".as_ref());
    let work = new_work_folder(&area(samml_dir))?;
    let folder = work.join(name);
    let result = fs::create_dir(&folder)
        .with_context(|| format!("creating {}", folder.display()))
        .and_then(|()| match &mut zip {
            Some(archive) => unpack_entries(archive, &folder, keep, progress),
            None => archives::unpack(from, &folder, keep, progress),
        })
        .and_then(|()| mod_folder(&folder));
    if result.is_err() {
        let _ = fs::remove_dir_all(&work);
    }
    result
}

/// Removes everything unpacked with `source`, if it is a folder that
/// [`unpack_mod`] returned. Anything else is left alone.
pub fn discard(samml_dir: &Path, source: &Path) -> Result<()> {
    let area = area(samml_dir);
    let Ok(relative) = source.strip_prefix(&area) else {
        return Ok(());
    };
    let mut parts = relative.components();
    let Some(Component::Normal(work)) = parts.next() else {
        return Ok(());
    };
    if !parts.all(|part| matches!(part, Component::Normal(_))) {
        return Ok(());
    }
    let work = area.join(work);
    if work.is_dir() {
        fs::remove_dir_all(&work).with_context(|| format!("removing {}", work.display()))?;
    }
    Ok(())
}

/// Removes everything mods' zips were unpacked to, for when no import can
/// be using it (as the app starts).
pub fn clear(samml_dir: &Path) -> Result<()> {
    let area = area(samml_dir);
    if area.exists() {
        fs::remove_dir_all(&area).with_context(|| format!("removing {}", area.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    struct Env {
        root: TempDir,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            fs::create_dir_all(root.path().join("samml")).unwrap();
            fs::create_dir_all(root.path().join("downloads")).unwrap();
            Env { root }
        }

        fn samml(&self) -> PathBuf {
            self.root.path().join("samml")
        }

        /// Writes `downloads/<name>` with `entries` (name, contents; a name
        /// ending in `/` is a folder).
        fn zip(&self, name: &str, entries: &[(&str, &str)]) -> PathBuf {
            let path = self.root.path().join("downloads").join(name);
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            let options = SimpleFileOptions::default().unix_permissions(0o644);
            for (name, contents) in entries {
                if name.ends_with('/') {
                    zip.add_directory(*name, options).unwrap();
                } else {
                    zip.start_file(*name, options).unwrap();
                    zip.write_all(contents.as_bytes()).unwrap();
                }
            }
            zip.finish().unwrap();
            path
        }

        /// Copies the archive fixture `fixture` to `downloads/<name>`.
        fn archive(&self, fixture: &str, name: &str) -> PathBuf {
            let path = self.root.path().join("downloads").join(name);
            let from = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/archives")
                .join(fixture);
            fs::copy(from, &path).unwrap();
            path
        }

        fn unpack(&self, zip: &Path) -> Result<PathBuf> {
            unpack_mod(&self.samml(), zip, |_| {})
        }

        /// What is in the area, as paths relative to each work folder.
        fn area_files(&self) -> Vec<String> {
            let mut found = Vec::new();
            let area = area(&self.samml());
            if area.exists() {
                for work in fs::read_dir(&area).unwrap() {
                    let work = work.unwrap().path();
                    walk(&work, &work, &mut found);
                }
            }
            found.sort();
            found
        }
    }

    fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().display().to_string();
            if path.is_dir() {
                found.push(format!("{relative}/"));
                walk(root, &path, found);
            } else {
                found.push(relative);
            }
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn only_names_ending_in_zip_are_zips() {
        for (name, zip) in [
            ("mod.zip", true),
            ("MOD.ZIP", true),
            ("mod.Zip", true),
            ("mod.7z", false),
            ("zip", false),
            ("mod.zip.txt", false),
        ] {
            assert_eq!(is_zip(Path::new(name)), zip, "{name}");
        }
    }

    #[test]
    fn mods_unpack_from_zips_7zs_and_rars() {
        for (name, archive) in [
            ("mod.zip", true),
            ("mod.7z", true),
            ("MOD.RAR", true),
            ("mod.tar", false),
            ("mod.asi", false),
        ] {
            assert_eq!(is_mod_archive(Path::new(name)), archive, "{name}");
        }
    }

    #[test]
    fn a_7z_or_rar_unpacks_as_a_zip_does() {
        for kind in ["7z", "rar"] {
            let env = Env::new();
            let one = env.archive(&format!("folder.{kind}"), &format!("night_sky_v2.{kind}"));
            let folder = env.unpack(&one).unwrap();
            assert_eq!(
                folder.file_name().unwrap(),
                "Night Sky",
                "{kind}: its one folder"
            );
            assert!(folder.starts_with(area(&env.samml())));
            assert_eq!(read(&folder.join("nightsky.asi")), "asi\n");
            assert_eq!(read(&folder.join("stars/stars.png")), "png\n");
            assert!(one.is_file(), "the archive is left as it was");

            let loose = env.archive(&format!("loose.{kind}"), &format!("Letters.{kind}"));
            let folder = env.unpack(&loose).unwrap();
            assert_eq!(
                folder.file_name().unwrap(),
                "Letters",
                "{kind}: named after it"
            );
            assert_eq!(read(&folder.join("a.txt")), "a\n");
        }
    }

    #[test]
    fn a_7z_that_cannot_be_unpacked_leaves_nothing() {
        let env = Env::new();
        for (fixture, expected) in [
            ("link.7z", "is a link"),
            ("escape.7z", "would be put outside the folder"),
            ("empty.7z", "the archive is empty"),
            // Only fails once a file is being written.
            ("password.7z", "it has a password"),
        ] {
            let archive = env.archive(fixture, fixture);
            let err = env.unpack(&archive).unwrap_err();
            assert!(format!("{err:#}").contains(expected), "{fixture}: {err:#}");
        }
        assert_eq!(env.area_files(), Vec::<String>::new());
    }

    #[test]
    fn a_zip_with_one_top_folder_gives_that_folder() {
        let env = Env::new();
        let zip = env.zip(
            "skygfx_v3.zip",
            &[
                ("SkyGfx/", ""),
                ("SkyGfx/skygfx.asi", "asi"),
                ("SkyGfx/data/skygfx.ini", "ini"),
            ],
        );

        let folder = env.unpack(&zip).unwrap();

        assert_eq!(folder.file_name().unwrap(), "SkyGfx");
        assert!(folder.starts_with(area(&env.samml())));
        assert_eq!(read(&folder.join("skygfx.asi")), "asi");
        assert_eq!(read(&folder.join("data/skygfx.ini")), "ini");
        assert!(zip.is_file(), "the zip is left as it was");
    }

    #[test]
    fn a_zip_with_several_top_items_gives_a_folder_named_after_the_zip() {
        let env = Env::new();
        let zip = env.zip(
            "Widescreen Fix.zip",
            &[("fix.asi", "asi"), ("data/fix.ini", "ini")],
        );

        let folder = env.unpack(&zip).unwrap();

        assert_eq!(folder.file_name().unwrap(), "Widescreen Fix");
        assert_eq!(read(&folder.join("fix.asi")), "asi");
        assert_eq!(read(&folder.join("data/fix.ini")), "ini");
    }

    #[test]
    fn a_single_file_stays_inside_the_folder_named_after_the_zip() {
        let env = Env::new();
        let zip = env.zip("tweak.zip", &[("tweak.asi", "asi")]);

        let folder = env.unpack(&zip).unwrap();

        assert_eq!(folder.file_name().unwrap(), "tweak");
        assert_eq!(read(&folder.join("tweak.asi")), "asi");
    }

    #[test]
    fn folders_only_implied_by_their_files_are_made() {
        let env = Env::new();
        let zip = env.zip("pack.zip", &[("Pack/a/b/c.txt", "c"), ("Pack/empty/", "")]);

        let folder = env.unpack(&zip).unwrap();

        assert_eq!(folder.file_name().unwrap(), "Pack");
        assert_eq!(read(&folder.join("a/b/c.txt")), "c");
        assert!(folder.join("empty").is_dir());
    }

    #[test]
    fn what_macos_adds_is_left_out() {
        let env = Env::new();
        let zip = env.zip(
            "mod.zip",
            &[
                ("Mod/mod.asi", "asi"),
                ("__MACOSX/", ""),
                ("__MACOSX/Mod/._mod.asi", "details"),
            ],
        );

        let folder = env.unpack(&zip).unwrap();

        assert_eq!(folder.file_name().unwrap(), "Mod", "the one real folder");
        assert_eq!(env.area_files(), ["mod/", "mod/Mod/", "mod/Mod/mod.asi"]);
    }

    #[test]
    fn each_zip_gets_a_folder_of_its_own() {
        let env = Env::new();
        let zip = env.zip("mod.zip", &[("a.txt", "a")]);

        let one = env.unpack(&zip).unwrap();
        let two = env.unpack(&zip).unwrap();

        assert_ne!(one, two);
        assert_eq!(read(&one.join("a.txt")), "a");
        assert_eq!(read(&two.join("a.txt")), "a");
    }

    #[test]
    fn files_are_readable_and_writable_and_keep_their_executable_bit() {
        let env = Env::new();
        let path = env.root.path().join("downloads/modes.zip");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, mode) in [("locked.txt", 0o400), ("tool.sh", 0o755)] {
            let options = SimpleFileOptions::default().unix_permissions(mode);
            zip.start_file(name, options).unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.finish().unwrap();

        let folder = env.unpack(&path).unwrap();

        let mode = |name: &str| {
            fs::metadata(folder.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("locked.txt"), 0o600);
        assert_eq!(mode("tool.sh"), 0o755);
    }

    #[test]
    fn progress_counts_every_file() {
        let env = Env::new();
        let zip = env.zip(
            "mod.zip",
            &[
                ("Mod/", ""),
                ("Mod/a", "aa"),
                ("Mod/b", "bbb"),
                ("__MACOSX/x", "xx"),
            ],
        );
        let mut seen = Vec::new();

        unpack_mod(&env.samml(), &zip, |p| {
            seen.push((p.files_done, p.files_total, p.bytes_done, p.bytes_total));
        })
        .unwrap();

        assert_eq!(seen, [(0, 2, 0, 5), (1, 2, 2, 5), (2, 2, 5, 5)]);
    }

    // --- refused zips ---

    #[test]
    fn entries_that_would_go_outside_the_folder_are_refused_before_anything_is_written() {
        let env = Env::new();
        for bad in [
            "../evil.txt",
            "Mod/../../evil.txt",
            "Mod/../evil.txt",
            "/etc/evil.txt",
            "..\\evil.txt",
        ] {
            let zip = env.zip("bad.zip", &[("Mod/fine.txt", "fine"), (bad, "evil")]);

            let err = format!("{:#}", env.unpack(&zip).unwrap_err());

            assert!(err.contains("would be put outside the folder"), "{err}");
            assert!(env.area_files().is_empty(), "nothing is left for {bad}");
        }
        assert!(!env.root.path().join("evil.txt").exists());
        assert!(!env.samml().join("evil.txt").exists());
    }

    #[test]
    fn links_are_refused() {
        let env = Env::new();
        let path = env.root.path().join("downloads/link.zip");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let options = SimpleFileOptions::default();
        zip.start_file("Mod/real.txt", options).unwrap();
        zip.write_all(b"real").unwrap();
        zip.add_symlink("Mod/link", "/etc/passwd", options).unwrap();
        zip.finish().unwrap();

        let err = format!("{:#}", env.unpack(&path).unwrap_err());

        assert!(err.contains("symbolic links aren't supported"), "{err}");
        assert!(env.area_files().is_empty());
    }

    #[test]
    fn empty_zips_and_files_that_arent_zips_are_refused() {
        let env = Env::new();
        let empty = env.zip("empty.zip", &[]);
        let only_mac = env.zip("mac.zip", &[("__MACOSX/._x", "x")]);
        let not_zip = env.root.path().join("downloads/fake.zip");
        fs::write(&not_zip, "not a zip").unwrap();

        for zip in [&empty, &only_mac] {
            let err = format!("{:#}", env.unpack(zip).unwrap_err());
            assert!(err.contains("the zip is empty"), "{err}");
        }
        let err = format!("{:#}", env.unpack(&not_zip).unwrap_err());
        assert!(err.contains("isn't a zip that can be read"), "{err}");
        let err = format!(
            "{:#}",
            env.unpack(&env.root.path().join("missing.zip"))
                .unwrap_err()
        );
        assert!(err.contains("opening"), "{err}");
        assert!(env.area_files().is_empty());
    }

    #[test]
    fn a_zip_that_fails_while_unpacking_leaves_nothing() {
        let env = Env::new();
        // A file, then a folder of the same name: only found by writing.
        let zip = env.zip("clash.zip", &[("Mod/x", "file"), ("Mod/x/y", "inside")]);

        assert!(env.unpack(&zip).is_err());

        assert!(env.area_files().is_empty());
    }

    // --- discarding ---

    #[test]
    fn discarding_removes_only_what_was_unpacked_with_that_source() {
        let env = Env::new();
        let zip = env.zip("mod.zip", &[("Mod/a.txt", "a")]);
        let one = env.unpack(&zip).unwrap();
        let two = env.unpack(&zip).unwrap();
        let elsewhere = env.root.path().join("downloads");

        discard(&env.samml(), &one).unwrap();
        discard(&env.samml(), &elsewhere).unwrap();
        discard(&env.samml(), &area(&env.samml()).join("..")).unwrap();
        discard(&env.samml(), &one).unwrap();

        assert!(!one.exists());
        assert!(!one.parent().unwrap().parent().unwrap().exists());
        assert!(two.is_dir());
        assert!(zip.is_file());
        assert!(env.samml().is_dir());
    }

    #[test]
    fn clearing_removes_everything_unpacked() {
        let env = Env::new();
        clear(&env.samml()).unwrap();
        let zip = env.zip("mod.zip", &[("a.txt", "a")]);
        env.unpack(&zip).unwrap();
        env.unpack(&zip).unwrap();

        clear(&env.samml()).unwrap();

        assert!(!area(&env.samml()).exists());
        assert!(env.samml().is_dir());
        assert!(zip.is_file());
    }
}
