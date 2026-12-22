#!/usr/bin/env bash
# Makes a stand-in SAMML setup, with made-up mods and profiles, for trying the
# app and for taking the README's screenshots without touching a real setup.
#
#   docs/stand_in_setup.sh [folder]     (default: /tmp/samml-stand-in)
#
# The folder is emptied first. It ends up holding:
#   home/       a home folder: a Steam library with a stand-in game (gta-sa.exe
#               is an empty file) and its saves folder, SAMML's config, and a
#               SAMML folder with a library of mods and three profiles
#   fresh/      an empty config folder, to see the setup screen
#   downloads/  a mod as a folder and as a .zip, to add to the library
#   bin/steam   a stand-in Steam: "Play" starts a stand-in game process that
#               runs for $GAME_SECONDS (default 30), and Steam stays open
# and prints the commands that start the app against it.
set -euo pipefail

DIR=${1:-/tmp/samml-stand-in}
case "$DIR" in /*) ;; *) echo "The folder must be a full path" >&2; exit 1 ;; esac

rm -rf "$DIR"
H="$DIR/home"
STEAM="$H/.steam/steam/steamapps"
GAME="$STEAM/common/Grand Theft Auto San Andreas"
USER_FILES="$STEAM/compatdata/12120/pfx/drive_c/users/steamuser/Documents/GTA San Andreas User Files"
SAMML="$H/.local/share/samml"
STAGING="$SAMML/staging"
PROFILES="$SAMML/profiles"

mkdir -p "$GAME/data" "$GAME/models" "$USER_FILES" "$STAGING" "$PROFILES" \
  "$H/.config/samml" "$DIR/fresh" "$DIR/downloads" "$DIR/bin"
touch "$GAME/gta-sa.exe" "$GAME/data/handling.cfg" "$GAME/models/gta3.img"

cat > "$H/.config/samml/config.json" <<EOF
{
  "game_dir": "$GAME",
  "samml_dir": "$SAMML",
  "steam_app_id": 12120
}
EOF

# file <path>: a file of zeros, its size made up from its path's length.
file() {
  mkdir -p "$(dirname "$1")"
  head -c $((${#1} * 1024)) /dev/zero > "$1"
}

# mod <folder> <file>...: a mod folder holding those files.
mod() {
  local name=$1
  shift
  for path in "$@"; do
    file "$STAGING/$name/$path"
  done
}

mod "CLEO" cleo/readme.txt CLEO.asi bass.dll
mod "Modloader" modloader.asi modloader/modloader.ini
mod "Widescreen Fix" widescreen_fix.asi widescreen_fix.ini
mod "Sharper Roads" roads.txd roads_normal.txd
mod "Night Sky" nightsky.asi stars/stars.png
mod "Busy Streets" busy_streets.asi busy_streets.ini
mod "Classic Radio" radio.asi stations/classic.ogg
mod "Desert Bloom" desert_bloom.txd
mod "Mirror Fix" mirror_fix.asi
mod "Handling Tweaks" data/handling.cfg readme.txt

cat > "$STAGING/.samml_library.json" <<'EOF'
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
    "modloader-7c20": {
      "name": "Modloader",
      "files": [
        { "source": "modloader", "target": "modloader" },
        { "source": "modloader.asi", "target": "modloader.asi" }
      ]
    },
    "widescreen_fix-41d9": { "name": "Widescreen Fix" },
    "sharper_roads-b602": { "name": "Sharper Roads" },
    "night_sky-0e7a": { "name": "Night Sky" },
    "busy_streets-95c4": { "name": "Busy Streets" },
    "classic_radio-2d88": { "name": "Classic Radio" },
    "desert_bloom-c13e": { "name": "Desert Bloom" },
    "mirror_fix-6f05": { "name": "Mirror Fix" },
    "handling_tweaks-e47b": {
      "name": "Handling Tweaks",
      "files": [{ "source": "data/handling.cfg", "target": "data/handling.cfg" }]
    }
  }
}
EOF

cat > "$PROFILES/default.json" <<'EOF'
{
  "name": "Default",
  "mods": [
    { "id": "cleo-3a1f", "active": true },
    { "id": "modloader-7c20", "active": true },
    { "id": "widescreen_fix-41d9", "active": true },
    { "id": "sharper_roads-b602", "active": true },
    { "id": "night_sky-0e7a", "active": true },
    { "id": "busy_streets-95c4", "active": false },
    { "id": "classic_radio-2d88", "active": true },
    { "id": "handling_tweaks-e47b", "active": true }
  ]
}
EOF

cat > "$PROFILES/story_run.json" <<'EOF'
{
  "name": "Story Run",
  "mods": [
    { "id": "cleo-3a1f", "active": true },
    { "id": "modloader-7c20", "active": true },
    { "id": "widescreen_fix-41d9", "active": true },
    { "id": "mirror_fix-6f05", "active": true }
  ]
}
EOF

cat > "$PROFILES/desert_life.json" <<'EOF'
{
  "name": "Desert Life",
  "mods": [
    { "id": "cleo-3a1f", "active": true },
    { "id": "modloader-7c20", "active": true },
    { "id": "desert_bloom-c13e", "active": true },
    { "id": "busy_streets-95c4", "active": true },
    { "id": "night_sky-0e7a", "active": true }
  ]
}
EOF

# save <profile> <slot> <when>: a save in that slot of the profile, made then.
save() {
  mkdir -p "$PROFILES/$1/saves"
  head -c 2048 /dev/zero > "$PROFILES/$1/saves/GTASAsf$2.b"
  touch -d "$3" "$PROFILES/$1/saves/GTASAsf$2.b"
}

save default 1 "2026-12-18 21:40"
save default 2 "2026-12-20 19:05"
save default 5 "2026-12-21 22:17"
save story_run 1 "2026-12-12 18:30"
save desert_life 3 "2026-12-19 16:52"

# Files the Default profile kept from playing.
file "$PROFILES/default/game/cleo/cleo.log"
file "$PROFILES/default/game/modloader.log"

# A mod to add: as a folder, and the same as a .zip.
file "$DIR/downloads/Sunset Glow/sunset_glow.asi"
file "$DIR/downloads/Sunset Glow/textures/sky.txd"
(cd "$DIR/downloads" && python3 -I -m zipfile -c "Sunset Glow.zip" "Sunset Glow")

cat > "$DIR/bin/steam" <<'EOF'
#!/usr/bin/env bash
# A stand-in Steam client: starts a stand-in game, and stays open like Steam.
( sleep 3; exec -a 'Z:\games\Grand Theft Auto San Andreas\gta-sa.exe' sleep "${GAME_SECONDS:-30}" ) &
exec -a samml-stand-in-steam sleep 100000
EOF
chmod +x "$DIR/bin/steam"

APP="HOME=\"$H\" PATH=\"$DIR/bin:\$PATH\" target/release/samml"
cat <<EOF
Made a stand-in setup in $DIR.

From the repository's root folder, after cargo tauri build --no-bundle:
  The app, set up:   env -u XDG_CONFIG_HOME -u XDG_DATA_HOME $APP
  The setup screen:  env -u XDG_DATA_HOME XDG_CONFIG_HOME="$DIR/fresh" $APP

Stop the stand-in Steam afterwards with: pkill -f samml-stand-in-steam
EOF
