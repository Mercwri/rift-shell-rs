#!/usr/bin/env bash
# Records the README demo GIF (assets/demo.gif) from demo/demo.tape.
#
# Needs vhs (brings ttyd and ffmpeg) and gifsicle:
#   brew install vhs gifsicle
#
# The app runs with HOME pointed at target/demo/home, so it starts from an
# empty database and never touches your own decks. The art cache there is
# kept between runs; the database is not. It runs from target/demo/work, so
# the deck image it exports lands there.
set -euo pipefail
cd "$(dirname "$0")/.."

for tool in vhs gifsicle; do
  command -v "$tool" >/dev/null || { echo "missing $tool: brew install vhs gifsicle" >&2; exit 1; }
done

cargo build --release

home=target/demo/home
data="$home/Library/Application Support/rift-shell"   # macOS
[[ "$(uname)" == Darwin ]] || data="$home/.local/share/rift-shell"
mkdir -p "$data"
rm -f "$data"/rift-shell.db*

# Exports land here; the deck to import on camera waits here.
rm -rf target/demo/work
mkdir -p target/demo/work
cp "demo/decks/Jinx Aggro.txt" target/demo/work/

# The first take downloads the card art it shows, which slows the deck
# image export past its cue; record once to fill the cache, then for real.
if [[ ! -d "$data/images" ]]; then
  echo "warming the art cache..."
  vhs -q demo/demo.tape
  rm -f "$data"/rift-shell.db*
  rm -f target/demo/work/*.png
fi

vhs demo/demo.tape
gifsicle -O3 --lossy=40 --colors 256 target/demo/demo.gif -o assets/demo.gif
ls -lh assets/demo.gif
