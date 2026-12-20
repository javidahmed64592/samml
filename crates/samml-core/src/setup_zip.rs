//! The player's whole setup as one zip, to back it up or move it to another
//! computer: writing the SAMML folder into a zip, and unpacking such a zip
//! into a new folder.
//!
//! A setup zip holds `staging/` (the mods and the library file) and
//! `profiles/` (the profile files, with what each keeps from playing and
//! its saves), under the names they have in the SAMML folder, plus
//! `samml_setup.json`, which marks it as a setup and says which format it
//! is. Folders are entries of their own, so empty ones survive, and each
//! file keeps its permissions and when it was last changed (in the zip's
//! extended timestamp field), which is how the game saves screen dates a
//! save. Only files and folders go in: anything else
//! (a link, say; staging never holds one, since imports refuse them) is
//! left out and reported, and so is a name that isn't valid text.
//!
//! Exporting writes a hidden file next to the destination and renames it
//! into place once it is complete, so a stopped export never leaves a zip
//! that looks whole. The destination can't be inside the SAMML folder.
//!
//! Unpacking checks every entry before writing anything: it must be the
//! marker or under `staging/` or `profiles/`, stay inside the folder (no
//! absolute paths or `..`), and not be a link; a zip from a newer format is
//! refused. The target folder must be empty. The zip is unpacked into a
//! hidden folder inside it, the library file and every profile must load,
//! and only then are `staging` and `profiles` moved into place. A stopped
//! unpack leaves only that hidden folder, which the next try removes.
//!
//! This module only reads and writes files. Whether an export or import may
//! run now, and taking a deployed profile out of the game first, are up to
//! the `Manager`. It uses `library` and `profiles` to check what it
//! unpacked.

use crate::{library, profiles};
use anyhow::{Context, Result, bail};
use samml_manifest::{ImportProgress, SetupExport};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ExtraField, ZipArchive, ZipWriter};

/// The entry that marks a zip as a SAMML setup.
pub const MARKER: &str = "samml_setup.json";

/// The format this version writes, and the newest it can unpack.
const FORMAT: u32 = 1;

/// The folders of the SAMML folder that a setup holds.
const PARTS: [&str; 2] = ["staging", "profiles"];

/// The hidden folder, inside the target, that a zip is unpacked into.
const UNPACKING: &str = ".samml_unpacking";

/// Files at least this big need the zip64 format.
const ZIP64_FROM: u64 = 0xFFFF_FFFF;

/// What `samml_setup.json` holds.
#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    /// The setup zip format.
    format: u32,
    /// The SAMML version that wrote it.
    samml_version: String,
}

/// Something to put in the zip, by its name there.
enum Item {
    Dir {
        name: String,
        mode: u32,
    },
    File {
        path: PathBuf,
        name: String,
        size: u64,
        mode: u32,
        /// When it was last changed, in seconds since 1970.
        modified: Option<u32>,
    },
}

/// What a setup zip holds, as unpacking it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    /// How many mods its library has.
    pub mods: usize,
    /// How many profiles it has.
    pub profiles: usize,
}

// --- Exporting ---------------------------------------------------------------

/// Refuses a destination for an export that isn't an absolute path to a
/// file in a folder that exists, or that is inside the SAMML folder.
/// Changes nothing.
pub fn check_destination(samml_dir: &Path, dest: &Path) -> Result<()> {
    if !dest.is_absolute() {
        bail!(
            "the zip must be saved at an absolute path, not {}",
            dest.display()
        );
    }
    let (Some(parent), Some(_)) = (dest.parent(), dest.file_name()) else {
        bail!("{} is not a file name", dest.display());
    };
    if dest.is_dir() {
        bail!("{} is a folder", dest.display());
    }
    let parent = fs::canonicalize(parent)
        .with_context(|| format!("the folder {} can't be used", parent.display()))?;
    let samml = fs::canonicalize(samml_dir).unwrap_or_else(|_| samml_dir.to_path_buf());
    if parent.starts_with(&samml) {
        bail!(
            "the zip can't be saved inside the SAMML folder ({}), which it is a copy of; \
             choose another folder",
            samml_dir.display()
        );
    }
    Ok(())
}

