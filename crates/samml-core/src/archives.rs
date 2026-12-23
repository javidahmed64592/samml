//! Reading mods packed as `.7z` and `.rar` (RAR4 and RAR5), through the
//! system's libarchive (with `compress-tools`), so `unzip` can unpack them
//! as it does a mod's zip.
//!
//! The checks are the zip's: every entry is checked before anything is
//! written, and one with an absolute path or `..` in its name, a link, or
//! anything else that isn't a file or a folder is refused. SAMML writes
//! each file itself, rather than letting libarchive write to the disk, so
//! nothing it unpacks is ever outside the folder it is unpacked into. Each
//! file keeps when it was last changed, and its permissions, always
//! readable and writable by the player.
//!
//! libarchive tells formats apart by their contents. Which files are taken
//! for such an archive is decided by their names (`is_archive`); one that
//! isn't one, or can't be read (a damaged or split archive), is refused
//! with libarchive's reason, and one with a password is refused saying so.

use crate::paths;
use anyhow::{Context, Result, anyhow, bail};
use compress_tools::{ArchiveContents, ArchiveIterator};
use samml_manifest::ImportProgress;
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The extensions of the archives this module reads, ignoring case.
const EXTENSIONS: [&str; 2] = ["7z", "rar"];

/// True if `path` is named like a `.7z` or `.rar` archive.
pub fn is_archive(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// What an entry is, from its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    Link,
    Other,
}

fn kind(mode: u32) -> Kind {
    match mode & libc_mode::S_IFMT {
        libc_mode::S_IFREG => Kind::File,
        libc_mode::S_IFDIR => Kind::Folder,
        libc_mode::S_IFLNK => Kind::Link,
        _ => Kind::Other,
    }
}

/// The file type bits of a Unix mode.
mod libc_mode {
    pub const S_IFMT: u32 = 0o170000;
    pub const S_IFREG: u32 = 0o100000;
    pub const S_IFDIR: u32 = 0o040000;
    pub const S_IFLNK: u32 = 0o120000;
}

/// One entry, as checked.
#[derive(Debug)]
struct Entry {
    /// Where it goes, relative to the folder it is unpacked into; empty
    /// for an entry that names only that folder (`./`).
    path: PathBuf,
    kind: Kind,
    size: u64,
    mode: u32,
    modified: Option<SystemTime>,
}

/// libarchive's own words for what went wrong, without the crate's
/// wrapping ("Extraction error: …").
fn reason(error: compress_tools::Error) -> String {
    match error {
        compress_tools::Error::Extraction { details, .. } if !details.is_empty() => {
            let mut chars = details.chars();
            chars
                .next()
                .map(|first| first.to_lowercase().chain(chars).collect())
                .unwrap_or_default()
        }
        other => other.to_string(),
    }
}

/// What to tell the player when libarchive can't read on: that the
/// archive has a password, which libarchive can't open in a `.7z` or a
/// `.rar`, or else libarchive's reason, after `what`.
fn unreadable(what: &str, error: compress_tools::Error) -> anyhow::Error {
    let reason = reason(error);
    if reason.to_lowercase().contains("encrypted") {
        anyhow!("it has a password, which SAMML can't open: unpack it yourself and add the folder")
    } else {
        anyhow!("{what} ({reason})")
    }
}

fn open(archive: &Path) -> Result<ArchiveIterator<BufReader<File>>> {
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    ArchiveIterator::from_read(BufReader::new(file))
        .map_err(|error| unreadable("it isn't an archive that can be read", error))
}

/// The entry named `name`, with `stat`, checked.
fn entry(name: &str, stat: &compress_tools::stat) -> Result<Entry> {
    // Archives made on Windows may separate folders with `\`.
    let name = name.replace('\\', "/");
    paths::validate_relative(&name)
        .map_err(|_| anyhow!("“{name}” in the archive would be put outside the folder"))?;
    let path: PathBuf = Path::new(&name)
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .collect();
    let mode = stat.st_mode;
    let kind = kind(mode);
    match kind {
        Kind::Link => bail!("“{name}” in the archive is a link: symbolic links aren't supported"),
        Kind::Other => bail!("“{name}” in the archive isn't a file or a folder"),
        Kind::File | Kind::Folder => {}
    }
    let modified = u64::try_from(stat.st_mtime)
        .ok()
        .filter(|&secs| secs > 0)
        .map(|secs| UNIX_EPOCH + Duration::from_secs(secs));
    Ok(Entry {
        path,
        kind,
        size: u64::try_from(stat.st_size).unwrap_or(0),
        mode,
        modified,
    })
}

