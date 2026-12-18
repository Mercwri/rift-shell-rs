# Developing rift-shell

How rift-shell is built, tested, released and laid out. For using it, see the
[user guide](user-guide.md).

rift-shell is a port of [`innovade-rs`](../../innovade-rs) (a Gundam Card Game
deck builder), with the game rules, card data and analysis reworked for
Riftbound.

## Building from source

Requires Rust 1.93+ (edition 2024).

```sh
cargo build --release
./target/release/rift-shell
```

Run it from the repository root so `:importcards` finds `data/cards.json`.

## Tests

```sh
cargo test
```

| Suite | What it covers |
|-------|----------------|
| Unit tests (in `src/`) | Models, deck rules, deck codes, the store, sync against a local SQLite stand-in, price matching |
| `tests/app.rs` | Headless end-to-end tests driving the UI with key presses |
| `tests/catalog.rs` | Checks the card model against the real card data |

Tests that write files use a fresh folder in the system temp directory and
must close any database before deleting it: Windows won't delete open files.

## CI and releases

`.github/workflows/build.yml` runs on pushes to `master`, pull requests, `v*`
tags and by hand. It tests and builds release binaries for:

| Runner | Target | Tests |
|--------|--------|-------|
| ubuntu-latest | `x86_64-unknown-linux-gnu` | yes |
| macos-latest | `aarch64-apple-darwin` | yes |
| macos-latest | `x86_64-apple-darwin` (cross-compiled) | no |
| windows-latest | `x86_64-pc-windows-msvc` | yes |

Each build uploads an archive (`.tar.gz`, or `.zip` on Windows) holding the
binary, `README.md`, `LICENSE` and `data/cards.json` as a workflow artifact.

To publish a release, push a tag:

```sh
git tag v0.1.0
git push origin v0.1.0
```

The workflow then creates a GitHub release with the four archives attached and
generated release notes. The macOS binaries aren't signed.

## The README demo