/// Lists `path` (called `name` in the zip) and everything in it, adding
/// what can't go in to `skipped`.
fn collect(
    path: &Path,
    name: String,
    items: &mut Vec<Item>,
    skipped: &mut Vec<String>,
) -> Result<()> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
    let mode = meta.permissions().mode() & 0o7777;
    if meta.is_file() {
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|since| u32::try_from(since.as_secs()).ok());
        items.push(Item::File {
            path: path.to_path_buf(),
            name,
            size: meta.len(),
            mode,
            modified,
        });
        return Ok(());
    }
    if !meta.is_dir() {
        skipped.push(name);
        return Ok(());
    }
    let mut children: Vec<_> = fs::read_dir(path)
        .with_context(|| format!("reading {}", path.display()))?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<_>>()
        .with_context(|| format!("reading {}", path.display()))?;
    children.sort();
    items.push(Item::Dir {
        name: name.clone(),
        mode,
    });
    for child in children {
        match child.to_str() {
            Some(text) => collect(&path.join(&child), format!("{name}/{text}"), items, skipped)?,
            None => skipped.push(format!("{name}/{}", child.to_string_lossy())),
        }
    }
    Ok(())
}

/// Writes the zip to `file`, reporting each file to `progress`.
fn write_zip(file: File, items: &[Item], mut progress: impl FnMut(&ImportProgress)) -> Result<()> {
    let mut done = ImportProgress {
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
    };
    for item in items {
        if let Item::File { size, .. } = item {
            done.files_total += 1;
            done.bytes_total += size;
        }
    }
    progress(&done);

    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let marker = Marker {
        format: FORMAT,
        samml_version: env!("CARGO_PKG_VERSION").into(),
    };
    zip.start_file(MARKER, options)?;
    zip.write_all(serde_json::to_string_pretty(&marker)?.as_bytes())?;
    for item in items {
        match item {
            Item::Dir { name, mode } => {
                zip.add_directory(format!("{name}/"), options.unix_permissions(*mode))?;
            }
            Item::File {
                path,
                name,
                size,
                mode,
                modified,
            } => {
                let options = options
                    .unix_permissions(*mode)
                    .large_file(*size >= ZIP64_FROM)
                    .into_full_options()
                    .with_extended_timestamp(*modified, None, None)?;
                zip.start_file(name.as_str(), options)?;
                let mut source =
                    File::open(path).with_context(|| format!("reading {}", path.display()))?;
                io::copy(&mut source, &mut zip)
                    .with_context(|| format!("adding {} to the zip", path.display()))?;
                done.files_done += 1;
                done.bytes_done += size;
                progress(&done);
            }
        }
    }
    let file = zip
        .finish()?
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?;
    file.sync_all()?;
    Ok(())
}

/// Writes everything in the SAMML folder's `staging` and `profiles` into a
/// zip at `dest`, replacing a file there, and reports each file to
/// `progress`. Says what it wrote and left out (`taken_out` is left for the
/// caller).
pub fn export(
    samml_dir: &Path,
    dest: &Path,
    progress: impl FnMut(&ImportProgress),
) -> Result<SetupExport> {
    check_destination(samml_dir, dest)?;
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    for part in PARTS {
        let path = samml_dir.join(part);
        if path.exists() {
            collect(&path, part.into(), &mut items, &mut skipped)?;
        }
    }

    let name = dest.file_name().context("the zip has no name")?;
    let tmp = dest.with_file_name(format!(".{}.samml_tmp", name.to_string_lossy()));
    let written = File::create(&tmp)
        .with_context(|| format!("creating {}", tmp.display()))
        .and_then(|file| write_zip(file, &items, progress))
        .and_then(|()| {
            fs::rename(&tmp, dest).with_context(|| format!("saving {}", dest.display()))
        });
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(error.context(format!("exporting the setup to {}", dest.display())));
    }

    let mut report = SetupExport {
        skipped,
        ..SetupExport::default()
    };
    for item in &items {
        if let Item::File { size, .. } = item {
            report.files += 1;
            report.bytes += size;
        }
    }
    Ok(report)
}

// --- Unpacking ---------------------------------------------------------------

/// Refuses a folder to unpack a setup into unless it is an absolute path
/// that is missing or empty (but for what a stopped unpack left). Changes
/// nothing.
pub fn check_target(target: &Path) -> Result<()> {
    if !target.is_absolute() {
        bail!(
            "the folder must be an absolute path, not {}",
            target.display()
        );
    }
    if !target.exists() {
        return Ok(());
    }
    if !target.is_dir() {
        bail!("{} is not a folder", target.display());
    }
    let mut entries =
        fs::read_dir(target).with_context(|| format!("reading {}", target.display()))?;
    let in_the_way = entries.any(|entry| entry.map_or(true, |e| e.file_name() != UNPACKING));
    if in_the_way {
        bail!(
            "{} is not empty; choose an empty folder, so that nothing in it is mixed up \
             with the imported setup",
            target.display()
        );
    }
    Ok(())
}

