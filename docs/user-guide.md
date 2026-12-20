# rift-shell user guide

How to install rift-shell, build decks with it, and keep track of your
collection. For working on rift-shell itself, see
[development.md](development.md).

- [Getting started](#getting-started)
- [Features](#features)
- [Deck rules](#deck-rules)
- [Prices](#prices)
- [Syncing with Cloudflare D1](#syncing-with-cloudflare-d1)
- [Using rift-shell from AI tools (MCP)](#using-rift-shell-from-ai-tools-mcp)
- [Keys](#keys)
- [Commands](#commands)
- [Decklists](#decklists)
- [Deck codes](#deck-codes)
- [About the card data](#about-the-card-data)

## Getting started

### Install

Download the archive for your system from the
[releases page](https://github.com/Mercwri/rift-shell-rs/releases) and unpack
it. It holds the `rift-shell` program and a `data/cards.json` card data file.
Run `rift-shell` from inside the unpacked folder the first time, so it finds
the card data.

macOS blocks programs downloaded from the internet that aren't signed. Allow it
once in System Settings › Privacy & Security, or run
`xattr -d com.apple.quarantine rift-shell`.

To build it yourself instead, see
[development.md](development.md#building-from-source).

### First run

Type `:importcards` to load the card data into the local database. With no
path it looks in `data/cards.json` under the current directory, then for
`cards.json` in the app's data directory (below); or give one, e.g.
`:importcards ~/Downloads/cards.json` (Tab completes `.json` files). The last
file imported is remembered, so later re-imports work from any directory.
Re-running it is safe; it upserts by card code.

To pick up new cards and errata, `:updatecards` fetches the latest card data
from Riot's card gallery, saves it as `cards.json` in the app's data directory
and imports it.

### Where your data lives

The database lives in the user data directory:

| System | Folder |
|--------|--------|
| Linux | `~/.local/share/rift-shell/` |
| macOS | `~/Library/Application Support/rift-shell/` |
| Windows | `%APPDATA%\rift-shell\` |

Card art is downloaded from the URL in the card data as it's first shown, and
cached in its `images/` folder. Terminals with the kitty graphics protocol
(Ghostty, kitty) show the art as real images; others draw it in half-block
characters, as does `K` with the text laid over it. Set `RIFT_GRAPHICS=off` to
always use half-blocks.

### The interface

The interface follows Neovim conventions: a tabline, split windows with
winbars, a global statusline, a `:` command line with Tab completion, Vim
motions and counts, and treesitter-style highlighting of card text. Press `?`
for the keys in any view.

## Features

- **Library**: browse every card with relative line numbers, filter by domain, type, rarity, set, tag and energy/power/might, and search by name as you type. `gd` lists the selected card's champion cards (its legends, champion units and signature cards), and `Ctrl-O` jumps back. Alternate-art, signature and overnumbered printings are hidden until `P`, and `o` narrows the list to cards you own.
- **Card detail**: art beside the card's stats, with rules text highlighted: `[Keywords]`, `[Action]`/`[Reaction]`, numbers, reminder text, and the game's icons drawn as glyphs (`⑥` energy, `▲■●◆★✚` domain runes, `✦` any rune, `⚔` might, `↷` exhaust). `K` shows the art full size, with the card's text laid over it roughly where the printed card has it (`t` toggles it).
- **Deck window**: the open deck grouped into legend, chosen champion, units, spells, gear, battlefields, runes and sideboard, with legend/rune/battlefield counts and an energy chart. Rule breaks show as signs beside the cards involved, and `u`/`Ctrl-R` undo and redo edits.
- **Chosen champion**: the copy of a champion unit matching the legend that starts the game set aside. It counts toward the 40 and the copy limit but is kept apart: its own group, its own decklist section, and never drawn in sample hands. A matching champion unit becomes the chosen champion when there isn't one (including when you add the legend afterwards); other champion units are ordinary units.
- **Sideboard**: `s` adds a card to the sideboard and `S` removes one. A sideboard holds up to 10 main deck cards; they count toward the copy limit and must fit the legend's domains, but aren't part of the deck's size, curve or hands.
- **Deck rules**: a card that would break a rule (a 4th copy, a second legend, an off-domain card, another champion's signature card, a 13th rune…) isn't added, and the command line says why. See [Deck rules](#deck-rules).
- **Decks**: create, rename, clone, delete, import (a decklist file, a deck code, or either from the clipboard) and export (`.txt`, clipboard, a PNG image, a phone-sized PNG note of the decklist and the cards still missing from the collection, or a deck code).
- **Collection**: every printing with the copies you own, in one pane; `a`/`x` add and remove copies (`4a` adds four). With a deck open, each card the deck uses shows how many it needs (main deck and sideboard apart) and how many you're short, counted by name so any printing you own counts, and a summary line totals what's left to get; `m` lists just those cards. `f` narrows it with the library's filter picker, and quick entry (`i`) takes collector numbers as printed (`42`, `42a`, `300*`, `42x3`), so going through a set is a matter of typing numbers.
- **Assignments**: storage boxes (deck boxes, binders, any container) that track where your copies physically are. Boxes hold only copies you own and haven't put in another box, with no limit on size; an empty box is fine. A box can be linked to the deck it holds, then shows what the deck still needs from it, and `F` fills it from your free copies.
- **Prices**: each printing's TCGplayer market price, with a history and a price graph. See [Prices](#prices).
- **Analysis**: the main deck's cards by domain and its energy curve with each domain's cards stacked as its symbol in its colour (`■■` Calm, `★★` Chaos, so they read without colour; cards of two domains as `◈◈` Multi), the same curve for units, spells and gear with their averages, the power curve (power symbols against runes per domain), legality, the legend/champion/signature line-up, the hypergeometric odds of opening with a unit of 2 energy or less (at least one, at least one after a mulligan of 2, and each number of them), and sample opening hands with energy, power and might in columns and those early units marked `▶`. The PNG export draws the same domain charts, each domain's part filled with its own pattern (stripes, dots, hatching) as well as its colour.

## Deck rules

rift-shell checks the constructed deck rules:

- 1 champion legend. Its two domains are the deck's domains; every other card must be within them (Colorless cards always are).
- A main deck of at least 40 cards, including a chosen champion: a champion unit of the legend's champion.
- At most 3 copies of a card name, across all its printings and the sideboard. Runes are exempt.
- At most 3 signature cards in total, all of the legend's champion.
- A rune deck of exactly 12 runes, and exactly 3 battlefields with different names.
- No tokens.
- A sideboard of at most 10 cards, all main deck cards (no legends, runes or battlefields), following the same domain, copy, token and ban rules.
- No cards on the Constructed ban list, in the main deck, battlefields or sideboard.

Missing pieces (a short main deck, no legend yet) show as warnings; cards that break a rule show as errors.

The ban list is regular Constructed's from the [Rules Hub](https://playriftbound.com/en-us/rules-hub/) (2v2 Constructed's isn't covered). Banned cards are marked in the card panel.

## Prices

`:updateprices` records each printing's TCGplayer market price for the day (from [tcgcsv.com](https://tcgcsv.com)'s free daily copy of TCGplayer's prices), keeping one per day so they build up a history. Prices are recorded under the day's UTC date, and a second fetch the same day replaces that day's. They stay on each machine: sync doesn't copy them.

- The card panel shows the latest price and its change since the previous one.
- The collection gets a price column and the value of what you own, and with a deck open, roughly what the cards still to get cost (each at its cheapest printing).
- Analysis shows the deck's value and its change.
- `:sort price` (or `change`, the biggest movers since the previous prices, or `owned`, the most copies owned; `asc`/`desc` to flip) orders the library or the collection, and `:price 5+` (`0.5-2`, `-1`) filters the library by price. The library list gains a price column once there are prices, showing the change instead when sorted by it.
- `gp` (in the library or the collection) opens the selected card's price graph, after the Bloomberg Terminal's GP screen: its price over every day recorded, with the last price, the change over the period, the high, low and average.

A printing that only comes in foil (alternate arts, signatures) is priced in foil, marked as such. Tokens aren't listed on TCGplayer, so they have no price.

### From a shell

`rift-shell update-prices` records today's prices without opening the app; run it daily (e.g. from cron) to follow prices over time.

To fill in the past, `rift-shell backfill-prices` reads [tcgcsv's daily archives](https://tcgcsv.com) back to October 2025, when Riftbound singles were first listed. By default it takes one day a week (about 60 days, roughly 4 MB each to download, since each archive covers every game TCGplayer sells); `--daily` takes every day (about 1.6 GB in all), `--every N` every Nth, and `--from 2026-01-01` starts later. Days that already have prices are skipped, so it can be stopped and run again, and it never replaces what `:updateprices` recorded. Older days only have the sets that were out then. The change shown beside a price is since the previous day recorded, so between weekly days it's the change over the week.

## Syncing with Cloudflare D1

Decks can be kept in a [Cloudflare D1](https://developers.cloudflare.com/d1/) database and moved between machines, along with the collection (how many of each printing you own) and the storage boxes. Only these are synced. Cards come from the card data (`:importcards` on a new machine), and the session (the open deck, the last card file) stays with each machine.

1. Create the database, e.g. `rift-shell`, in the Cloudflare dashboard (Storage & Databases › D1) or with `wrangler d1 create rift-shell`.
2. Create an API token at <https://dash.cloudflare.com/profile/api-tokens> with the **Account › D1 › Edit** permission.
3. Run `rift-shell sync login` and paste the token (it isn't echoed). It finds the account and the database (`--database NAME` for another name, `--account ID` when the token reaches several accounts), runs a test query, and saves the connection to `sync.json` in the data directory, readable only by you. If `CLOUDFLARE_API_TOKEN` is set, it's used instead and not saved. `rift-shell sync logout` forgets it.

Then:

| Shell | In the app | |
|-------|------------|---|
| `rift-shell sync push` | `:push` | Make the database a copy of the local decks, collection and boxes |
| `rift-shell sync pull` | `:pull` | Make the local decks, collection and boxes a copy of the database's |
| `rift-shell sync status` | | What's connected, and who's ahead |

Sync copies the whole set of decks, collection and boxes one way; it doesn't merge. So nothing is lost by accident, each machine remembers which push it last synced with and what they looked like then:

- A push is refused if another machine has pushed since: pull first.
- A pull is refused if the local decks, collection or boxes have changed since the last sync (or there are any here that were never synced): push first.

`--force` (or `:push!` / `:pull!`) overrides the check. A pull also backs up the whole local database to `rift-shell.pre-pull.db` in the data directory before replacing them; only the latest backup is kept. A push goes in a single D1 batch request, which D1 runs as one transaction. A database last pushed by a version of rift-shell that didn't sync the collection or boxes has none, so pulling from it empties the local ones; the check above stops that unless they're unchanged since the last sync.

## Using rift-shell from AI tools (MCP)

`rift-shell mcp` runs a [Model Context Protocol](https://modelcontextprotocol.io) server, so Claude and other AI tools that speak MCP can search the cards, build and analyse decks, keep the collection up to date and sort it into storage boxes, as the Assignments view does, on the same database as the app. Ask, say, "build me a Fury/Chaos Jinx deck from the cards I own", "what does my Vex deck still need?" or "make a box for my Vex deck and fill it".

The AI tool starts the server itself. Point it at the `rift-shell` program with the argument `mcp`:

- **Claude Code**: `claude mcp add rift-shell -- /path/to/rift-shell mcp`
- **Claude Desktop**, and most other tools: add it to the tool's MCP settings (for Claude Desktop, `claude_desktop_config.json`):

  ```json
  {
    "mcpServers": {
      "rift-shell": { "command": "/path/to/rift-shell", "args": ["mcp"] }
    }
  }
  ```

Load the card data first (`:importcards` in the app). The server offers these tools:

| Tool | What it does |
|------|--------------|
| `search_cards` | Search by name, domain, type, rarity, set, champion, tag, energy/power/might, price, what a deck's legend allows, or what you own |
| `get_card` | One card in full: stats, text, tags, ban status, price, copies owned and its other printings |
| `list_decks` / `get_deck` | The decks with their value, or one deck's cards by section with prices and the rules it breaks |
| `create_deck` / `import_deck` | Start an empty deck, or save one from a decklist or deck code |
| `add_cards` / `remove_cards` | Change a deck's main part or sideboard; a copy that would break a rule isn't added, and the reply says why, as in the app |
| `rename_deck` / `delete_deck` | Rename or delete a deck |
| `export_deck` | A deck as a decklist or a deck code |
| `analyze_deck` / `draw_hand` | Energy and power curves by domain, legality, opening-hand odds and value; a sample hand |
| `get_collection` / `update_collection` | What you own, or what a deck still needs; set or change the copies owned |
| `price_history` | A printing's recorded prices |

Card text comes through with its icons spelled out: `[2]` is an energy cost, `[Fury]` a Fury rune, `[Any rune]` any rune, `[Might]` might and `[Exhaust]` exhausting the card.

The app and the server can run at the same time. New and changed decks show in the Decks view (`@`) when you next open it. The app keeps the deck that's open in memory, though, and saves all of it when you change it or quit, which would undo the AI tool's changes to that deck: close it (`:close`) while the AI works on it, and reopen it from the Decks view afterwards.

## Keys

`?` shows these in the app. A count before a motion repeats it (`5j`, `12G`), and before `a`/`x` adds or removes that many copies.

### Everywhere

| Key | Action |
|-----|--------|
| `:` | Command line (Tab completes commands and their arguments) |
| `?` / `F1` | Key help |
| `Tab` / `Shift-Tab`, `gt` / `gT` | Next / previous view |
| `!` `@` `#` `$` `%` | Library / Decks / Analysis / Collection / Assignments |
| `u` / `Ctrl-R` | Undo / redo a deck change |
| `ZZ` / `Ctrl-C` | Quit (decks are saved as you edit) |

### Library

| Key | Action |
|-----|--------|
| `j` `k` | Down / up |
| `gg` `G` | First / last line (with a count, that line) |
| `Ctrl-D` `Ctrl-U` / `Ctrl-F` `Ctrl-B` | Half page / page down and up |
| `/` | Search by name, filtering as you type (`Esc` restores the previous search) |
| `Esc` | Clear the search |
| `f` | Filter picker: domain, type, rarity and set columns (`h`/`l` columns, space toggles, `C` clears, Enter applies) |
| `C` | Clear all filters |
| `F` | Turn filters off and on |
| `P` | Show or hide alternate printings |
| `o` | Only cards in your collection (any printing; each printing with `P`) |
| `gd` | The selected card's champion cards |
| `Ctrl-O` | Back to where `gd` came from |
| `gp` | The selected card's price graph |
| `K` | The card's art, full size, with its text over it |
| `t` | In the `K` float: card text over the art on / off |
| `Ctrl-e` / `Ctrl-y` | Scroll the card text when it doesn't fit |
| `a` `+` `Enter` `Ctrl-A` | Add a copy to the open deck |
| `x` `-` `Del` `Backspace` `Ctrl-X` | Remove a copy |
| `s` / `S` | Add a copy to / remove one from the sideboard |
| `h` `l` / `Ctrl-W h` `Ctrl-W l` / `Ctrl-W w` | Focus the card list / deck window, or swap |

With the deck window focused, motions move through the deck and add/remove act on the entry under the cursor: on a sideboard entry they change the sideboard, and removing the chosen champion hands the role to another matching copy if there is one.

### Decks

| Key | Action |
|-----|--------|
| `j` `k` `gg` `G` | Move |
| `Enter` / `o` | Open the deck in the library (again: close it) |
| `n` | New deck |
| `r` | Rename |
| `c` | Clone |
| `x` / `D` | Delete (asks first) |
| `e` | Export |
| `i` | Import |
| `l` `h` / `Ctrl-W l` `Ctrl-W h` | Focus the deck preview / the deck list |
| `j` `k` `gg` `G` `Ctrl-D` `Ctrl-U` | With the preview focused, scroll it (▲▼ in its title show more above or below) |
| `Ctrl-E` `Ctrl-Y` | Scroll the preview from the list |

### Analysis

| Key | Action |
|-----|--------|
| `d` | Draw a sample 4-card opening hand (from the main deck, without the chosen champion) |

### Collection

| Key | Action |
|-----|--------|
| `j` `k` `gg` `G` `Ctrl-D` `Ctrl-U` | Move |
| `a` `+` `Ctrl-A` | Own one more copy (with a count, that many) |
| `x` `-` `Del` `Backspace` `Ctrl-X` | Own one fewer |
| `/` / `Esc` | Search by name or code / clear the search |
| `f` / `C` | Filter picker (domain, type, rarity, set) / clear it |
| `i` | Quick entry by collector number |
| `m` | Only the open deck's cards you're short of |
| `o` | Only cards you own |
| `gp` | The selected card's price graph |

The header totals what you've added since the app started, in copies and at the latest prices: `+9 copies, +$37.20 this session`. Copies taken out count against it, so a mistake put right cancels out, and filling a box with cards you didn't own yet counts too; a `:pull` doesn't. `:session` lists just the printings added this session, and `:session!` starts the tally over, say before opening the next pack. The tally lives only as long as the app is open.

The Deck, Side and Short columns count by card name: owning two standard Fury Runes and one alternate-art covers a deck's three. Deck counts the main deck (with the legend, chosen champion, battlefields and runes), Side the sideboard, and Short what's missing for both. The Box column counts copies in storage boxes; owned can't go below it.

**Quick entry** (`i`) asks for collector numbers as printed on the cards, in the set the filter picker chose (or any set, if a number is only in one): `42`, `42a`, `300*`, `R01`. `x3` after one adds three copies, a leading `-` removes them, and `SFD-42` names another set. Several can go on one line, separated by spaces. The prompt shows what the last line did and stays open for the next; Enter on an empty line ends it. A line with a mistake changes nothing and comes back to fix.

### Assignments

The box list is on the left, with an Unassigned row for copies in no box; the selected box's cards are on the right, with how many are in it (Box), in no box (Free) and owned (Own).

| Key | Action |
|-----|--------|
| `h` `l` `Enter` `Ctrl-W w` | Focus the box list / the cards |
| `j` `k` `gg` `G` | Move |
| `n` / `r` | New box / rename the box |
| `D` (`x` in the box list) | Delete the box; its cards become unassigned |
| `L` | Link the box to the deck it holds (`:link {deck}`; `:unlink` to undo) |
| `F` | Fill the box from its deck, with free copies of any printing |
| `a` `+` `Ctrl-A` | Put a copy in the box (with a count, that many) |
| `x` `-` `Del` `Ctrl-X` | Take a copy out of the box |
| `o` | Every card you own, to pick from / just the box's |
| `m` | Only the deck's cards the box is still missing |
| `/` `f` `C` `Esc` | Search / filter picker / clear filters / clear the search |

A box holds only free copies: every box together never holds more of a printing than the collection owns. To move cards between boxes, take them out of one and put them in the other.

## Commands

Commands can be abbreviated as in Vim (`:e`, `:w`, `:q`), and Up/Down recall earlier ones that start with what's typed.

| Command | Action |
|---------|--------|
| `:e[dit] {deck}` | Open a deck (completes deck names) |
| `:new [name]` | Create a deck and open it |
| `:clo[se]` | Close the open deck |
| `:w[rite]` / `:q[uit]` / `:wq` / `:x` | Save the open deck / quit |
| `:ren[ame] {name}` / `:cl[one] [name]` | Rename / copy the open deck |
| `:im[port] [file\|code]` | Import a decklist file or a deck code; with no argument, pick a `.txt` file here or the clipboard (a decklist or a code) |
| `:exp[ort] [txt\|clip\|png\|note\|code]` | Export the open deck; with no argument, pick a format |
| `:importc[ards] [path]` | Load card data |
| `:updatecards` | Fetch the latest card data from Riot and load it |
| `:updateprices` | Record today's prices |
| `:push` / `:pull` (`!` to force) | Sync with Cloudflare D1 |
| `:lib[rary]` / `:deck[s]` / `:ana[lysis]` / `:coll[ection]` / `:assign[ments]` (`:boxes`) | Switch view |
| `:link {deck}` / `:unl[ink]` | Link the selected box to a deck / unlink it |
| `:sess[ion]` / `:session!` | List what this session added to the collection, and its worth / start the tally over |
| `:se[arch] {text}` / `:noh[lsearch]` | Search by name / clear the search |
| `:fi[lter]` / `:nof[ilter]` | Open the filter picker / clear every filter (in the Collection and Assignments, theirs) |
| `:dom[ain] {domain}…` | Cards with any of these domains, e.g. `:domain fury mind` |
| `:pl[ayable]` | Cards the open deck's legend allows |
| `:ty[pe] {legend\|unit\|spell\|gear\|battlefield\|rune\|any}` | Filter by card type |
| `:rar[ity] {c\|u\|r\|e\|s\|any}…` | Filter by rarity, e.g. `:rarity e s` |
| `:sets {code}…` | Filter by set code, e.g. `:sets OGN SFD` |
| `:ta[g] {tag}` | Filter by tag, e.g. `:tag Ionia` (completes) |
| `:cha[mpion] {name}` | A champion's legends, units and signature cards (completes) |
| `:ene[rgy]` / `:pow[er]` / `:mig[ht] {n\|n-m\|n+\|-n}` | Filter by a stat, e.g. `:energy 2-4`; no argument clears it |
| `:price {n\|n-m\|n+\|-n}` | Filter by price in dollars, e.g. `:price 5+` |
| `:sort {price\|change\|owned} [asc\|desc]` | Order the library or the collection |
| `:print[ings]` | Show or hide alternate printings |
| `:lin[ks]` | Same as `gd` |
| `:dr[aw]` | Draw a sample hand |
| `:u[ndo]` / `:red[o]` | Undo / redo a deck change |
| `:h[elp]` | Key help |

## Decklists

Exports and imports use one `<qty> <code> <name>` line per card, under a `#` header for each part of the deck:

```text
# Legend
1 OGN-251/298 Jinx, Loose Cannon
# Champion
1 OGN-030/298 Jinx - Demolitionist
# Main Deck
2 OGN-030/298 Jinx - Demolitionist
…
# Battlefields
1 OGN-275/298 Altar to Unity
# Runes
6 OGN-007/298 Fury Rune
6 OGN-166/298 Chaos Rune
# Sideboard
2 OGN-004/298 Cleave
```

Imports also accept `<qty> <name>` lines (resolved to the card's standard printing, with `", "` or `" - "` between name and subtitle), `3x` quantities, and section headers ending in `:`, as other deck builders write them. Codes match case-insensitively. A `Champion` section sets the chosen champion and a `Sideboard` section fills the sideboard; without a champion section, one is chosen from the deck's champion units.

## Deck codes

Riftbound decks are shared as deck codes: one string such as `CMAAAAAAAAAACAQAAAVKMAIAAACAEAAA…`. `:import {code}` (or `i` with a code on the clipboard) imports one, named after its legend, and `:export code` copies the open deck's code to the clipboard (if there's no clipboard, the message shows the code).

rift-shell uses the same format as other Riftbound deck builders, so codes work in both directions. Sets known to deck codes are OGN, OGS, ARC, SFD, UNL, VEN and RAD; a code using a newer set says so.

## About the card data

The card data comes from [Riot's public card gallery](https://playriftbound.com/en-us/card-gallery/). The gallery has a few known errors, which rift-shell fixes when it loads the data:

- RAD-106 The Good Stuff is listed as Body; the printed card is Chaos.
- Some Radiance cards have no type or the wrong one (e.g. RAD-059 Supernova, a spell, is listed as a unit); rift-shell reads the type from the card image's description instead.
- 11 Radiance cards have no domains in the gallery. They're treated as fitting any deck until corrected.
- A card the gallery stops listing is kept, so decks holding it don't lose it: SFD-054 Jax - Unmatched dropped out in December 2026.

Gear shows both its own text and what it gives the unit it's attached to, as "Equipped unit: …" and "Might bonus +3".
