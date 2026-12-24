#!/bin/sh
# Makes web/art/flags.webp, the sheet of flags beside the names, and web/flag-codes.mjs with the country of each cell.
#
#   scripts/flags.sh <the unpacked package flag-icons>      needs rsvg-convert and ImageMagick
#
# Cells of 32x24 pixels, 16 in a row, in the order of the codes: a flag of 28x20 with a dark edge, so that white ones stand out.
set -eu
package=$1
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
codes=$(node -e 'const list=JSON.parse(require("fs").readFileSync(process.argv[1]));console.log(list.filter(c=>c.iso || ["eu","xk"].includes(c.code)).map(c=>c.code).filter(c=>/^[a-z]{2}$/.test(c)).sort().join(" "))' "$package/country.json")
for code in $codes; do
    rsvg-convert -w 112 -h 84 "$package/flags/4x3/$code.svg" -o "$work/$code-large.png"
    magick "$work/$code-large.png" -filter Box -resize '28x20!' -bordercolor '#0000' -border 2 \
        \( +clone -alpha extract -morphology Dilate Square:1 -background '#101010' -alpha shape -channel A -evaluate multiply 0.8 +channel \) \
        +swap -composite "$work/$code.png"
done
(cd "$work" && magick montage $(for code in $codes; do echo "$code.png"; done) -background '#0000' -tile 16x16 -geometry 32x24+0+0 sheet.png)
magick "$work/sheet.png" -strip -dither None -colors 255 -define webp:lossless=true -define webp:method=6 "$root/web/art/flags.webp"
{
    echo '// Made by scripts/flags.sh: the countries in the order of their flags in art/flags.webp.'
    echo "export const FLAG_CODES='$(echo "$codes" | tr a-z A-Z)'.split(' ');"
} > "$root/web/flag-codes.mjs"
{
    echo 'flags.webp is made from the 4x3 flags of flag-icons, https://github.com/lipis/flag-icons'
    echo "(version $(node -p 'JSON.parse(require("fs").readFileSync(process.argv[1])).version' "$package/package.json")), with scripts/flags.sh."
    echo
    cat "$package/LICENSE"
} > "$root/web/art/flags-license.txt"
