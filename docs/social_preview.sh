#!/usr/bin/env bash
# Makes docs/images/social_preview.png, the picture GitHub shows when the
# repository is linked: the icon, the name, and the "Default" profile from
# docs/images/profile.png, in the app's colours and fonts. Run it after
# retaking profile.png, then upload the picture in the repository's settings.
#
#   docs/social_preview.sh
#
# Needs ImageMagick (magick), rsvg-convert, and Python's fontTools with
# brotli, to turn the app's .woff2 fonts into the .ttf ImageMagick reads.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

for font in anton inter; do
  python3 -I -c 'import sys; from fontTools.ttLib import TTFont
f = TTFont(sys.argv[1]); f.flavor = None; f.save(sys.argv[2])' \
    "$ROOT/ui/fonts/$font.woff2" "$WORK/$font.ttf"
done

rsvg-convert -w 112 -h 112 "$ROOT/src-tauri/icons/icon.svg" -o "$WORK/icon.png"
# The header's sunset, faded into the black at its left and bottom.
rsvg-convert -w 760 -h 380 "$ROOT/ui/images/sunset.svg" -o "$WORK/sunset.png"
magick -size 760x380 gradient:white-black -level 0,45% "$WORK/down.png"
magick -size 380x760 gradient:white-black -rotate 90 -level 0,50% "$WORK/across.png"
magick "$WORK/down.png" "$WORK/across.png" -compose multiply -composite "$WORK/fade.png"
magick "$WORK/sunset.png" "$WORK/fade.png" -alpha off -compose copy_opacity -composite "$WORK/sunset.png"
magick "$ROOT/docs/images/profile.png" -resize 660x -bordercolor '#3a3a3a' -border 2 "$WORK/shot.png"

magick -size 1280x640 xc:'#050505' \
  "$WORK/sunset.png" -geometry +520+0 -compose over -composite \
  "$WORK/shot.png" -geometry +580+150 -composite \
  "$WORK/icon.png" -geometry +72+92 -composite \
  -font "$WORK/anton.ttf" -fill '#f2c14e' -pointsize 96 -annotate +204+178 'SAMML' \
  -fill '#ffffff' -pointsize 50 \
  -annotate +72+300 'SAN ANDREAS' -annotate +72+358 'MOD MANAGER' -annotate +72+416 'FOR LINUX' \
  -font "$WORK/inter.ttf" -fill '#b9bcc2' -pointsize 25 \
  -annotate +72+492 'Mods and saves in profiles for' \
  -annotate +72+526 'GTA: San Andreas on Steam.' \
  -annotate +72+560 'Play, and your game folder stays clean.' \
  -alpha off -depth 8 -strip "$ROOT/docs/images/social_preview.png"

echo "Made $ROOT/docs/images/social_preview.png"
