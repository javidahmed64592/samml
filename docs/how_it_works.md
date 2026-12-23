# How SAMML Works

What SAMML keeps where, the files it writes, and what it does to the game folder. You don't need any of this to use SAMML: the [README](../README.md) is the guide to that. This page is for the curious, for fixing a setup by hand, and for writing a mod's rules yourself.

The files below say *deploy* for putting a profile's mods in the game, which **Play** does, and *teardown* for taking them out again, which happens when the game closes.

## Folders

This page uses these names for folders:

- `${GAME_DIR}`: the folder GTA: San Andreas is installed in, which holds `gta-sa.exe`.
- `${SAMML_DIR}`: the one folder SAMML keeps everything in (by default `~/.local/share/samml`). It holds the two folders below, so it is your whole setup.
- `${STAGING_DIR}`: `${SAMML_DIR}/staging`, the library. Every folder directly inside it is a mod.
- `${PROFILES_DIR}`: `${SAMML_DIR}/profiles`, the profiles, each with the files and saves it keeps from playing.

## Config

The config is a JSON file with the game folder and the SAMML folder.
SAMML writes it at `~/.config/samml/config.json` when you set up, and when you save **Settings**.
`$XDG_CONFIG_HOME` and `$XDG_DATA_HOME` are respected, when they are full paths.
`config.example.json` shows the format:

```json
{
  "game_dir": "/path/to/steamapps/common/Grand Theft Auto San Andreas/",
  "samml_dir": "/path/to/samml/",
  "steam_app_id": 12120
}
```

Both paths must be absolute, and the SAMML folder must not be inside the game folder or contain it.
The window's size, place and whether it was maximised are kept apart from the config, in `~/.config/io.github.javidahmed64592.samml/.window-state.json`.
To move your mods and profiles, move `${SAMML_DIR}` and change `samml_dir`, or choose the moved folder in **Settings**.

SAMML finds the game by looking for `steamapps/common/Grand Theft Auto San Andreas` holding `gta-sa.exe` (in any case) in `~/.local/share/Steam`, `~/.steam/steam`, `~/.steam/root`, Flatpak's Steam (`~/.var/app/com.valvesoftware.Steam/.local/share/Steam`), and every Steam library listed in their `steamapps/libraryfolders.vdf`.

## Mods

Mods live in `${STAGING_DIR}`, one folder per mod, with no nesting:

```text
${STAGING_DIR}/
├── .samml_library.json
├── CLEO/
├── Modloader/
├── Night Sky/
└── Widescreen Fix/
```

