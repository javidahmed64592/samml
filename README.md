<p align="center"><img src="src-tauri/icons/icon.svg" alt="" width="128"></p>

<!-- omit from toc -->
# San Andreas Mod Manager Linux (SAMML)

Mods for Grand Theft Auto: San Andreas on Linux, kept in one library and played in profiles, with the game folder left as Steam installed it in between.

![A profile in SAMML: its game saves, and its mods in load order, ready to play](docs/images/profile.png)

SAMML is for the Steam version of GTA: San Andreas (v1.0), played through Proton.
Your mods live in SAMML's **library**. A **profile** chooses some of them, in order, and **Play** puts that profile's mods in the game and starts it; when you close the game, SAMML takes them out again. Each profile has its own game saves, so a save made with one set of mods is never loaded with another.

<!-- omit from toc -->
## Contents

- [Installing](#installing)
- [First Start](#first-start)
- [Adding Mods](#adding-mods)
- [Making a Profile and Playing](#making-a-profile-and-playing)
- [Your Saves and Files](#your-saves-and-files)
- [Backing Up and Moving Your Setup](#backing-up-and-moving-your-setup)
- [Troubleshooting](#troubleshooting)
- [More](#more)

## Installing

Download SAMML from the [latest release](https://github.com/javidahmed64592/samml/releases/latest), in the build for your processor: `amd64` or `x86_64` in the file's name for most PCs, `aarch64` or `arm64` for ARM ones. Not sure which you have? `uname -m` in a terminal says.

- **AppImage**: runs on any distribution. Make it executable (`chmod +x SAMML_*.AppImage`) and run it.
- **.deb** (Debian, Ubuntu, Mint) or **.rpm** (Fedora, openSUSE): install it with your package manager. This adds SAMML to your applications menu and installs the WebKitGTK library it needs.

## First Start

![The setup screen, with the game found in a Steam library](docs/images/setup.png)

The first time you open SAMML, it looks for GTA: San Andreas in your Steam libraries, including extra library folders and Flatpak's Steam.
If it finds the game, it shows where; if it finds more than one copy, choose one. If it doesn't find it, choose the game's folder with **Browse…**: the folder that holds `gta-sa.exe`.

The **SAMML folder** is where SAMML keeps your mods and profiles: `~/.local/share/samml`, unless you **Change** it.
**Get started**, and SAMML is ready.

## Adding Mods

![Adding a mod from a zip: its name, and where its files go](docs/images/add_mod.png)

Open **Library** and press **Add a mod**. Drop a mod's folder or its `.zip` onto the window, or choose it with **Files…** or **Folders…**. SAMML suggests a name from the folder, and asks **Where it goes**:

- **Modloader**: most mods. The mod goes into the game's `modloader` folder, under its name.
- **Game folder**: the mod's files go straight into the game folder, where the mod's own instructions say to put them. This is for **CLEO**, **Modloader** itself, and ASI loaders.
- **Custom**: choose where each part of the mod goes.

**Add to library** copies the mod into the SAMML folder. The folder or zip you added it from is left as it is, and nothing goes into the game yet.

Add [CLEO](https://cleo.li) and [Modloader](https://github.com/thelink2012/modloader) first, both with **Game folder**: most mods need one or the other, and every **Modloader** mod needs Modloader.
A mod in the library can be renamed, given more files, or told where its files go at any time, and every profile that uses it follows.

## Making a Profile and Playing

![A profile while the game runs: SAMML takes its mods out when the game closes](docs/images/playing.png)

On **Profiles**, press **New profile** (the first time, **Make your first profile**). On the profile's page, choose mods from the library and press **Add to profile**.

- **Order matters.** Mods go into the game from the top down, so CLEO and Modloader go first. Drag a mod by its handle, or use its arrows, to move it.
- **The tick** turns a mod off for this profile without taking it out of the list.
- **Badges** say where each mod's files go. If a mod has a problem, the page says what it is and what to do, and the profile can't be played until it's fixed. Two mods placing the same file is only a warning: the lower one wins.

Press **Play**. SAMML puts the profile's mods in the game and asks Steam to start it; until the game is up, **Cancel** takes them out again.
While you play, SAMML stays open and usable: changes to profiles and the library go in the next time you play.
When you close the game, SAMML takes the mods out and puts back any game files they replaced, so the game folder is as Steam installed it whenever you aren't playing through SAMML. Starting the game from Steam plays it without mods.

Have as many profiles as you like (one for a story playthrough, one for messing about): they share the mods in the library. Rename, duplicate or delete a profile from its card.

## Your Saves and Files

Each profile has its own game saves: the eight save slots on its page are its own, and a save made while playing it stays with it. Saves you made playing without SAMML are set aside while you play, and come back afterwards.
Files that appear in the game folder while you play (logs, a mod's settings, CLEO saves) are kept with the profile too, and go back in the next time you play it.
The game's own settings (controls and graphics), its gallery and your user tracks are shared by every profile.

## Backing Up and Moving Your Setup

Everything you own in SAMML (the library, the profiles, and each profile's saves and files) is in the SAMML folder.

- **Export setup…** in **Settings** saves all of it into one zip, to keep as a backup or to take to another computer.
- **Import setup…** in **Settings** unpacks such a zip into an empty folder and switches SAMML to it. On a new computer, the setup screen offers it too: **Have a SAMML backup? Import it…**.
- **Settings** also changes the game folder (say, to a copy in another Steam library) and the SAMML folder. Nothing is moved: your mods and profiles stay in the SAMML folder they are in, and choosing that folder again brings them back.

Changing the folders and importing wait while you play, so that your mods and what was made while playing aren't left behind. They, and exporting, also wait while files are being copied into the library.

## Troubleshooting

<!-- omit from toc -->
### The game isn't found

SAMML looks in the usual Steam folders, Flatpak's Steam, and every library folder Steam knows about. If the game is somewhere else, choose its folder with **Browse…** on the setup screen, or **Change** in **Settings**: the folder that holds `gta-sa.exe`.

<!-- omit from toc -->
### "SAMML can't trust its record of what it put in the game folder"

SAMML keeps a record of what it puts in the game folder, so it can take exactly that out again. If that record is gone or doesn't match what's there (say, it was deleted by hand), SAMML won't play until you press **Repair the game folder**. Repair takes SAMML's links out of the game folder and puts back the game files and saves it moved aside. Anything it can't put back, because something else is in its place now, goes into a `.samml_unrestored` folder for you to check. It never overwrites or deletes anything else.

<!-- omit from toc -->
### "The mods are still in the game"

Something stopped SAMML from taking the mods out after playing (a file in use, say). Press **Take the mods out** on the profile's page to try again; **Play** also does it first. Nothing is lost in the meantime.

<!-- omit from toc -->
### "Its folder is gone from the library"

The mod's folder was renamed or moved in the SAMML folder, outside SAMML, so SAMML sees the renamed folder as a new mod. In **Library**, press **Choose its folder…** on the mod that lost its folder and pick the renamed one: the mod keeps where its files go and its place in every profile.

<!-- omit from toc -->
### "Deleted mod" or "Needs Modloader" in a profile

A **Deleted mod** is no longer in the library: remove it from the profile with its ✕. **Needs Modloader** means the mod goes into the `modloader` folder, so Modloader must be on, and above it, in the profile.

<!-- omit from toc -->
### Profiles have no saves

SAMML finds the game's saves in its Proton folder in your Steam library. If the game has never been started from Steam, that folder doesn't exist yet: start the game once from Steam, then play through SAMML. Until then everything else works, but saves aren't kept per profile.

<!-- omit from toc -->
### Something else

[Report a problem](https://github.com/javidahmed64592/samml/issues) on GitHub, saying what you did and what SAMML said.

## More

- [How SAMML works](docs/how_it_works.md): where SAMML keeps everything, its file formats, writing a mod's rules by hand, and what it does to the game folder.
- [Maintenance guide](docs/maintenance_guide.md): building SAMML and working on it.
- SAMML is free and open source, under the [MIT licence](LICENSE).

SAMML is a fan-made tool, not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.

[![CI](https://img.shields.io/github/actions/workflow/status/javidahmed64592/samml/ci.yml?branch=main&style=flat-square&label=CI&logo=github)](https://github.com/javidahmed64592/samml/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/actions/workflow/status/javidahmed64592/samml/release.yml?style=flat-square&label=Release&logo=github)](https://github.com/javidahmed64592/samml/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