/// Every entry of `archive`, checked, without unpacking anything.
fn entries(archive: &Path) -> Result<Vec<Entry>> {
    let mut iter = open(archive)?;
    let mut out = Vec::new();
    while let Some(next) = iter.next_header() {
        match next {
            ArchiveContents::StartOfEntry(name, stat) => out.push(entry(&name, &stat)?),
            ArchiveContents::Err(error) => return Err(unreadable("it can't be read", error)),
            ArchiveContents::DataChunk(_) | ArchiveContents::EndOfEntry => {}
        }
    }
    iter.close()
        .map_err(|error| unreadable("it can't be read", error))?;
    Ok(out)
}

/// Checks every entry of `archive` before anything is unpacked: whether it
/// can be read, and holds something that `keep` accepts (given its path
/// inside the archive). Returns how many files that is, and their size.
pub fn check(archive: &Path, keep: impl Fn(&Path) -> bool) -> Result<ImportProgress> {
    let mut total = ImportProgress {
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
    };
    let mut holds_something = false;
    for entry in entries(archive)? {
        if entry.path.as_os_str().is_empty() || !keep(&entry.path) {
            continue;
        }
        holds_something = true;
        if entry.kind == Kind::File {
            total.files_total += 1;
            total.bytes_total += entry.size;
        }
    }
    if !holds_something {
        bail!("the archive is empty");
    }
    Ok(total)
}

/// Unpacks every entry of `archive` that `keep` accepts into `into`, which
/// must exist, reporting each file to `progress`. Checks the whole archive
/// first (see [`check`]).
pub fn unpack(
    archive: &Path,
    into: &Path,
    keep: impl Fn(&Path) -> bool,
    mut progress: impl FnMut(&ImportProgress),
) -> Result<()> {
    let mut done = check(archive, &keep)?;
    progress(&done);

    let mut iter = open(archive)?;
    // The file being written, with its entry, while its data comes in.
    let mut writing: Option<(File, Entry)> = None;
    for next in &mut iter {
        match next {
            ArchiveContents::StartOfEntry(name, stat) => {
                let entry = entry(&name, &stat)?;
                if entry.path.as_os_str().is_empty() || !keep(&entry.path) {
                    continue;
                }
                let out = into.join(&entry.path);
                if entry.kind == Kind::Folder {
                    fs::create_dir_all(&out)
                        .with_context(|| format!("creating {}", out.display()))?;
                    continue;
                }
                if let Some(parent) = out.parent() {
                    fs::create_dir_all(parent)
                        .with_context(|| format!("creating {}", parent.display()))?;
                }
                let file =
                    File::create(&out).with_context(|| format!("creating {}", out.display()))?;
                writing = Some((file, entry));
            }
            ArchiveContents::DataChunk(chunk) => {
                if let Some((file, entry)) = &mut writing {
                    file.write_all(&chunk)
                        .with_context(|| format!("unpacking {}", entry.path.display()))?;
                }
            }
            ArchiveContents::EndOfEntry => {
                if let Some((file, entry)) = writing.take() {
                    finish(into, file, &entry)?;
                    done.files_done += 1;
                    done.bytes_done += entry.size;
                    progress(&done);
                }
            }
            ArchiveContents::Err(error) => return Err(unreadable("it can't be read", error)),
        }
    }
    iter.close()
        .map_err(|error| unreadable("it can't be read", error))
}