`assets/demo.gif` is recorded with [VHS](https://github.com/charmbracelet/vhs)
from the script in `demo/demo.tape`:

```sh
brew install vhs gifsicle   # vhs brings ttyd and ffmpeg
demo/record.sh
```

The tape is a quick reel of the core features: the library (search, card
art, the filter picker), picking a deck, importing a decklist from the `i`
menu, exporting it as a deck image, and its analysis with sample hands.

`record.sh` builds the release binary, runs the tape and compresses the result
into `assets/demo.gif`. The app runs with `HOME` set to `target/demo/home`, so
each recording starts from an empty database and leaves your own decks alone.
Off camera it imports the card data and two of the decks in `demo/decks/`; the
third, `Jinx Aggro.txt`, is copied into `target/demo/work` (the app's working
directory, where the exported image lands) to be imported on camera. The card
art cache is kept between runs; when it's empty, `record.sh` records a
throwaway take first to fill it, so the export finishes on cue. VHS's terminal
has no kitty graphics, so the tape sets `RIFT_GRAPHICS=off` and the art is
drawn in half-blocks.

To change the demo, edit the visible part of the tape (after `Show`) and run
`record.sh` again.

## Card data

`data/cards.json` is a snapshot of [Riot's public card gallery](https://playriftbound.com/en-us/card-gallery/), fetched by rift-shell itself (`src/gallery.rs`). `rift-shell update-cards [file]` refreshes it into `data/cards.json` (or `file`); this is how the repository's snapshot is updated. In the app, `:updatecards` saves to the data directory instead.

The snapshot holds one record per printing, normalized but otherwise as Riot has it. Fetching is defensive: it retries, and refuses a malformed or repeated page, conflicting records, a total that changes mid-fetch, a result much smaller than before, or a missing set, leaving the old data in place. A card the gallery stops listing is carried forward from the previous snapshot: SFD-054 Jax - Unmatched dropped out of the feed in December 2026.

Riot's gallery has errors, which rift-shell works around when the data is loaded, so the snapshot stays faithful to Riot and the fixes survive every refresh:

- **Corrections.** `assets/corrections.json` replaces a card's domains or types where Riot's are wrong, with the reason. RAD-106 The Good Stuff is listed as Body; the printed card is Chaos.
- **Types.** Some Radiance cards have no `type`, or the wrong one (e.g. RAD-059 Supernova, a spell, is listed as a unit). Types are taken from the image's alt text ("Riftbound Spell: …"), which matches the rules text, falling back to the `type` field. The alt text also carries dual types like "Unit, Gear".
- **Domains.** 11 Radiance cards have no domains in the feed. They're treated as fitting any deck until corrected.
- **Champions.** Legends and signature cards are tied to their champion by the tag that names a champion unit (e.g. Loose Cannon's "Jinx").
- **Equipment.** A gear's own text and what it gives the unit it's attached to (its "effect", which speaks as that unit, and its might bonus) are separate in the feed. Both are kept; the card panel shows them as "Equipped unit: …" and "Might bonus +3".

## Ban list

The ban list is regular Constructed's from the [Rules Hub](https://playriftbound.com/en-us/rules-hub/) (2v2 Constructed's isn't covered), kept in `assets/banlist.json` by card name so it covers every printing. When Riot updates the list, edit the file and its `updated` date; a test checks every name matches a card in the data.

## Prices

Prices come from [tcgcsv.com](https://tcgcsv.com)'s free daily copy of TCGplayer's prices (`src/prices.rs`). TCGplayer lists each set as a "group" whose abbreviation is the set's code, and each printing as a product whose `Number` is the collector number as printed, so a product matches the card whose code is `{SET}-{Number}`. A code two products claim is left out rather than guessed at.

Past prices come from tcgcsv's daily 7z archives (`src/prices/backfill.rs`), read in memory: only the entries for Riftbound's groups are extracted.

## Sync

`src/sync.rs` mirrors whole states between the local SQLite database and a Cloudflare D1 database over Cloudflare's REST API: a push makes the remote a copy of the local decks, collection and boxes, a pull the reverse. Each machine keeps, in its session table, the remote version it last synced with and a fingerprint of its data then; those two values drive the conflict checks described in the [user guide](user-guide.md#syncing-with-cloudflare-d1). A push is one D1 batch (one transaction), with multi-row inserts kept under D1's 100-parameter limit. Tests stand in a local SQLite database for D1 through the `Remote` trait.

## Deck codes

The format is [Piltover Archive's](https://www.npmjs.com/package/@piltoverarchive/riftbound-deck-codes), used by other deck builders, which adapts Riot's Legends of Runeterra deck codes: base32 of a header byte, then each card count's cards grouped by set and variant, the sideboard, and the chosen champion. rift-shell reads versions 1 to 6 and writes the oldest version that holds the deck, so its codes match the reference library's. Sets known to deck codes are OGN, OGS, ARC, SFD, UNL, VEN and RAD; supporting a new set means adding it there.

## Layout

| Path | Contents |
|------|----------|
| `src/main.rs` | Shell commands, terminal setup and the event loop |
| `src/gallery.rs` | Fetching the card data from Riot's card gallery |
| `src/models/` | Cards, the card data snapshot and its corrections, the ban list, decks, deck codes, filters, the deck rules, the collection and storage boxes |
| `src/store/` | SQLite store (`rusqlite`), embedded migrations, card data importer |
| `src/mcp/` | `rift-shell mcp`: the MCP server (JSON-RPC over stdio) and its tools |
| `src/sync.rs` | Syncing decks, the collection and boxes with Cloudflare D1 over its REST API |
| `src/prices.rs`, `src/prices/` | Today's prices, and backfilling past ones from archives |
| `src/stats.rs` | Energy curves by domain, power and runes by domain, opening-hand odds, sample hands |
| `src/ui/app.rs` | The root: views, open deck, undo, tabline, statusline, key chords and counts |
| `src/ui/cmdline.rs`, `commands.rs` | The command line (editing, history, completion menu) and the ex commands |
| `src/ui/library/`, `decks/`, `analysis.rs`, `collection.rs`, `assignments.rs` | The five views |
| `src/ui/deckview.rs` | The deck window shared by the library and the deck list |
| `src/ui/syntax.rs` | Card-text highlighting, icon glyphs and span-aware word wrapping |
| `src/ui/theme.rs`, `widgets.rs` | Highlight groups (Bloomberg Terminal colours) and window primitives |
| `assets/` | The PNG export fonts, the card data corrections and the ban list, compiled into the binary |
| `assets/corrections.json` | Corrections to Riot's card data |
| `assets/banlist.json` | The Constructed ban list |
| `data/cards.json` | The card data snapshot |
| `tests/app.rs` | Headless end-to-end tests driving the UI with key presses |
| `tests/catalog.rs` | Checks the card model against the real card data |
| `.github/workflows/build.yml` | CI builds and releases |

## Architecture

The UI is Elm-style: components handle keys and messages and return a `Cmd`, and background work (database queries, art downloads, exports, price and card updates) runs on worker threads that report back with a `Msg`.

The TUI draws everything through ratatui, which drops control characters from text, so card text and deck names can't inject terminal escapes there. The shell commands in `src/main.rs` print with `println!`/`eprintln!` directly.

The MCP server (`src/mcp/`) is a small hand-written JSON-RPC 2.0 loop over stdin and stdout, with no async runtime: it reads a message per line and answers it in turn, and `Server::handle` takes and returns `serde_json` values, so the tests drive it without a process. Its tools call the store and the same rules, stats, import and export code as the app; `add_cards` refuses a copy with the same check as the library's `a`. It opens the app's database, and both connections wait up to 5 seconds for the other's writes (`busy_timeout`). A failed tool call is a result with `isError` set, which the model can read and act on; only malformed requests and unknown tools are JSON-RPC errors.
