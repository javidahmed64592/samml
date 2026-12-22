[![Rust](https://img.shields.io/badge/Rust-1.95.0-blue?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![CI](https://img.shields.io/github/actions/workflow/status/javidahmed64592/samml/ci.yml?branch=main&style=flat-square&label=CI&logo=github)](https://github.com/javidahmed64592/samml/actions/workflows/ci.yml)
[![Docs](https://img.shields.io/github/actions/workflow/status/javidahmed64592/samml/docs.yml?branch=main&style=flat-square&label=Docs&logo=github)](https://github.com/javidahmed64592/samml/actions/workflows/docs.yml)
[![Release](https://img.shields.io/github/actions/workflow/status/javidahmed64592/samml/release.yml?style=flat-square&label=Release&logo=github)](https://github.com/javidahmed64592/samml/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

<p align="center"><img src="src-tauri/icons/icon.svg" alt="" width="128"></p>

<!-- omit from toc -->
# San Andreas Mod Manager Linux (SAMML)

A mod manager for Grand Theft Auto: San Andreas (v1.0 on Steam) on Linux, built in Rust.

SAMML is a fan-made tool, not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.

## Words

SAMML uses a few words the same way everywhere:

- **Library**: every mod you have added, in one place. Mods in it don't change the game until a profile you play uses them.
- **Mod**: one folder in the library, with where its files go in the game (into `modloader`, straight into the game folder, or custom rules).
- **Profile**: a choice of mods from the library, in order, each on or off. Each profile keeps its own game saves and the files made while playing with it.
- **Play**: puts a profile's mods in the game and starts it. When you close the game, SAMML takes them out again.

The file formats below say *deploy* for putting a mod's files in the game.

## File Path Variables

In this guide, we will use the following variables for file paths:

- `${GAME_DIR}`: The root directory of the Grand Theft Auto: San Andreas game installation. This directory should contain the game executable.
- `${SAMML_DIR}`: The one folder SAMML keeps everything in. It holds the two folders below, so zipping `${SAMML_DIR}` backs up your whole setup.
- `${STAGING_DIR}`: `${SAMML_DIR}/staging`, your mod library. Every folder directly inside it is a mod.
- `${PROFILES_DIR}`: `${SAMML_DIR}/profiles`, where mod profiles are stored, each with the files it keeps from playing.

## Installing

Download SAMML from the [latest release](https://github.com/javidahmed64592/samml/releases/latest), for your processor: `amd64` or `x86_64` in the name for most PCs, `aarch64` or `arm64` for ARM.

- **AppImage**: runs on any distribution. Make it executable (`chmod +x SAMML_*.AppImage`) and run it.
- **.deb** (Debian, Ubuntu, Mint) or **.rpm** (Fedora, openSUSE): install it with your package manager. This adds SAMML to your applications menu and installs the WebKitGTK library it needs.

## Setting Up

Open SAMML. The first time, it looks for GTA: San Andreas in your Steam libraries (including extra library folders and the Flatpak install) and shows it as found. If it finds more than one copy, choose one.
If the game is not found, choose its folder with **Browse…**. The game folder must contain `gta-sa.exe`.
The SAMML folder defaults to `~/.local/share/samml`; **Change** chooses another folder.
**Get started** saves the config to `~/.config/samml/config.json` and creates the SAMML folder, with its `staging` and `profiles` folders.
(`$XDG_CONFIG_HOME` and `$XDG_DATA_HOME` are respected.)

Next, **Make your first profile** (it is called "Default" unless you change the name), add **CLEO** and **Modloader** to the **Library**, then the mods you want, choose them in the profile, and press **Play**.

### Changing the Folders

To use another copy of the game (say, one in another Steam library) or another SAMML folder, open **Settings**, **Change** the folder and **Save**.
SAMML uses them straight away, with the same checks as setup.
Nothing is moved: your mods and profiles stay in the SAMML folder they are in, and choosing that folder again brings them back.
A SAMML folder that doesn't exist yet starts empty.

Settings won't change the folders while you play (so that the mods, and what was made while playing, aren't left behind), while the game folder needs repair, or while files are being copied into the library.

### Backing Up and Moving Your Setup

Everything you own in SAMML is in the SAMML folder, so it can be saved as one zip, to keep as a backup or to take to another computer.

- **Export setup…** in **Settings** saves `${STAGING_DIR}` (your mods, their names and where their files go) and `${PROFILES_DIR}` (your profiles, with the files each keeps from playing and its game saves) into a zip you choose. Export waits while you play, and while files are being copied into the library.
- **Import setup…** asks for such a zip and for an empty folder, unpacks the zip there, and makes that folder the SAMML folder, as if you had chosen it above. The SAMML folder you used before is left as it was, so you can switch back to it. Import waits for the same things as changing the folders.

The zip holds `staging/`, `profiles/` and `samml_setup.json`, which marks it as a SAMML setup. Only files and folders go in: anything else (such as a link) is left out, and the export lists it. Import refuses a zip that isn't a SAMML setup, or that holds anything outside `staging/` and `profiles/`. The game folder and the config aren't in the zip, since they belong to the computer.
On a new computer, the setup screen offers to import such a zip too (**Have a SAMML backup? Import it…**): it unpacks the zip into the SAMML folder chosen there (which must be empty or not exist yet) and uses the game folder chosen there.

## Config

The config is a JSON file with the game directory and the SAMML directory.
SAMML creates it at `~/.config/samml/config.json` when you set up.
`config.example.json` shows the format:

```json
{
  "game_dir": "/path/to/steamapps/common/Grand Theft Auto San Andreas/",
  "samml_dir": "/path/to/samml/",
  "steam_app_id": 12120
}
```

Both paths must be absolute, and the SAMML folder must not be inside the game folder or contain it.
To move your mods and profiles, move `${SAMML_DIR}` and change `samml_dir`.

## Mods

Mods live in `${STAGING_DIR}`, one folder per mod, with no nesting:

```
${STAGING_DIR}/
├── .samml_library.json
├── CLEO 5.4.0/
├── Modloader/
├── Ragdoll/
└── Widescreen Fix/
```

The folder name is the mod's name.
It is also the folder the mod appears under in `modloader/` (and so the name modloader shows in game), so it must be a valid folder name: not empty, no leading or trailing spaces, no `/` or `\`, no control characters, and not starting with a `.`.
Names are unique ignoring case.
Folders starting with a `.` are ignored.

You can drop a new folder into `${STAGING_DIR}` at any time and it becomes available to every profile.
Renaming a mod renames its folder.
Profiles refer to mods by a stable ID (below), so no profile needs updating; its folder in the game changes the next time you play.

If you rename a mod's folder yourself instead, SAMML sees a new mod, and the old one shows its folder as missing, as do the profiles that use it.
Click **Choose its folder…** on the old mod and pick the renamed folder: the old mod takes that folder and its name, and keeps where its files go and its place in every profile, and the new entry is removed from the library (its files stay).
Only mods that no profile uses are offered, since a renamed folder is new to SAMML.

### Adding Mods From Zips

A mod downloaded as a `.zip` doesn't need unpacking first: choose the zip with **Files…** in **Add a mod** or **Add files**, or drop it onto the window.
SAMML unpacks it and then treats it as the folder it holds. If everything in the zip is in one folder, as most mods are packed, that folder is used, and its name is suggested as the mod's name; otherwise SAMML uses a folder named after the zip.
The `__MACOSX` folder that macOS adds to zips is left out.
A zip holding a link, or anything with an absolute path or `..` in its name, is refused before anything is unpacked.
Zips are unpacked into the hidden folder `${SAMML_DIR}/.samml_unzipped` and removed from there once the mod has been added, or when you remove the zip from the form or close it. The zip itself is left where it is. Only `.zip` is supported; unpack `.7z` and `.rar` files yourself.

### Library file

`${STAGING_DIR}/.samml_library.json` lists the mods, keyed by a stable **ID**, with each mod's name and, if it needs them, its deploy rules:

```json
{
  "mods": {
    "cleo_5_4_0-7287": {
      "name": "CLEO 5.4.0",
      "files": [
        { "source": "cleo", "target": "cleo" },
        { "source": "CLEO.asi", "target": "CLEO.asi" },
        { "source": "bass.dll", "target": "bass.dll" },
        { "source": "vorbisFile.dll", "target": "vorbisFile.dll" },
        { "source": "vorbisHooked.dll", "target": "vorbisHooked.dll" }
      ]
    },
    "widescreen_fix-9906": {
      "name": "Widescreen Fix"
    }
  }
}
```

- `name`: The mod's folder in `${STAGING_DIR}`. See above for what makes a valid name.
- `files`: Where the mod's files go. Omit it (or leave it empty) to deploy the whole mod to `${GAME_DIR}/modloader/<name>`.
  - `source`: a path inside the mod's folder.
  - `target`: a path inside `${GAME_DIR}`.
  - Paths must be relative and cannot contain `..`. Anything not listed is ignored when `files` is given: the app's library lists those files under each mod, and says so when files you add to a mod won't be deployed.
- `unfinished`: Only there while the app copies files into the mod, or if it was closed during that copy. `"new_mod"`: adding the mod didn't finish, so it may be missing files; the app won't deploy it, and you delete it and add it again. `"added_files"`: adding files to it didn't finish; the app warns you, but the mod can still be used.

The ID is made from the mod's name when it is first added (a slug plus four random characters) and never changes, even if the mod is renamed.
You do not need to write IDs yourself: a folder dropped into `${STAGING_DIR}` is given one the next time the library is listed.

Because the mods and their rules are all inside `${STAGING_DIR}`, zipping that folder backs up your whole library.

#### Trailing Slash Convention

The trailing slash convention mirrors `rsync`:
- `source` ends with '/'  => deploy the CONTENTS of that directory, merging them into `target` (the directory itself is not recreated).
- `source` has no trailing slash => deploy the item itself (file or whole directory), keeping its name or taking the one `target` gives it.
- `target` ends with '/'  => place the item INSIDE that directory, keeping the source's own name.
- `target` has no trailing slash => the item is placed at that EXACT path (i.e. may rename it).
- `target` of `./` => place the item directly in `${GAME_DIR}`.

Only files are linked: every directory a mod deploys is a real directory in `${GAME_DIR}`, holding one link per file.
So a directory that is already there (a stock one, or one another mod deploys into) is merged with, never replaced, and files the game or a mod writes while you play stay in `${GAME_DIR}` instead of landing in the mod library.
Where two mods place the same file, the later one in the profile wins; a stock file a mod replaces is kept and put back when the game closes.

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

```
${STAGING_DIR}/Mod 2/          ${GAME_DIR}/
├── cleo/                      ├── cleo/
│   └── new-script.cs          │   └── new-script.cs
├── data/                      ├── data/
│   └── file.dat               │   ├── ...
└── new-mod.asi                │   └── file.dat
                               └── new-mod.asi
```

## Profiles

A profile is a JSON file in `${PROFILES_DIR}` that picks mods from the library and puts them in order.
It does not contain any deployment paths; those belong to the mods, so any number of profiles can share a mod.

```json
{
  "name": "Default",
  "mods": [
    { "id": "cleo_5_4_0-7287", "active": true },
    { "id": "modloader-bf47", "active": true },
    { "id": "widescreen_fix-9906", "active": true },
    { "id": "ragdoll-ddc0", "active": false }
  ]
}
```

- `name`: The profile's display name. No two profiles can have the same name, ignoring case.
- `mods`: The mods to deploy, in order. Each has the `id` of a mod in the library and an `active` flag; set `active` to false to leave it out without losing its place.

Mods go into the game in the order listed.
**CLEO and Modloader must come first**, because other mods are placed inside the `modloader/` folder that Modloader creates and many need CLEO.
If a profile lists a mod that is not in the library, or whose folder is missing from `${STAGING_DIR}`, it can't be played, and SAMML names the problem mods.

A mod without `files` goes whole to `modloader/<name>`:

```
${STAGING_DIR}/Widescreen Fix/       ${GAME_DIR}/modloader/Widescreen Fix/
├── new-mod-files/                   ├── new-mod-files/
└── new-mod.asi                      └── new-mod.asi
```

### Playing

Press **Play** on a profile. SAMML puts its mods in the game, asks Steam to start it, and waits; until the game is up you can **Cancel**, which takes the mods out again.
While the game runs, the profile shows **Playing** and SAMML stays usable: editing profiles and the library is fine, and changes go in the next time you play.
When you close the game, SAMML takes the mods out and puts back the game files they replaced, keeping what was made while playing (below). So whenever you aren't playing through SAMML, the game folder is as Steam installed it.

- Starting the game from Steam instead plays it without mods.
- Play waits if the game is already running, and only one profile can be played at a time.
- If SAMML is closed while you play, it takes the mods out when it next starts (or, if the game is still running then, when it closes).
- While the game runs, changing the folders, exporting, and deleting that profile wait until it closes.
- If taking the mods out doesn't finish (a file is in use, say), the profile's page says so and offers **Take the mods out**; the next **Play** also replaces them.

### Files Kept From Playing

Each profile is its own setup: files made while you play with it don't show up in another profile.
Whatever appears in `${GAME_DIR}` while you play with a profile (logs, CLEO saves, settings a mod writes, a folder a mod creates) belongs to that profile.
When the game closes, those files move to `${PROFILES_DIR}/<profile>/game/`, at the same paths.
The next time you play that profile, they go back in; a file the game deleted while you played is no longer kept.

- If the game changes one of a mod's own files (say, a mod writes its settings into its `.ini`), the profile keeps its own copy of that file and uses it instead of the mod's from then on. The mod library's copy has changed that one time.
- A kept file that can't go back where it was (because a mod now puts a folder there, say) stays kept, and SAMML says so.
- The game's own files are never kept, even if the game changes them.
- Duplicating a profile copies its kept files; deleting a profile deletes them. A profile can't be deleted while you play with it: once the game closes, its files are kept, and then deleted with it.

### Game Saves

Each profile also has its own game saves, so a save made with one set of mods is never loaded with another.
The game keeps its saves (`GTASAsf1.b` to `GTASAsf8.b`) in its Proton prefix: `<Steam library>/steamapps/compatdata/12120/pfx/drive_c/users/steamuser/Documents/GTA San Andreas User Files/`.
When the game closes, the saves there are copied to `${PROFILES_DIR}/<profile>/saves/`; the next time you play that profile, they go back in.

- Saves that are there when you press **Play** (from playing without SAMML) are set aside while you play, and come back when the game closes.
- A profile never loses a save: one the game no longer has stays kept.
- The game's settings (`gta_sa.set`: controls, graphics), the gallery and your user tracks are shared by every profile.
- A profile's page shows its save slots: which are taken, and when each was last saved. While you play with it, they are the saves in the game.
- Duplicating a profile copies its saves; deleting a profile deletes them.
- If the saves folder can't be found (the game isn't in a Steam library, or hasn't been started yet), saves aren't swapped and SAMML says so; everything else works as usual.

## Development

See the [maintenance guide](docs/maintenance_guide.md).

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.