/// Dates the unpacked file and sets its permissions.
fn finish(into: &Path, file: File, entry: &Entry) -> Result<()> {
    let out = into.join(&entry.path);
    if let Some(modified) = entry.modified {
        file.set_modified(modified)
            .with_context(|| format!("dating {}", out.display()))?;
    }
    // The player must always be able to read, change and delete their own
    // files.
    let mode = (entry.mode & 0o777) | 0o600;
    fs::set_permissions(&out, fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting the permissions of {}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/archives")
            .join(name)
    }

    /// Every file under `dir` with its contents, relative and sorted.
    fn files_in(dir: &Path) -> Vec<(String, String)> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(base, &path, out);
                } else {
                    let rel = path
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    out.push((rel, fs::read_to_string(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    fn unpacked(name: &str) -> Result<Vec<(String, String)>> {
        let into = TempDir::new().unwrap();
        unpack(&fixture(name), into.path(), |_| true, |_| {})?;
        Ok(files_in(into.path()))
    }

    #[test]
    fn archives_are_known_by_their_names() {
        assert!(is_archive(Path::new("/d/Night Sky.7z")));
        assert!(is_archive(Path::new("/d/NIGHT.RAR")));
        assert!(!is_archive(Path::new("/d/night.zip")));
        assert!(!is_archive(Path::new("/d/night.7z.txt")));
        assert!(!is_archive(Path::new("/d/rar")));
    }

    #[test]
    fn a_7z_and_a_rar_unpack_with_their_folders() {
        let expected = [
            ("Night Sky/nightsky.asi".to_string(), "asi\n".to_string()),
            ("Night Sky/stars/stars.png".to_string(), "png\n".to_string()),
        ];
        assert_eq!(unpacked("folder.7z").unwrap(), expected);
        assert_eq!(unpacked("folder.rar").unwrap(), expected);
        let loose = [
            ("a.txt".to_string(), "a\n".to_string()),
            ("b.txt".to_string(), "b\n".to_string()),
        ];
        assert_eq!(unpacked("loose.7z").unwrap(), loose);
        assert_eq!(unpacked("loose.rar").unwrap(), loose);
    }

    #[test]
    fn unpacked_files_keep_their_dates_and_are_the_players() {
        let into = TempDir::new().unwrap();
        unpack(&fixture("folder.rar"), into.path(), |_| true, |_| {}).unwrap();
        let file = into.path().join("Night Sky/nightsky.asi");
        let meta = fs::metadata(&file).unwrap();
        assert_eq!(meta.permissions().mode() & 0o600, 0o600);
        let modified = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap();
        // The fixtures' files are dated 2026-12-23 12:00 UTC.
        assert_eq!(modified.as_secs(), 1_798_027_200);
    }

    #[test]
    fn progress_counts_the_files_and_their_size() {
        let into = TempDir::new().unwrap();
        let mut reports = Vec::new();
        unpack(
            &fixture("folder.7z"),
            into.path(),
            |_| true,
            |p| reports.push((p.files_done, p.files_total, p.bytes_done, p.bytes_total)),
        )
        .unwrap();
        assert_eq!(reports.first(), Some(&(0, 2, 0, 8)));
        assert_eq!(reports.last(), Some(&(2, 2, 8, 8)));
    }

    #[test]
    fn only_what_keep_accepts_is_unpacked() {
        let into = TempDir::new().unwrap();
        unpack(
            &fixture("folder.7z"),
            into.path(),
            |path| !path.ends_with("stars.png") && !path.ends_with("stars"),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            files_in(into.path()),
            [("Night Sky/nightsky.asi".to_string(), "asi\n".to_string())]
        );
    }

    #[test]
    fn links_and_paths_outside_the_folder_are_refused_before_anything_is_written() {
        for (name, expected) in [
            ("link.7z", "“link.txt” in the archive is a link"),
            (
                "escape.7z",
                "“../a.txt” in the archive would be put outside the folder",
            ),
            (
                "absolute.7z",
                "“/tmp/a.txt” in the archive would be put outside the folder",
            ),
        ] {
            let into = TempDir::new().unwrap();
            let err = unpack(&fixture(name), into.path(), |_| true, |_| {}).unwrap_err();
            assert!(format!("{err:#}").contains(expected), "{name}: {err:#}");
            assert_eq!(fs::read_dir(into.path()).unwrap().count(), 0, "{name}");
        }
    }

    #[test]
    fn an_empty_or_unreadable_archive_is_refused() {
        let err = check(&fixture("empty.7z"), |_| true).unwrap_err();
        assert_eq!(err.to_string(), "the archive is empty");

        let dir = TempDir::new().unwrap();
        let fake = dir.path().join("fake.rar");
        fs::write(&fake, "not an archive").unwrap();
        let err = check(&fake, |_| true).unwrap_err();
        assert_eq!(
            err.to_string(),
            "it isn't an archive that can be read (unrecognized archive format)"
        );
    }

    #[test]
    fn an_archive_with_a_password_is_refused_saying_so() {
        for name in ["password.7z", "password_names.7z"] {
            let into = TempDir::new().unwrap();
            let err = unpack(&fixture(name), into.path(), |_| true, |_| {}).unwrap_err();
            assert_eq!(
                err.to_string(),
                "it has a password, which SAMML can't open: unpack it yourself and add the folder",
                "{name}"
            );
        }
    }
}