/// Checks every entry of the zip and reads its marker, before anything is
/// unpacked.
fn check_entries<R: io::Read + io::Seek>(archive: &mut ZipArchive<R>) -> Result<()> {
    let mut marker = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.to_string();
        let path = entry
            .enclosed_name()
            .with_context(|| format!("“{name}” in the zip would be put outside the folder"))?;
        if path == Path::new(MARKER) {
            let mut text = String::new();
            io::Read::read_to_string(&mut entry, &mut text)
                .with_context(|| format!("reading {MARKER} in the zip"))?;
            marker = Some(
                serde_json::from_str::<Marker>(&text)
                    .with_context(|| format!("reading {MARKER} in the zip"))?,
            );
            continue;
        }
        let first = path.components().next();
        if !PARTS
            .iter()
            .any(|part| first == Some(Component::Normal(part.as_ref())))
        {
            bail!("“{name}” in the zip isn't part of a SAMML setup");
        }
        if entry.is_symlink() {
            bail!("“{name}” in the zip is a link, which SAMML doesn't unpack");
        }
    }
    let Some(marker) = marker else {
        bail!("this zip isn't a setup exported by SAMML (it has no {MARKER})");
    };
    if marker.format > FORMAT {
        bail!(
            "this setup was exported by a newer SAMML ({}); update SAMML to import it",
            marker.samml_version
        );
    }
    Ok(())
}

/// Unpacks every entry but the marker into `into`, reporting each file to
/// `progress`.
fn unpack_entries<R: io::Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    into: &Path,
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
        if !entry.is_dir() && entry.enclosed_name().as_deref() != Some(Path::new(MARKER)) {
            done.files_total += 1;
            done.bytes_total += entry.size();
        }
    }
    progress(&done);

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(relative) = entry.enclosed_name() else {
            bail!("an entry in the zip would be put outside the folder");
        };
        if relative == Path::new(MARKER) {
            continue;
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
fn modified_time<R: io::Read>(entry: &zip::read::ZipFile<'_, R>) -> Option<SystemTime> {
    entry.extra_data_fields().find_map(|field| match field {
        ExtraField::ExtendedTimestamp(stamp) => stamp
            .mod_time()
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs.into())),
        _ => None,
    })
}

