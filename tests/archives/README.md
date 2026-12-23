# Archive fixtures

Small `.7z` and `.rar` archives for `crates/samml-core/src/archives.rs` and `unzip.rs`. Every file in them is dated 2026-12-23 12:00 UTC.

| File | Holds | Made with |
|---|---|---|
| `folder.7z` | `Night Sky/nightsky.asi` and `Night Sky/stars/stars.png`, holding "asi" and "png", each with a newline | `7z a` (LZMA2) |
| `folder.rar` | the same | `make_rar5.py` |
| `loose.7z` | `a.txt` and `b.txt`, holding "a" and "b" with a newline, not in a folder | `bsdtar --format 7zip` |
| `loose.rar` | the same | `make_rar5.py` |
| `link.7z` | `a.txt`, and `link.txt`, a symbolic link to it | `bsdtar --format 7zip` |
| `escape.7z` | `a.txt` named `../a.txt` | `bsdtar --format 7zip -s ',^a.txt$,../a.txt,'` |
| `absolute.7z` | `a.txt` named `/tmp/a.txt` | `bsdtar --format 7zip -P -s ',^a.txt$,/tmp/a.txt,'` |
| `empty.7z` | nothing | `bsdtar --format 7zip -T /dev/null` |
| `password.7z` | `a.txt`, with the password `secret` | `7z a -psecret` |
| `password_names.7z` | the same, with its names hidden too | `7z a -psecret -mhe=on` |

RARLAB's `rar` can't be redistributed or run in CI, so `make_rar5.py` writes the RAR5 archives, with stored (uncompressed) files: `python3 make_rar5.py folder.rar <folder holding Night Sky> "Night Sky" "Night Sky/stars" "Night Sky/nightsky.asi" "Night Sky/stars/stars.png"`. `unrar t` accepts them.
