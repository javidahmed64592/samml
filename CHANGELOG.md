# Changelog

What changed in each version of SAMML, newest first.
Each version's section is its release notes on GitHub.

## 0.1.0 (2026-12-23)

The first release: a mod manager for the Steam version of GTA: San Andreas (v1.0), played through Proton on Linux.

### Getting Started

- SAMML finds the game in your Steam libraries, including Flatpak's Steam and every library folder Steam knows about, or you choose its folder.
- Empty screens say what to do next, starting with **Make your first profile**.

### The Library

- Add a mod by dropping its folder, files, `.zip`, `.7z` or `.rar` onto the window, or by choosing them.
- Choose where a mod's files go: into Modloader, straight into the game folder (for CLEO, Modloader itself and ASI loaders), or part by part.
- Rename a mod, add files to it, or change where its files go at any time, and every profile that uses it follows.
- A mod whose folder was renamed outside SAMML can be given its folder again, keeping its settings and its place in every profile.

### Profiles and Playing

- Profiles are sets of mods from the library, in the order they go into the game. Drag mods to reorder them, and turn one off without removing it.
- Problems are shown on the profile with what to do, such as a deleted mod or a mod that needs Modloader above it, and two mods that replace the same file are pointed out.
- **Play** puts the profile's mods in the game and starts it through Steam. When the game closes, SAMML takes them out again, and the game folder is as it was.
- Mods are linked into the game folder, not copied, and the game files they replace are put back afterwards.
- Mods made on Windows work even when their folders are spelled differently from the game's (`Data` and `data`).

### Saves and Files

- Each profile has its own eight save slots. Saves made without SAMML are set aside while you play and come back afterwards.
- Files made while you play (logs, a mod's settings, CLEO saves) are kept with the profile and go back in the next time you play it.

### Backups and Repair

- **Export setup…** saves your library, profiles, saves and files into one zip; **Import setup…** brings them back, on this computer or another.
- **Repair the game folder** takes SAMML's links out and puts back the game files and saves it moved aside, if its record of the game folder can't be trusted.

### Installing

- An AppImage, a .deb and an .rpm, for x86_64 and arm64.
- Software centres such as GNOME Software and Discover show SAMML with its description and screenshots, and the window opens where it was closed.