/// Unpacks into `work` and checks that what was unpacked loads.
fn unpack_into<R: io::Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    work: &Path,
    progress: impl FnMut(&ImportProgress),
) -> Result<Unpacked> {
    fs::create_dir_all(work).with_context(|| format!("creating {}", work.display()))?;
    unpack_entries(archive, work, progress)?;
    for part in PARTS {
        let dir = work.join(part);
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mods = library::load_library(&work.join("staging"))
        .context("the setup's library can't be read")?
        .mods
        .len();
    let profiles = profiles::load_all(&work.join("profiles"))
        .context("the setup's profiles can't be read")?
        .len();
    Ok(Unpacked { mods, profiles })
}

/// Unpacks the setup zip at `zip` into `target`, which must be missing or
/// empty (see [`check_target`]), reporting each file to `progress`. All or
/// nothing: if anything is wrong with the zip, or unpacking fails, nothing
/// is left in `target`.
pub fn unpack(
    zip: &Path,
    target: &Path,
    progress: impl FnMut(&ImportProgress),
) -> Result<Unpacked> {
    check_target(target)?;
    let file = File::open(zip).with_context(|| format!("opening {}", zip.display()))?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .with_context(|| format!("{} isn't a zip that can be read", zip.display()))?;
    check_entries(&mut archive)?;

    let work = target.join(UNPACKING);
    if work.exists() {
        fs::remove_dir_all(&work).with_context(|| {
            format!("removing what an earlier import left in {}", work.display())
        })?;
    }
    let unpacked = unpack_into(&mut archive, &work, progress).and_then(|unpacked| {
        for part in PARTS {
            let to = target.join(part);
            fs::rename(work.join(part), &to)
                .with_context(|| format!("moving the setup into {}", to.display()))?;
        }
        fs::remove_dir(&work).with_context(|| format!("removing {}", work.display()))?;
        Ok(unpacked)
    });
    if unpacked.is_err() {
        let _ = fs::remove_dir_all(&work);
    }
    unpacked.with_context(|| format!("importing the setup from {}", zip.display()))
}

/// Removes what [`unpack`] put in `target`, for when the setup it unpacked
/// can't be used after all.
pub fn remove_unpacked(target: &Path) -> Result<()> {
    for part in PARTS {
        let dir = target.join(part);
        if dir.exists() {
            fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    /// A SAMML folder with a mod, an empty mod, a profile that keeps a
    /// save, and a zip destination outside it.
    struct Env {
        root: TempDir,
    }

    impl Env {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let samml = root.path().join("samml");
            let staging = samml.join("staging");
            fs::create_dir_all(staging.join("Widescreen Fix/data")).unwrap();
            fs::create_dir_all(staging.join("Empty Mod")).unwrap();
            fs::create_dir_all(root.path().join("out")).unwrap();
            fs::write(staging.join("Widescreen Fix/data/fix.asi"), "asi").unwrap();
            fs::write(
                staging.join(library::LIBRARY_FILE),
                r#"{ "mods": { "widescreen_fix-9906": { "name": "Widescreen Fix" } } }"#,
            )
            .unwrap();
            let profiles = samml.join("profiles");
            fs::create_dir_all(profiles.join("vanilla_plus/saves")).unwrap();
            fs::write(
                profiles.join("vanilla_plus.json"),
                r#"{ "name": "Vanilla Plus", "mods": [ { "id": "widescreen_fix-9906", "active": true } ] }"#,
            )
            .unwrap();
            fs::write(profiles.join("vanilla_plus/saves/GTASAsf1.b"), "save").unwrap();
            Env { root }
        }

        fn samml(&self) -> PathBuf {
            self.root.path().join("samml")
        }

        fn zip(&self) -> PathBuf {
            self.root.path().join("out/setup.zip")
        }

        fn target(&self) -> PathBuf {
            self.root.path().join("restored")
        }

        fn export(&self) -> SetupExport {
            export(&self.samml(), &self.zip(), |_| {}).unwrap()
        }
    }

    /// Writes a zip at `path` with `entries` (name, contents; a name ending
    /// in `/` is a folder) and, with `marker`, the setup marker.
    fn write_zip_with(path: &Path, marker: Option<&str>, entries: &[(&str, &str)]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        let options = SimpleFileOptions::default();
        if let Some(marker) = marker {
            zip.start_file(MARKER, options).unwrap();
            zip.write_all(marker.as_bytes()).unwrap();
        }
        for (name, contents) in entries {
            if name.ends_with('/') {
                zip.add_directory(*name, options).unwrap();
            } else {
                zip.start_file(*name, options).unwrap();
                zip.write_all(contents.as_bytes()).unwrap();
            }
        }
        zip.finish().unwrap();
    }

    const MARKER_V1: &str = r#"{ "format": 1, "samml_version": "0.1.0" }"#;

    #[test]
    fn exporting_then_unpacking_gives_the_same_setup() {
        let env = Env::new();
        let report = env.export();

        assert_eq!(report.files, 4);
        assert_eq!(
            report.bytes,
            3 + 4
                + fs::metadata(env.samml().join("staging").join(library::LIBRARY_FILE))
                    .unwrap()
                    .len()
                + fs::metadata(env.samml().join("profiles/vanilla_plus.json"))
                    .unwrap()
                    .len()
        );
        assert!(report.skipped.is_empty());

        let unpacked = unpack(&env.zip(), &env.target(), |_| {}).unwrap();

        assert_eq!(
            unpacked,
            Unpacked {
                mods: 1,
                profiles: 1
            }
        );
        let target = env.target();
        assert_eq!(
            fs::read_to_string(target.join("staging/Widescreen Fix/data/fix.asi")).unwrap(),
            "asi"
        );
        assert!(
            target.join("staging/Empty Mod").is_dir(),
            "empty folders survive"
        );
        assert_eq!(
            fs::read_to_string(target.join("profiles/vanilla_plus/saves/GTASAsf1.b")).unwrap(),
            "save"
        );
        assert_eq!(
            fs::read(target.join("staging").join(library::LIBRARY_FILE)).unwrap(),
            fs::read(env.samml().join("staging").join(library::LIBRARY_FILE)).unwrap()
        );
        assert!(!target.join(UNPACKING).exists());
        assert!(!target.join(MARKER).exists(), "the marker isn't unpacked");
    }

    #[test]
    fn progress_counts_every_file() {
        let env = Env::new();
        let mut last = None;
        export(&env.samml(), &env.zip(), |p| last = Some(p.clone())).unwrap();
        let last = last.unwrap();
        assert_eq!((last.files_done, last.files_total), (4, 4));
        assert_eq!(last.bytes_done, last.bytes_total);

        let mut last = None;
        unpack(&env.zip(), &env.target(), |p| last = Some(p.clone())).unwrap();
        let last = last.unwrap();
        assert_eq!((last.files_done, last.files_total), (4, 4));
        assert_eq!(last.bytes_done, last.bytes_total);
    }

    #[test]
    fn permissions_are_kept() {
        let env = Env::new();
        let script = env.samml().join("staging/Widescreen Fix/run.sh");
        fs::write(&script, "#!/bin/sh").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        env.export();

        unpack(&env.zip(), &env.target(), |_| {}).unwrap();

        let mode = fs::metadata(env.target().join("staging/Widescreen Fix/run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn when_each_file_was_changed_is_kept() {
        let env = Env::new();
        let save = env.samml().join("profiles/vanilla_plus/saves/GTASAsf1.b");
        let then = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        File::options()
            .write(true)
            .open(&save)
            .unwrap()
            .set_modified(then)
            .unwrap();
        env.export();

        unpack(&env.zip(), &env.target(), |_| {}).unwrap();

        let unpacked = env.target().join("profiles/vanilla_plus/saves/GTASAsf1.b");
        assert_eq!(fs::metadata(unpacked).unwrap().modified().unwrap(), then);
    }

    #[test]
    fn links_are_left_out_and_reported() {
        let env = Env::new();
        symlink(
            "/etc/passwd",
            env.samml().join("staging/Widescreen Fix/passwd"),
        )
        .unwrap();

        let report = env.export();

        assert_eq!(report.skipped, ["staging/Widescreen Fix/passwd"]);
        unpack(&env.zip(), &env.target(), |_| {}).unwrap();
        assert!(fs::symlink_metadata(env.target().join("staging/Widescreen Fix/passwd")).is_err());
    }

    #[test]
    fn an_export_replaces_the_file_and_leaves_no_temporary_file() {
        let env = Env::new();
        fs::write(env.zip(), "old").unwrap();

        env.export();

        let names: Vec<_> = fs::read_dir(env.root.path().join("out"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["setup.zip"]);
        assert_ne!(fs::read(env.zip()).unwrap(), b"old");
    }

    #[test]
    fn a_failed_export_leaves_nothing_behind() {
        let env = Env::new();
        let unreadable = env.samml().join("staging/Widescreen Fix/data/fix.asi");
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        if File::open(&unreadable).is_ok() {
            return; // Running as root: every file can be read.
        }

        let error = export(&env.samml(), &env.zip(), |_| {}).unwrap_err();

        assert!(format!("{error:#}").contains("fix.asi"), "{error:#}");
        assert_eq!(
            fs::read_dir(env.root.path().join("out")).unwrap().count(),
            0
        );
    }

    #[test]
    fn the_zip_cannot_be_saved_inside_the_samml_folder() {
        let env = Env::new();
        let inside = env.samml().join("profiles/backup.zip");

        let error = export(&env.samml(), &inside, |_| {}).unwrap_err();

        assert!(
            format!("{error:#}").contains("inside the SAMML folder"),
            "{error:#}"
        );
        assert!(!inside.exists());
        assert!(check_destination(&env.samml(), Path::new("relative.zip")).is_err());
        assert!(check_destination(&env.samml(), &env.root.path().join("nowhere/a.zip")).is_err());
    }

    #[test]
    fn the_target_must_be_empty() {
        let env = Env::new();
        env.export();
        fs::create_dir_all(env.target()).unwrap();
        fs::write(env.target().join("notes.txt"), "mine").unwrap();

        let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

        assert!(format!("{error:#}").contains("not empty"), "{error:#}");
        assert!(!env.target().join("staging").exists());
        assert!(check_target(Path::new("relative")).is_err());
    }

    #[test]
    fn an_empty_target_folder_is_used() {
        let env = Env::new();
        env.export();
        fs::create_dir_all(env.target()).unwrap();

        unpack(&env.zip(), &env.target(), |_| {}).unwrap();

        assert!(env.target().join("profiles/vanilla_plus.json").is_file());
    }

    #[test]
    fn what_a_stopped_unpack_left_is_replaced() {
        let env = Env::new();
        env.export();
        let leftover = env.target().join(UNPACKING).join("staging/half");
        fs::create_dir_all(leftover.parent().unwrap()).unwrap();
        fs::write(&leftover, "half").unwrap();

        unpack(&env.zip(), &env.target(), |_| {}).unwrap();

        assert!(!env.target().join(UNPACKING).exists());
        assert!(!env.target().join("staging/half").exists());
    }

    #[test]
    fn a_zip_without_the_marker_is_refused() {
        let env = Env::new();
        write_zip_with(&env.zip(), None, &[("staging/Mod/a.txt", "a")]);

        let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

        assert!(
            format!("{error:#}").contains("isn't a setup exported by SAMML"),
            "{error:#}"
        );
        assert!(!env.target().exists());
    }

    #[test]
    fn a_file_that_isnt_a_zip_is_refused() {
        let env = Env::new();
        fs::write(env.zip(), "not a zip").unwrap();

        let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

        assert!(format!("{error:#}").contains("isn't a zip"), "{error:#}");
    }

    #[test]
    fn a_newer_format_is_refused() {
        let env = Env::new();
        write_zip_with(
            &env.zip(),
            Some(r#"{ "format": 2, "samml_version": "9.0.0" }"#),
            &[("staging/", "")],
        );

        let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

        assert!(
            format!("{error:#}").contains("newer SAMML (9.0.0)"),
            "{error:#}"
        );
    }

    #[test]
    fn entries_outside_the_setup_are_refused_before_anything_is_written() {
        let env = Env::new();
        for bad in ["../escape.txt", "/etc/evil", "other/file.txt", "loose.txt"] {
            write_zip_with(
                &env.zip(),
                Some(MARKER_V1),
                &[("staging/Mod/ok.txt", "ok"), (bad, "bad")],
            );

            let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

            assert!(
                format!("{error:#}").contains(bad.trim_start_matches(['.', '/'])),
                "{bad}: {error:#}"
            );
            assert!(!env.target().exists(), "{bad}");
            assert!(!env.root.path().join("escape.txt").exists());
        }
    }

    #[test]
    fn links_in_the_zip_are_refused() {
        let env = Env::new();
        let mut zip = ZipWriter::new(File::create(env.zip()).unwrap());
        let options = SimpleFileOptions::default();
        zip.start_file(MARKER, options).unwrap();
        zip.write_all(MARKER_V1.as_bytes()).unwrap();
        zip.add_symlink("staging/Mod/link", "/etc/passwd", options)
            .unwrap();
        zip.finish().unwrap();

        let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

        assert!(format!("{error:#}").contains("is a link"), "{error:#}");
        assert!(!env.target().exists());
    }

    #[test]
    fn a_setup_whose_profiles_cant_be_read_is_not_unpacked() {
        let env = Env::new();
        write_zip_with(
            &env.zip(),
            Some(MARKER_V1),
            &[
                ("staging/Mod/a.txt", "a"),
                ("profiles/broken.json", "{ nope"),
            ],
        );
        fs::create_dir_all(env.target()).unwrap();

        let error = unpack(&env.zip(), &env.target(), |_| {}).unwrap_err();

        assert!(
            format!("{error:#}").contains("profiles can't be read"),
            "{error:#}"
        );
        assert_eq!(fs::read_dir(env.target()).unwrap().count(), 0);
    }

    #[test]
    fn a_setup_with_only_the_marker_unpacks_to_empty_folders() {
        let env = Env::new();
        write_zip_with(&env.zip(), Some(MARKER_V1), &[]);

        let unpacked = unpack(&env.zip(), &env.target(), |_| {}).unwrap();

        assert_eq!(
            unpacked,
            Unpacked {
                mods: 0,
                profiles: 0
            }
        );
        assert!(env.target().join("staging").is_dir());
        assert!(env.target().join("profiles").is_dir());
    }

    #[test]
    fn remove_unpacked_takes_away_only_the_setup() {
        let env = Env::new();
        env.export();
        unpack(&env.zip(), &env.target(), |_| {}).unwrap();
        fs::write(env.target().join("other.txt"), "x").unwrap();

        remove_unpacked(&env.target()).unwrap();

        let names: Vec<_> = fs::read_dir(env.target())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["other.txt"]);
    }
}