The folder name is the mod's name.
It is also the folder the mod appears under in `modloader/` (and so the name Modloader shows in the game), so it must be a valid folder name: not empty, no leading or trailing spaces, no `/` or `\`, no control characters, and not starting with a `.`.
Names are unique ignoring case.
Folders starting with a `.` are ignored.

A folder dropped into `${STAGING_DIR}` becomes a mod the next time the library is listed, and is then available to every profile.
Renaming a mod in SAMML renames its folder.
Profiles refer to mods by a stable ID (below), so no profile needs updating; its folder in the game changes the next time you play.

If you rename a mod's folder yourself instead, SAMML sees a new mod, and the old one shows its folder as missing, as do the profiles that use it.
**Choose its folder…** on the old mod picks the renamed folder: the old mod takes that folder and its name, and keeps where its files go and its place in every profile, and the new entry is removed from the library (its files stay).
Only mods that no profile uses are offered, since a renamed folder is new to SAMML.

### Mods From Archives

A `.zip`, `.7z` or `.rar` (RAR4 or RAR5) is unpacked into the hidden folder `${SAMML_DIR}/.samml_unzipped` and then treated as the folder it holds. If everything in the archive is in one folder, as most mods are packed, that folder is used, and its name is suggested as the mod's name; otherwise SAMML uses a folder named after the archive.
The `__MACOSX` folder that macOS adds to archives is left out.
An archive holding a link, or anything with an absolute path or `..` in its name, is refused before anything is unpacked.
The unpacked copy is removed once the mod has been added, when the archive is taken off the form or the form is closed, and when SAMML starts. The archive itself is left where it is.
Zips are read by SAMML itself; `.7z` and `.rar` files through the system's libarchive, which the .deb and .rpm install and the AppImage carries. Archives split into parts, and ones with a password, can't be read; unpack those yourself.

### Library File

`${STAGING_DIR}/.samml_library.json` lists the mods, keyed by a stable **ID**, with each mod's name and, if it needs them, its rules:

```json
{
  "mods": {
    "cleo-3a1f": {
      "name": "CLEO",
      "files": [
        { "source": "cleo", "target": "cleo" },
        { "source": "CLEO.asi", "target": "CLEO.asi" },
        { "source": "bass.dll", "target": "bass.dll" }
      ]
    },
    "widescreen_fix-41d9": {
      "name": "Widescreen Fix"
    }
  }
}
```

- `name`: the mod's folder in `${STAGING_DIR}`. See above for what makes a valid name.
- `files`: where the mod's files go. Leave it out (or empty) to deploy the whole mod to `${GAME_DIR}/modloader/<name>`.
  - `source`: a path inside the mod's folder.
  - `target`: a path inside `${GAME_DIR}`.
  - Paths must be relative and can't contain `..`. Anything not listed is left out when `files` is given: the library shows those files under each mod, and says so when files you add to a mod won't go into the game.
- `unfinished`: only there while SAMML copies files into the mod, or if it was closed during that copy. `"new_mod"`: adding the mod didn't finish, so it may be missing files; it can't be played, and you delete it and add it again. `"added_files"`: adding files to it didn't finish; SAMML warns you, but the mod can still be played.

The ID is made from the mod's name when it is first added (a slug plus four random characters) and never changes, even if the mod is renamed.
You don't need to write IDs yourself: a folder dropped into `${STAGING_DIR}` is given one the next time the library is listed.

### Rules and the Trailing Slash

**Where it goes** in SAMML has three choices: **Modloader** (no `files`), **Game folder** (the mod's contents go straight into `${GAME_DIR}`) and **Custom**, which writes `files` rules.
In the rules, trailing slashes work as in `rsync`:

- `source` ends with `/`: deploy the *contents* of that folder, merged into `target` (the folder itself isn't recreated).
- `source` has no trailing slash: deploy the item itself (a file or a whole folder), keeping its name or taking the one `target` gives it.
- `target` ends with `/`: place the item *inside* that folder, keeping the source's own name.
- `target` has no trailing slash: place the item at exactly that path (which may rename it).
- `target` of `./`: place the item directly in `${GAME_DIR}`.

Paths ignore case, as they do on Windows, where mods are made. The game runs under Proton, which finds `DATA\HANDLING.CFG` in a `data` folder, but sees only one of two folders whose names differ only in case. So every path a mod deploys is spelled as the game folder already spells it (a mod's `Data/handling.cfg` replaces the game's `data/handling.cfg`), or else as an earlier mod in the profile spells it (a script mod's `CLEO/` joins CLEO's `cleo/`). Kept files go back the same way.

Only files are linked: every folder a mod deploys is a real folder in `${GAME_DIR}`, holding one link per file.
So a folder that is already there (a stock one, or one another mod deploys into) is merged with, never replaced, and files the game or a mod writes while you play stay in `${GAME_DIR}` instead of landing in the library.
Where two mods place the same file, the later one in the profile wins; a stock file a mod replaces is backed up and put back at teardown.

For example, a mod called "Mod 2" with these rules (an entry in the `mods` object of the library file):

```json
"mod_2-1a2b": {
  "name": "Mod 2",
  "files": [
    { "source": "data/", "target": "data/" },
    { "source": "cleo/new-script.cs", "target": "cleo/new-script.cs" },
    { "source": "new-mod.asi", "target": "new-mod.asi" }
  ]
}
```

is deployed like this:

```text
${STAGING_DIR}/Mod 2/          ${GAME_DIR}/
├── cleo/                      ├── cleo/
│   └── new-script.cs          │   └── new-script.cs
├── data/                      ├── data/
│   └── file.dat               │   ├── ...
└── new-mod.asi                │   └── file.dat
                               └── new-mod.asi
