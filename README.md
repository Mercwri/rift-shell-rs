# rift-shell

A terminal deck builder for the Riftbound TCG, built with [ratatui](https://ratatui.rs).

![rift-shell demo](assets/demo.gif)

The interface follows Neovim conventions: a tabline, split windows with winbars, a global statusline, a `:` command line with Tab completion, Vim motions and counts, and treesitter-style highlighting of card text.

- **Build decks** with the deck rules checked as you go, a sideboard, undo, and import/export as decklists, deck codes or PNG images.
- **Browse every card** with filters, search, and the card art shown in the terminal.
- **Analyse decks**: energy and power curves by domain, opening-hand odds and sample hands.
- **Track your collection**, what each deck still needs, and which storage box your cards are in.
- **Follow prices** from TCGplayer, with a history and price graphs.
- **Use it from AI tools** like Claude over MCP: search cards, build and analyse decks, update the collection and sort cards into boxes.
- **Sync** decks, the collection and boxes between machines through Cloudflare D1.

## Quick start

Download the archive for your system from the [releases page](https://github.com/Mercwri/rift-shell-rs/releases), unpack it, and run `rift-shell` from inside the unpacked folder. Then type `:importcards` to load the card data, and `?` for the keys.

Or build it from source with Rust 1.93+:

```sh
cargo build --release
./target/release/rift-shell
```

## Documentation

- [User guide](docs/user-guide.md): installing, features, deck rules, prices, sync, keys and commands.
- [Development](docs/development.md): building, tests, CI and releases, the card data and how the code is laid out.

## License

MIT — see [LICENSE](LICENSE). The bundled Go fonts (`assets/fonts/`) are BSD-licensed; see `assets/fonts/LICENSE`.

Card text, names and art in `data/cards.json` (and the art it links to) belong to Riot Games and aren't covered by this license. rift-shell is unofficial, isn't endorsed by Riot Games, and uses Riot's card data under its ["Legal Jibber Jabber"](https://www.riotgames.com/en/legal) policy.