```

A mod without `files` goes whole to `modloader/<name>`:

```text
${STAGING_DIR}/Widescreen Fix/       ${GAME_DIR}/modloader/Widescreen Fix/
├── widescreen_fix.asi               ├── widescreen_fix.asi
└── widescreen_fix.ini               └── widescreen_fix.ini
```

## Profiles

A profile is a JSON file in `${PROFILES_DIR}`, named after its slug (`default.json`), that picks mods from the library and puts them in order.
It holds no paths: those belong to the mods, so any number of profiles can share a mod.

```json
{
  "name": "Default",
  "mods": [
    { "id": "cleo-3a1f", "active": true },
    { "id": "modloader-7c20", "active": true },
    { "id": "widescreen_fix-41d9", "active": true },
    { "id": "busy_streets-95c4", "active": false }
  ]
}
```

- `name`: the profile's name. No two profiles can have the same name, ignoring case. Renaming a profile doesn't change its slug or its file's name.
- `mods`: the mods to deploy, in order. Each has the `id` of a mod in the library and an `active` flag; `false` leaves the mod out without losing its place.

Mods go into the game in the order listed.
**CLEO and Modloader must come first**, because other mods are placed inside the `modloader/` folder that Modloader creates, and many need CLEO.
If a profile lists a mod that isn't in the library, or whose folder is missing from `${STAGING_DIR}`, it can't be played, and SAMML names the problem mods.

## Playing

**Play** deploys the profile, asks Steam to start the game (`steam -applaunch 12120`, the config's `steam_app_id`), and then watches for a process running `gta-sa.exe`. When that process ends, SAMML tears the profile down. SAMML doesn't wait on Steam itself, so it stays usable while you play.
If SAMML starts and finds a profile in the game, it takes it out, or watches the game if it is still running and takes it out when the game closes.

### Files Kept From Playing

Whatever appears in `${GAME_DIR}` while a profile is in the game (logs, CLEO saves, settings a mod writes, a folder a mod creates) belongs to that profile.
At teardown those files move to `${PROFILES_DIR}/<slug>/game/`, at the same paths, and the next deploy of that profile puts them back.
A file the game deleted while you played is no longer kept.

- If the game changes one of a mod's own files through its link (say, a mod writes its settings into its `.ini`), the library's copy has changed that once. The profile keeps its own copy of that file and deploys it instead of the link from then on.
- A kept file that can't go back where it was (because a mod now puts a folder there, say) stays kept, and SAMML says so.
- The game's own files are never kept, even if the game changes them.
- Duplicating a profile copies its kept files; deleting a profile deletes them. The profile in the game can't be deleted.

Teardown builds the profile's new set of kept files beside the old one and swaps it in before it removes anything from the game, so a teardown stopped at any point loses nothing, and can be run again.

### Game Saves

The game keeps its saves (`GTASAsf1.b` to `GTASAsf8.b`) in its Proton prefix: `<Steam library>/steamapps/compatdata/12120/pfx/drive_c/users/steamuser/Documents/GTA San Andreas User Files/`.
Each profile has its own, in `${PROFILES_DIR}/<slug>/saves/`.

- A deploy moves the saves already in the saves folder (from playing without SAMML) aside, into `.samml_saves_aside` in the saves folder, and copies the profile's saves in.
- Teardown copies the saves folder's saves to the profile, then puts the saves that were set aside back, never over a save that is there.
- A profile's saves are only ever added to or replaced: one the game no longer has stays kept.
- The game's settings (`gta_sa.set`), the gallery and user tracks are shared by every profile.
- Duplicating a profile copies its saves; deleting a profile deletes them.
- If the saves folder can't be found (the game isn't in a Steam library, or hasn't been started yet), saves aren't swapped and SAMML says so; everything else works as usual.

### The Receipt

A deploy works out and checks everything it will do first, then writes `${GAME_DIR}/.samml_receipt.json` (flushed to disk) and only then changes the game folder.
The receipt lists every link and folder the deploy made, which profile it was, what the game folder held before (so teardown knows what is new), the library files it linked and how they looked then, the kept files it put back, and the saves it set aside and put in.
Teardown undoes exactly that, and each of its steps is safe to run whether or not the matching deploy step happened, so a deploy or teardown that was stopped part-way can always be finished by taking the mods out again.
The receipt is removed once teardown is done.

### Backups

A stock game file a mod replaces (say, `data/handling.cfg`) is moved aside into `${GAME_DIR}/.samml_backups/`, at the same path, while the mod's link takes its place. Teardown puts it back.

### Repair

If the receipt can't be read, or there are backups or set-aside saves it doesn't mention (say, it was deleted by hand), SAMML doesn't trust it: the profile pages say the game folder needs repair, and Play waits.
**Repair the game folder** doesn't use the receipt. It:

- removes every link in `${GAME_DIR}` that leads into `${STAGING_DIR}` (only SAMML makes those), and the folders that leaves empty;
- puts each backup back where nothing stands now, and moves those it can't put back to `${GAME_DIR}/.samml_unrestored/` for you to check;
- puts set-aside saves back where no save is in their place, and moves the others to `.samml_unrestored` in the saves folder;
- removes the receipt.

Nothing else is touched, and no backup or save is ever overwritten or deleted. Files a profile kept and saves its deploy put in can't be told from the game's own without the receipt, so they stay in the game folder.

## Backup Zips

**Export setup…** writes a zip holding `staging/` (the library), `profiles/` (the profiles, with their kept files and saves) and `samml_setup.json`, which marks it as a SAMML setup.
Only files and folders go in: anything else (such as a link) is left out, and the export lists it. The game folder and the config aren't in the zip, since they belong to the computer.
**Import setup…** refuses a zip that isn't a SAMML setup, or that holds anything outside `staging/` and `profiles/`, and unpacks it into an empty folder, which becomes `${SAMML_DIR}`.
