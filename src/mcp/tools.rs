//! The MCP tools: their schemas, and what each does with the store.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use super::text::{plain, range, title};
use crate::models::deckcode::{CodeDeck, encode};
use crate::models::{
    Board, Card, CardFilter, CardQuery, CardType, Deck, DeckValue, Delta, Domain, Rarity,
    SortField, SortOrder, StorageBox, ValidationResult, Zone, boxed_totals, chosen_champion,
    domain_identity, fill_plan, free_copies, legend, settle_champion, settle_tokens, validate_deck,
};
use crate::stats::{self, Segment};
use crate::store::Store;
use crate::ui::decks::export::{deck_sections, format_deck_list};
use crate::ui::decks::import::import_deck;

/// Most cards one search returns.
const SEARCH_MAX: i64 = 100;
const SEARCH_DEFAULT: i64 = 20;
/// Cards in an opening hand.
const HAND: usize = 4;

/// Every tool's definition, for `tools/list`.
pub fn list() -> Vec<Value> {
    let card = json!({
        "type": "string",
        "description": "A card's printed code (e.g. \"OGN-030/298\", or \"OGN-030\") or its name (e.g. \"Jinx - Demolitionist\")",
    });
    let deck = json!({
        "type": "string",
        "description": "A deck's name (or the start of it, if only one deck matches) or id",
    });
    let board = json!({
        "type": "string",
        "enum": ["main", "sideboard"],
        "default": "main",
        "description": "main: the legend, main deck, battlefields and runes. sideboard: up to 10 main deck cards swapped in between games",
    });
    let storage_box = json!({
        "type": "string",
        "description": "A storage box's name (or the start of it, if only one box matches) or id",
    });
    let quantity = json!({ "type": "integer", "minimum": 1, "maximum": 12, "default": 1 });
    let stat = |what: &str| {
        json!({
            "type": ["string", "integer", "object"],
            "description": format!("{what}: a number (exactly), or a range: \"2-4\", \">=5\" (5 or more), \"<=3\" (3 or less), or {{\"min\": 2, \"max\": 4}}"),
        })
    };
    let names =
        |kinds: Vec<&str>| json!({ "type": "array", "items": { "type": "string", "enum": kinds } });
    vec![
        tool(
            "search_cards",
            "Search cards",
            "Searches the card data. Every criterion is optional and they combine; with none, lists every card. Returns the total matching and a page of cards with their stats and rules text. Only standard printings are listed unless all_printings is set.",
            json!({
                "query": { "type": "string", "description": "Text in the card's name" },
                "domains": names(Domain::KNOWN.iter().map(Domain::as_str).collect()),
                "types": names(CardType::KNOWN.iter().map(CardType::as_str).collect()),
                "rarities": names(Rarity::KNOWN.iter().map(Rarity::as_str).collect()),
                "sets": { "type": "array", "items": { "type": "string" }, "description": "Set codes, e.g. [\"OGN\", \"SFD\"]" },
                "champion": { "type": "string", "description": "A champion's legends, champion units and signature cards, e.g. \"Jinx\"" },
                "tag": { "type": "string", "description": "A tag: a region, trait or champion name, e.g. \"Ionia\"" },
                "energy": stat("Energy cost"),
                "power": stat("Power cost"),
                "might": stat("Might"),
                "price": stat("Latest market price in whole US dollars"),
                "playable_in": { "type": "string", "description": "Only cards this deck's legend allows (by domain)" },
                "owned": { "type": "boolean", "description": "Only cards in the collection" },
                "all_printings": { "type": "boolean", "description": "Include alternate-art, signature and overnumbered printings" },
                "sort": { "type": "string", "enum": ["code", "name", "energy", "power", "might", "rarity", "price", "owned"], "default": "code" },
                "descending": { "type": "boolean" },
                "limit": { "type": "integer", "minimum": 1, "maximum": SEARCH_MAX, "default": SEARCH_DEFAULT },
                "offset": { "type": "integer", "minimum": 0, "default": 0 },
            }),
            &[],
            Hint::ReadOnly,
        ),
        tool(
            "get_card",
            "Get a card",
            "Everything about one card: stats, rules text, tags, champion, ban status, latest price, copies owned, which storage boxes hold them, and its other printings.",
            json!({ "card": card }),
            &["card"],
            Hint::ReadOnly,
        ),
        tool(
            "list_decks",
            "List decks",
            "Every saved deck, most recently changed first, with its legend, domains, card counts, whether it's legal and its value in US dollars at the latest prices.",
            json!({}),
            &[],
            Hint::ReadOnly,
        ),
        tool(
            "get_deck",
            "Get a deck",
            "A deck's cards by section (legend, champion, main deck, battlefields, runes, sideboard, tokens), its counts, every rule it breaks, its total value in US dollars and each printing's price.",
            json!({ "deck": deck }),
            &["deck"],
            Hint::ReadOnly,
        ),
        tool(
            "create_deck",
            "Create a deck",
            "Creates an empty deck. Add a legend first: it sets the deck's domains.",
            json!({ "name": { "type": "string" } }),
            &["name"],
            Hint::Writes,
        ),
        tool(
            "import_deck",
            "Import a deck",
            "Saves a new deck from a decklist or a deck code. A decklist has one \"<qty> <code or name>\" line per card under section headers such as \"# Legend\", \"# Champion\", \"# Main Deck\", \"# Battlefields\", \"# Runes\" and \"# Sideboard\" (\"Legend:\" style headers and \"3x\" quantities work too). Without a name, the deck is named after its legend. The deck is saved even if it breaks rules; get_deck lists them.",
            json!({
                "decklist": { "type": "string", "description": "The decklist text, or a deck code" },
                "name": { "type": "string" },
            }),
            &["decklist"],
            Hint::Writes,
        ),
        tool(
            "add_cards",
            "Add cards to a deck",
            "Adds copies of a card to a deck, one at a time, as the app does: a copy that would itself break a rule (a 4th copy, an off-domain card, a 13th rune...) isn't added, and the result says why. A champion unit matching the legend becomes the chosen champion when there isn't one.",
            json!({ "deck": deck, "card": card, "quantity": quantity, "board": board }),
            &["deck", "card"],
            Hint::Writes,
        ),
        tool(
            "remove_cards",
            "Remove cards from a deck",
            "Removes copies of a card from a deck's main part or sideboard.",
            json!({ "deck": deck, "card": card, "quantity": quantity, "board": board }),
            &["deck", "card"],
            Hint::Writes,
        ),
        tool(
            "rename_deck",
            "Rename a deck",
            "Renames a deck.",
            json!({ "deck": deck, "name": { "type": "string" } }),
            &["deck", "name"],
            Hint::Writes,
        ),
        tool(
            "delete_deck",
            "Delete a deck",
            "Deletes a deck for good. Storage boxes linked to it are unlinked.",
            json!({ "deck": deck }),
            &["deck"],
            Hint::Destructive,
        ),
        tool(
            "export_deck",
            "Export a deck",
            "A deck as a decklist (the format import_deck reads) or as a deck code, the string other Riftbound deck builders share decks with.",
            json!({
                "deck": deck,
                "format": { "type": "string", "enum": ["decklist", "code"], "default": "decklist" },
            }),
            &["deck"],
            Hint::ReadOnly,
        ),
        tool(
            "analyze_deck",
            "Analyse a deck",
            "The main deck's energy curve (overall, by domain and by card type), the power its cards cost against the runes of each domain, legality, the odds of an opening hand holding a unit of 2 energy or less (with and without a mulligan), and its value at the latest prices.",
            json!({ "deck": deck }),
            &["deck"],
            Hint::ReadOnly,
        ),
        tool(
            "draw_hand",
            "Draw a sample hand",
            "Draws a random opening hand from the main deck, leaving out the chosen champion, which starts the game set aside.",
            json!({
                "deck": deck,
                "count": { "type": "integer", "minimum": 1, "maximum": 40, "default": HAND },
            }),
            &["deck"],
            Hint::ReadOnly,
        ),
        tool(
            "get_collection",
            "Get the collection",
            "The printings owned and how many of each. With a deck, instead what the deck uses against what's owned, counted by card name so any printing counts, and how many are still to get.",
            json!({ "deck": deck }),
            &[],
            Hint::ReadOnly,
        ),
        tool(
            "update_collection",
            "Update the collection",
            "Changes how many copies of a printing are owned: set an exact count, or add (or, negative, remove) some. Copies in storage boxes can't be removed this way.",
            json!({
                "card": card,
                "set": { "type": "integer", "minimum": 0, "description": "Own exactly this many" },
                "add": { "type": "integer", "description": "Own this many more (negative: fewer)" },
            }),
            &["card"],
            Hint::Writes,
        ),
        tool(
            "list_boxes",
            "List storage boxes",
            "Every storage box (a deck box, binder or any container holding owned cards), oldest first, with the deck it holds if any, how many copies are in it and, for a box holding a deck, how many of the deck's cards it still lacks. Also counts the copies owned but in no box (unassigned).",
            json!({}),
            &[],
            Hint::ReadOnly,
        ),
        tool(
            "get_box",
            "Get a storage box",
            "The printings in a storage box and how many of each. For a box holding a deck, also what the deck uses against what's in the box, counted by card name so any printing counts, and how many are still missing. Without a box, the copies owned but in no box.",
            json!({ "box": storage_box }),
            &[],
            Hint::ReadOnly,
        ),
        tool(
            "create_box",
            "Create a storage box",
            "Creates an empty storage box. Names are unique, ignoring case. With a deck, the box holds that deck (fill_box then fills it).",
            json!({ "name": { "type": "string" }, "deck": deck }),
            &["name"],
            Hint::Writes,
        ),
        tool(
            "rename_box",
            "Rename a storage box",
            "Renames a storage box.",
            json!({ "box": storage_box, "name": { "type": "string" } }),
            &["box", "name"],
            Hint::Writes,
        ),
        tool(
            "delete_box",
            "Delete a storage box",
            "Deletes a storage box. Its copies stay in the collection, unassigned.",
            json!({ "box": storage_box }),
            &["box"],
            Hint::Destructive,
        ),
        tool(
            "link_box",
            "Link a box to a deck",
            "Names the deck a storage box holds, or, without a deck, unlinks it. The box's cards don't change.",
            json!({ "box": storage_box, "deck": deck }),
            &["box"],
            Hint::Writes,
        ),
        tool(
            "put_in_box",
            "Put cards in a box",
            "Changes how many copies of a printing are in a storage box: set an exact count, or add (or, negative, take out) some. Every box together holds no more copies of a printing than are owned, so only unassigned copies can go in; a printing not owned at all is counted owned as it goes in, as the app does. Copies taken out become unassigned.",
            json!({
                "box": storage_box,
                "card": card,
                "set": { "type": "integer", "minimum": 0, "description": "Have exactly this many in the box" },
                "add": { "type": "integer", "description": "Put this many more in (negative: take out)" },
            }),
            &["box", "card"],
            Hint::Writes,
        ),
        tool(
            "fill_box",
            "Fill a box from its deck",
            "Moves unassigned copies into a storage box until it holds what its deck uses, the deck's own printings first, then any other printing of the same card. What isn't owned, or is in other boxes, is left missing and listed.",
            json!({ "box": storage_box }),
            &["box"],
            Hint::Writes,
        ),
        tool(
            "price_history",
            "Price history",
            "A printing's TCGplayer market price on every day recorded, in US dollars. Prices are only there once the app has fetched them (:updateprices).",
            json!({ "card": card }),
            &["card"],
            Hint::ReadOnly,
        ),
    ]
}

enum Hint {
    ReadOnly,
    Writes,
    Destructive,
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    hint: Hint,
) -> Value {
    let (read_only, destructive, idempotent) = match hint {
        Hint::ReadOnly => (true, false, true),
        Hint::Writes => (false, false, false),
        Hint::Destructive => (false, true, true),
    };
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": idempotent,
            "openWorldHint": false,
        },
    })
}

/// Runs a tool; `None` if there's no tool by that name.
pub fn call(store: &mut Store, name: &str, args: &Value) -> Option<Result<Value>> {
    let a = Args(args);
    Some(match name {
        "search_cards" => search_cards(store, &a),
        "get_card" => get_card(store, &a),
        "list_decks" => list_decks(store),
        "get_deck" => find_deck(store, &a).map(|d| deck_json(store, &d)),
        "create_deck" => create_deck(store, &a),
        "import_deck" => import(store, &a),
        "add_cards" => add_cards(store, &a),
        "remove_cards" => remove_cards(store, &a),
        "rename_deck" => rename_deck(store, &a),
        "delete_deck" => delete_deck(store, &a),
        "export_deck" => export_deck(store, &a),
        "analyze_deck" => analyze_deck(store, &a),
        "draw_hand" => draw_hand(store, &a),
        "get_collection" => get_collection(store, &a),
        "update_collection" => update_collection(store, &a),
        "price_history" => price_history(store, &a),
        "list_boxes" => list_boxes(store),
        "get_box" => get_box(store, &a),
        "create_box" => create_box(store, &a),
        "rename_box" => rename_box(store, &a),
        "delete_box" => delete_box(store, &a),
        "link_box" => link_box(store, &a),
        "put_in_box" => put_in_box(store, &a),
        "fill_box" => fill_box(store, &a),
        _ => return None,
    })
}

/// A tool call's arguments.
struct Args<'a>(&'a Value);

impl Args<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    fn str(&self, key: &str) -> Result<Option<&str>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_str()
                .map(Some)
                .ok_or_else(|| anyhow!("{key} must be text")),
        }
    }

    fn required(&self, key: &str) -> Result<&str> {
        self.str(key)?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow!("{key} is required"))
    }

    fn int(&self, key: &str) -> Result<Option<i64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_i64()
                .map(Some)
                .ok_or_else(|| anyhow!("{key} must be a whole number")),
        }
    }

    fn bool(&self, key: &str) -> Result<bool> {
        match self.get(key) {
            None => Ok(false),
            Some(v) => v
                .as_bool()
                .ok_or_else(|| anyhow!("{key} must be true or false")),
        }
    }

    fn list(&self, key: &str) -> Result<Vec<String>> {
        match self.get(key) {
            None => Ok(Vec::new()),
            Some(Value::String(s)) => Ok(vec![s.clone()]),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| anyhow!("{key} must be a list of text"))
                })
                .collect(),
            Some(_) => bail!("{key} must be a list of text"),
        }
    }

    fn quantity(&self) -> Result<i32> {
        let n = self.int("quantity")?.unwrap_or(1);
        if !(1..=12).contains(&n) {
            bail!("quantity must be 1 to 12");
        }
        Ok(n as i32)
    }

    fn board(&self) -> Result<Board> {
        match self.str("board")?.unwrap_or("main") {
            "main" => Ok(Board::Main),
            "sideboard" => Ok(Board::Sideboard),
            other => bail!("board must be main or sideboard, not {other}"),
        }
    }
}

/// The known value of `E` named `name`, ignoring case.
fn known<E: Clone>(all: &[E], as_str: fn(&E) -> &str, what: &str, name: &str) -> Result<E> {
    all.iter()
        .find(|e| as_str(e).eq_ignore_ascii_case(name.trim()))
        .cloned()
        .ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(as_str).collect();
            anyhow!("unknown {what} {name}: one of {}", names.join(", "))
        })
}

// ── Cards ──────────────────────────────────────────────────────────────

/// The code of the card `card` names: a code, else a name.
fn resolve_card(store: &Store, card: &str) -> Result<String> {
    let card = card.trim();
    if let Some(code) = store.find_card_code(card)? {
        return Ok(code);
    }
    if let Some(code) = store.find_card_by_name(card)? {
        return Ok(code);
    }
    if store.count_cards(&CardFilter::default())? == 0 {
        bail!("no cards are loaded yet: run :importcards in rift-shell first");
    }
    bail!("no card {card}: search_cards finds cards by part of their name")
}

fn load_card(store: &Store, card: &str) -> Result<Card> {
    let code = resolve_card(store, card)?;
    store
        .get_card(&code)?
        .ok_or_else(|| anyhow!("no card {code}"))
}

fn dollars(cents: i64) -> f64 {
    cents as f64 / 100.0
}

/// A card in a list: what a model needs to judge it.
fn card_summary(card: &Card) -> Value {
    let mut v = Map::new();
    v.insert("code".into(), json!(card.public_code));
    v.insert("name".into(), json!(card.display_name));
    v.insert("type".into(), json!(card.type_line()));
    v.insert(
        "domains".into(),
        json!(card.domains.iter().map(Domain::as_str).collect::<Vec<_>>()),
    );
    for (key, stat) in [
        ("energy", card.energy),
        ("power", card.power),
        ("might", card.might),
        ("might_bonus", card.might_bonus),
    ] {
        if let Some(n) = stat {
            v.insert(key.into(), json!(n));
        }
    }
    v.insert("rarity".into(), json!(card.rarity.as_str()));
    v.insert("set".into(), json!(card.set.id));
    if let Some(c) = &card.champion {
        v.insert("champion".into(), json!(c));
    }
    v.insert("text".into(), json!(plain(&card.text)));
    if !card.effect.is_empty() {
        v.insert("equipped_unit".into(), json!(plain(&card.effect)));
    }
    if card.is_banned() {
        v.insert("banned".into(), json!(true));
    }
    if let Some(p) = &card.price {
        v.insert("price_usd".into(), json!(dollars(p.cents)));
    }
    Value::Object(v)
}

fn search_cards(store: &Store, a: &Args) -> Result<Value> {
    let mut f = CardFilter {
        name: a.str("query")?.unwrap_or_default().trim().to_string(),
        champion: a.str("champion")?.unwrap_or_default().trim().to_string(),
        tag: a.str("tag")?.unwrap_or_default().trim().to_string(),
        owned: a.bool("owned")?,
        all_printings: a.bool("all_printings")?,
        exclude_tokens: false,
        ..Default::default()
    };
    for d in a.list("domains")? {
        f.domains
            .push(known(Domain::KNOWN, Domain::as_str, "domain", &d)?);
    }
    for t in a.list("types")? {
        f.types
            .push(known(CardType::KNOWN, CardType::as_str, "type", &t)?);
    }
    for r in a.list("rarities")? {
        f.rarities
            .push(known(Rarity::KNOWN, Rarity::as_str, "rarity", &r)?);
    }
    let sets: Vec<String> = store.get_all_sets()?.into_iter().map(|s| s.code).collect();
    for s in a.list("sets")? {
        let s = s.trim().to_uppercase();
        if !sets.contains(&s) {
            bail!("unknown set {s}: one of {}", sets.join(", "));
        }
        f.set_codes.push(s);
    }
    let bounds = |key: &str| -> Result<(Option<i32>, Option<i32>)> {
        a.get(key).map_or(Ok((None, None)), |v| {
            range(v).map_err(|e| anyhow!("{key}: {e}"))
        })
    };
    (f.min_energy, f.max_energy) = bounds("energy")?;
    (f.min_power, f.max_power) = bounds("power")?;
    (f.min_might, f.max_might) = bounds("might")?;
    let (lo, hi) = bounds("price")?;
    (f.min_price, f.max_price) = (
        lo.map(|d| i64::from(d) * 100),
        hi.map(|d| i64::from(d) * 100),
    );
    if let Some(deck) = a.str("playable_in")? {
        let deck = deck_by_ref(store, deck)?;
        let cards = store.get_cards_by_code_map(&deck.unique_codes())?;
        f.identity = domain_identity(&deck, &cards);
        if f.identity.is_empty() {
            bail!("{} has no legend yet, so any domain fits", deck.name);
        }
    }
    let sort_by = match a.str("sort")?.unwrap_or("code") {
        "code" => SortField::Code,
        "name" => SortField::Name,
        "energy" => SortField::Energy,
        "power" => SortField::Power,
        "might" => SortField::Might,
        "rarity" => SortField::Rarity,
        "price" => SortField::Price,
        "owned" => SortField::Owned,
        other => bail!("can't sort by {other}"),
    };
    let limit = a
        .int("limit")?
        .unwrap_or(SEARCH_DEFAULT)
        .clamp(1, SEARCH_MAX);
    let offset = a.int("offset")?.unwrap_or(0).max(0);
    let total = store.count_cards(&f)?;
    let cards = store.query_cards(&CardQuery {
        filter: f,
        sort_by,
        order: if a.bool("descending")? {
            SortOrder::Desc
        } else {
            SortOrder::Asc
        },
        limit,
        offset,
    })?;
    if total == 0 && store.count_cards(&CardFilter::default())? == 0 {
        bail!("no cards are loaded yet: run :importcards in rift-shell first");
    }
    Ok(json!({
        "total": total,
        "offset": offset,
        "cards": cards.iter().map(card_summary).collect::<Vec<_>>(),
    }))
}

fn get_card(store: &Store, a: &Args) -> Result<Value> {
    let card = load_card(store, a.required("card")?)?;
    let owned = store.get_collection()?;
    let printings = store.query_cards(&CardQuery {
        filter: CardFilter {
            name: card.name.clone(),
            all_printings: true,
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut v = card_summary(&card);
    let o = v.as_object_mut().expect("a card summary is an object");
    let in_boxes: Vec<Value> = store
        .list_boxes()?
        .iter()
        .filter(|b| b.count(&card.public_code) > 0)
        .map(|b| json!({ "box": b.name, "copies": b.count(&card.public_code) }))
        .collect();
    o.insert("in_boxes".into(), json!(in_boxes));
    o.insert("set_name".into(), json!(card.set.name));
    o.insert("tags".into(), json!(card.tags));
    if let Some(p) = &card.price {
        o.insert(
            "price".into(),
            json!({
                "usd": dollars(p.cents),
                "foil": p.foil,
                "date": p.date,
                "change_usd": p.change().map(dollars),
            }),
        );
    }
    o.insert(
        "owned".into(),
        json!(owned.get(&card.public_code).copied().unwrap_or(0)),
    );
    let printing = &card.printing;
    o.insert(
        "printing".into(),
        json!({
            "alternate_art": printing.alternate_art,
            "signature": printing.signature,
            "overnumbered": printing.overnumbered,
        }),
    );
    o.insert(
        "other_printings".into(),
        json!(
            printings
                .iter()
                .filter(|p| p.display_name == card.display_name && p.public_code != card.public_code)
                .map(|p| json!({
                    "code": p.public_code,
                    "owned": owned.get(&p.public_code).copied().unwrap_or(0),
                }))
                .collect::<Vec<_>>()
        ),
    );
    Ok(v)
}

fn price_history(store: &Store, a: &Args) -> Result<Value> {
    let card = load_card(store, a.required("card")?)?;
    let history = store.price_history(&card.public_code)?;
    Ok(json!({
        "code": card.public_code,
        "name": card.display_name,
        "prices": history
            .iter()
            .map(|(date, cents)| json!({ "date": date, "usd": dollars(*cents) }))
            .collect::<Vec<_>>(),
    }))
}

// ── Decks ──────────────────────────────────────────────────────────────

/// The item `r` names among `items`: its id, its exact name, else the only
/// one whose name starts with (or contains) it, ignoring case. `what` and
/// `plural` name the kind of item, for errors.
fn by_ref<T: Clone>(
    items: &[T],
    r: &str,
    id_name: fn(&T) -> (&str, &str),
    (what, plural): (&str, &str),
) -> Result<T> {
    let r = r.trim();
    let lower = r.to_lowercase();
    let name = |t: &T| id_name(t).1.to_lowercase();
    let pick = |f: &dyn Fn(&T) -> bool| items.iter().filter(|t| f(t)).collect::<Vec<_>>();
    for found in [
        pick(&|t| id_name(t).0 == r || id_name(t).1 == r),
        pick(&|t| name(t) == lower),
        pick(&|t| name(t).starts_with(&lower)),
        pick(&|t| name(t).contains(&lower)),
    ] {
        match found.as_slice() {
            [] => continue,
            [t] => return Ok((*t).clone()),
            many => {
                let names: Vec<&str> = many.iter().map(|t| id_name(t).1).collect();
                bail!("more than one {what} matches \"{r}\": {}", names.join(", "));
            }
        }
    }
    let names: Vec<&str> = items.iter().map(|t| id_name(t).1).collect();
    if names.is_empty() {
        bail!("no {what} named \"{r}\": there are no {plural} yet");
    }
    bail!(
        "no {what} named \"{r}\": the {plural} are {}",
        names.join(", ")
    )
}

/// The deck `r` names (see [`by_ref`]).
fn deck_by_ref(store: &Store, r: &str) -> Result<Deck> {
    by_ref(
        &store.list_decks()?,
        r,
        |d| (&d.id, &d.name),
        ("deck", "decks"),
    )
}

fn find_deck(store: &Store, a: &Args) -> Result<Deck> {
    deck_by_ref(store, a.required("deck")?)
}

fn deck_cards(store: &Store, deck: &Deck) -> HashMap<String, Card> {
    store
        .get_cards_by_code_map(&deck.unique_codes())
        .unwrap_or_default()
}

fn problems(v: &ValidationResult) -> Value {
    json!(
        v.errors
            .iter()
            .map(|e| json!({ "rule": e.code, "message": e.message, "cards": e.cards }))
            .collect::<Vec<_>>()
    )
}

/// The counts that say how complete a deck is.
fn counts(deck: &Deck, cards: &HashMap<String, Card>) -> Value {
    json!({
        "main_deck": deck.zone_count(Zone::Main, cards),
        "legends": deck.zone_count(Zone::Legend, cards),
        "runes": deck.zone_count(Zone::Rune, cards),
        "battlefields": deck.zone_count(Zone::Battlefield, cards),
        "sideboard": deck.sideboard_total(),
    })
}

/// A deck's identity: what list_decks shows for each.
fn deck_header(deck: &Deck, cards: &HashMap<String, Card>) -> Map<String, Value> {
    let validation = validate_deck(Some(deck), cards);
    let mut v = Map::new();
    v.insert("id".into(), json!(deck.id));
    v.insert("name".into(), json!(deck.name));
    if !deck.description.is_empty() {
        v.insert("description".into(), json!(deck.description));
    }
    v.insert(
        "legend".into(),
        json!(legend(deck, cards).map(|c| &c.display_name)),
    );
    v.insert(
        "chosen_champion".into(),
        json!(chosen_champion(deck, cards).map(|c| &c.display_name)),
    );
    v.insert(
        "domains".into(),
        json!(
            domain_identity(deck, cards)
                .iter()
                .map(Domain::as_str)
                .collect::<Vec<_>>()
        ),
    );
    v.insert("counts".into(), counts(deck, cards));
    v.insert("legal".into(), json!(validation.valid));
    v.insert("value".into(), value_json(&deck.value(cards)));
    if let Some(t) = deck.updated_at {
        v.insert(
            "updated".into(),
            json!(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        );
    }
    v
}

/// What a deck is worth at the latest prices, sideboard included, and how
/// that moved since the prices before. Null until prices are fetched.
fn value_json(value: &DeckValue) -> Value {
    if value.cents == 0 {
        return Value::Null;
    }
    json!({
        "usd": dollars(value.cents),
        "change_usd": dollars(value.cents - value.previous_cents),
        "unpriced_copies": value.unpriced,
    })
}

fn list_decks(store: &Store) -> Result<Value> {
    let decks = store.list_decks()?;
    Ok(json!({
        "decks": decks
            .iter()
            .map(|d| Value::Object(deck_header(d, &deck_cards(store, d))))
            .collect::<Vec<_>>(),
    }))
}

fn deck_json(store: &Store, deck: &Deck) -> Value {
    let cards = deck_cards(store, deck);
    let mut v = deck_header(deck, &cards);
    let sections: Vec<Value> = deck_sections(deck, &cards)
        .into_iter()
        .map(|(name, entries)| {
            json!({
                "section": name,
                "cards": entries
                    .iter()
                    .map(|e| match cards.get(&e.card_code) {
                        Some(c) => {
                            let mut s = card_summary(c);
                            let o = s.as_object_mut().expect("a card summary is an object");
                            o.remove("text");
                            o.remove("equipped_unit");
                            o.insert("quantity".into(), json!(e.quantity));
                            s
                        }
                        None => json!({ "quantity": e.quantity, "code": e.card_code, "unknown": true }),
                    })
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    v.insert("sections".into(), json!(sections));
    v.insert(
        "problems".into(),
        problems(&validate_deck(Some(deck), &cards)),
    );
    Value::Object(v)
}

fn create_deck(store: &mut Store, a: &Args) -> Result<Value> {
    let name = a.required("name")?.trim();
    let mut deck = Deck::new(name);
    store.save_deck(&mut deck).context("save")?;
    Ok(deck_json(store, &deck))
}

fn import(store: &mut Store, a: &Args) -> Result<Value> {
    let text = a.required("decklist")?;
    let name = a
        .str("name")?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let deck = import_deck(store, name, text)?;
    Ok(deck_json(store, &deck))
}

fn add_cards(store: &mut Store, a: &Args) -> Result<Value> {
    let mut deck = find_deck(store, a)?;
    let code = resolve_card(store, a.required("card")?)?;
    let board = a.board()?;
    let wanted = a.quantity()?;
    let mut added = 0;
    let mut refused = None;
    for _ in 0..wanted {
        let before = validate_deck(Some(&deck), &deck_cards(store, &deck));
        let mut proposed = deck.clone();
        proposed.add_to(board, &code);
        // As the app does: a matching champion unit, or a legend for one
        // already there, fills the chosen champion's place, and a token is
        // kept with the deck rather than in it.
        let cards = deck_cards(store, &proposed);
        settle_champion(&mut proposed, &cards);
        settle_tokens(&mut proposed, &cards);
        // Refuse a copy that would itself break a rule; problems it causes
        // elsewhere (a new legend putting cards off-domain) are allowed.
        let after = validate_deck(Some(&proposed), &cards);
        if let Some(e) = after
            .new_errors(&before)
            .into_iter()
            .find(|e| e.cards.contains(&code))
        {
            refused = Some(e.message.clone());
            break;
        }
        deck = proposed;
        added += 1;
    }
    if added > 0 {
        store.save_deck(&mut deck).context("save")?;
    }
    let mut v = json!({ "added": added, "card": code });
    if let Some(r) = refused {
        v["refused"] = json!(format!("Not added: {r}"));
    }
    let cards = deck_cards(store, &deck);
    v["deck"] = Value::Object(deck_header(&deck, &cards));
    v["problems"] = problems(&validate_deck(Some(&deck), &cards));
    Ok(v)
}

fn remove_cards(store: &mut Store, a: &Args) -> Result<Value> {
    let mut deck = find_deck(store, a)?;
    let code = resolve_card(store, a.required("card")?)?;
    let board = a.board()?;
    // A token is kept with the deck's tokens, wherever it's asked for.
    let board = if deck.token_count(&code) > 0 {
        Board::Tokens
    } else {
        board
    };
    let mut removed = 0;
    for _ in 0..a.quantity()? {
        let before = deck.clone();
        deck.remove_from(board, &code);
        if deck == before {
            break;
        }
        removed += 1;
    }
    if removed == 0 {
        let place = if board == Board::Sideboard {
            "sideboard"
        } else {
            "deck"
        };
        bail!("{} has no {code} in its {place}", deck.name);
    }
    // Another matching champion unit takes the chosen champion's place.
    let cards = deck_cards(store, &deck);
    settle_champion(&mut deck, &cards);
    store.save_deck(&mut deck).context("save")?;
    let cards = deck_cards(store, &deck);
    Ok(json!({
        "removed": removed,
        "card": code,
        "deck": Value::Object(deck_header(&deck, &cards)),
    }))
}

fn rename_deck(store: &mut Store, a: &Args) -> Result<Value> {
    let deck = find_deck(store, a)?;
    let name = a.required("name")?.trim();
    store.rename_deck(&deck.id, name)?;
    Ok(json!({ "id": deck.id, "old_name": deck.name, "name": name }))
}

fn delete_deck(store: &mut Store, a: &Args) -> Result<Value> {
    let deck = find_deck(store, a)?;
    store.delete_deck(&deck.id)?;
    Ok(json!({ "deleted": deck.name, "id": deck.id }))
}

fn export_deck(store: &Store, a: &Args) -> Result<Value> {
    let deck = find_deck(store, a)?;
    let format = a.str("format")?.unwrap_or("decklist");
    let text = match format {
        "decklist" => format_deck_list(&deck, &deck_cards(store, &deck)),
        "code" => encode(&CodeDeck::of(&deck)?)?,
        other => bail!("format must be decklist or code, not {other}"),
    };
    Ok(json!({ "name": deck.name, "format": format, "text": text }))
}

fn segment_name(s: &Segment) -> String {
    match s {
        Segment::Domain(d) => d.as_str().to_string(),
        other => title(other.label()),
    }
}

fn curve_json(curve: &stats::DomainCurve) -> Value {
    let columns: Vec<Value> = (0..curve.columns.len())
        .filter(|&cost| curve.total(cost) > 0)
        .map(|cost| {
            let by: Map<String, Value> = curve
                .segments
                .iter()
                .zip(&curve.columns[cost])
                .filter(|(_, n)| **n > 0)
                .map(|(s, n)| (segment_name(s), json!(n)))
                .collect();
            let energy = if cost as i32 == stats::CURVE_MAX {
                json!(format!("{}+", stats::CURVE_MAX))
            } else {
                json!(cost)
            };
            json!({ "energy": energy, "cards": curve.total(cost), "by_domain": by })
        })
        .collect();
    json!({
        "cards": curve.cards,
        "average_energy": curve.average().map(|a| (a * 100.0).round() / 100.0),
        "by_energy": columns,
    })
}

fn analyze_deck(store: &Store, a: &Args) -> Result<Value> {
    let deck = find_deck(store, a)?;
    let cards = deck_cards(store, &deck);
    let validation = validate_deck(Some(&deck), &cards);
    let mut by_type = Map::new();
    for t in [CardType::Unit, CardType::Spell, CardType::Gear] {
        let c = stats::energy_curve(&deck, &cards, Some(&t));
        by_type.insert(
            t.as_str().to_lowercase(),
            json!({
                "cards": c.cards,
                "average_energy": c.average().map(|a| (a * 100.0).round() / 100.0),
            }),
        );
    }
    let power: Vec<Value> = stats::domain_rows(&deck, &cards)
        .iter()
        .map(|r| {
            json!({
                "domain": r.domain.as_str(),
                "cards": r.cards,
                "cards_costing_power": r.power_cards,
                "power_symbols": r.power_total,
                "runes": r.runes,
            })
        })
        .collect();
    let odds = stats::cheap_unit_odds(&deck, &cards, HAND);
    let round = |p: f64| (p * 1000.0).round() / 1000.0;
    let value = deck.value(&cards);
    let mut v = Map::new();
    v.insert("name".into(), json!(deck.name));
    v.insert("legal".into(), json!(validation.valid));
    v.insert("problems".into(), problems(&validation));
    v.insert("counts".into(), counts(&deck, &cards));
    v.insert(
        "energy_curve".into(),
        curve_json(&stats::energy_curve(&deck, &cards, None)),
    );
    v.insert("by_type".into(), Value::Object(by_type));
    v.insert("power_by_domain".into(), json!(power));
    v.insert(
        "opening_hand".into(),
        json!({
            "hand_size": odds.draws,
            "draw_pool": odds.pool,
            "units_of_2_energy_or_less": odds.hits,
            "chance_at_least_one": round(odds.at_least_one()),
            "chance_at_least_one_after_mulligan": round(odds.with_mulligan),
            "chance_exactly": odds.exactly.iter().copied().map(round).collect::<Vec<_>>(),
        }),
    );
    v.insert("value".into(), value_json(&value));
    Ok(Value::Object(v))
}

fn draw_hand(store: &Store, a: &Args) -> Result<Value> {
    let deck = find_deck(store, a)?;
    let count = a.int("count")?.unwrap_or(HAND as i64).clamp(1, 40) as usize;
    let cards = deck_cards(store, &deck);
    let hand = stats::draw_hand(&deck, &cards, count);
    if hand.is_empty() {
        bail!("{} has no main deck cards to draw", deck.name);
    }
    Ok(json!({
        "name": deck.name,
        "hand": hand.iter().map(card_summary).collect::<Vec<_>>(),
        "units_of_2_energy_or_less": hand.iter().filter(|c| stats::is_cheap_unit(c)).count(),
    }))
}

// ── The collection ─────────────────────────────────────────────────────

fn get_collection(store: &Store, a: &Args) -> Result<Value> {
    let owned = store.get_collection()?;
    if let Some(r) = a.str("deck")? {
        let deck = deck_by_ref(store, r)?;
        let cards = deck_cards(store, &deck);
        // Count owned printings by name, so any printing covers the deck.
        let mut codes: Vec<String> = owned.keys().cloned().collect();
        codes.extend(deck.unique_codes());
        let names = store.get_cards_by_code_map(&codes)?;
        let delta = Delta::new(&deck, &owned, |code| {
            names
                .get(code)
                .or_else(|| cards.get(code))
                .map(|c| c.display_name.as_str())
        });
        return Ok(json!({
            "deck": deck.name,
            "cards": delta
                .needs
                .iter()
                .map(|n| json!({
                    "name": n.name,
                    "needed": n.needed,
                    "in_sideboard": n.sideboard,
                    "owned": n.owned,
                    "short": n.short(),
                }))
                .collect::<Vec<_>>(),
            "copies_needed": delta.needed(),
            "copies_short": delta.short(),
        }));
    }
    let mut codes: Vec<String> = owned.keys().cloned().collect();
    codes.sort();
    let cards = store.get_cards_by_code_map(&codes)?;
    let mut value = 0;
    let list: Vec<Value> = codes
        .iter()
        .map(|code| {
            let n = owned[code];
            let card = cards.get(code);
            if let Some(p) = card.and_then(|c| c.price.as_ref()) {
                value += p.cents * i64::from(n);
            }
            json!({
                "code": code,
                "name": card.map(|c| c.display_name.as_str()),
                "owned": n,
            })
        })
        .collect();
    Ok(json!({
        "printings": list.len(),
        "copies": owned.values().sum::<i32>(),
        "value_usd": (value > 0).then(|| dollars(value)),
        "cards": list,
    }))
}

fn update_collection(store: &mut Store, a: &Args) -> Result<Value> {
    let card = load_card(store, a.required("card")?)?;
    let code = card.public_code;
    let before = store.get_collection()?.get(&code).copied().unwrap_or(0);
    let after = match (a.int("set")?, a.int("add")?) {
        (Some(n), None) => n,
        (None, Some(d)) => i64::from(before) + d,
        (Some(_), Some(_)) => bail!("give set or add, not both"),
        (None, None) => bail!("give set (an exact count) or add (a change)"),
    };
    if after < 0 {
        bail!("only {before} of {code} are owned");
    }
    let after = i32::try_from(after).map_err(|_| anyhow!("that's too many"))?;
    store.set_owned(&code, after)?;
    Ok(json!({
        "code": code,
        "name": card.display_name,
        "owned_before": before,
        "owned": after,
    }))
}

// ── Storage boxes ──────────────────────────────────────────────────────

/// The box `r` names (see [`by_ref`]), with its contents.
fn box_by_ref(boxes: &[StorageBox], r: &str) -> Result<StorageBox> {
    by_ref(boxes, r, |b| (&b.id, &b.name), ("box", "boxes"))
}

fn find_box(store: &Store, a: &Args) -> Result<StorageBox> {
    box_by_ref(&store.list_boxes()?, a.required("box")?)
}

/// The deck a box holds, if it names one that still exists.
fn box_deck(decks: &[Deck], b: &StorageBox) -> Option<Deck> {
    (!b.deck_id.is_empty())
        .then(|| decks.iter().find(|d| d.id == b.deck_id).cloned())
        .flatten()
}

/// Cards by code, for every printing in `held` and in `deck`.
fn names_for(
    store: &Store,
    held: &HashMap<String, i32>,
    deck: Option<&Deck>,
) -> Result<HashMap<String, Card>> {
    let mut codes: Vec<String> = held.keys().cloned().collect();
    if let Some(d) = deck {
        codes.extend(d.unique_codes());
    }
    store.get_cards_by_code_map(&codes)
}

fn name_of<'a>(cards: &'a HashMap<String, Card>) -> impl Fn(&str) -> Option<&'a str> {
    |code| cards.get(code).map(|c| c.display_name.as_str())
}

/// Printings and copies, sorted by code.
fn copies_json(held: &HashMap<String, i32>, cards: &HashMap<String, Card>) -> Value {
    let mut codes: Vec<&String> = held.keys().collect();
    codes.sort();
    json!(
        codes
            .into_iter()
            .map(|code| json!({
                "code": code,
                "name": cards.get(code).map(|c| c.display_name.as_str()),
                "copies": held[code],
            }))
            .collect::<Vec<_>>()
    )
}

/// What `deck` uses against what's in a box.
fn box_needs(deck: &Deck, held: &HashMap<String, i32>, cards: &HashMap<String, Card>) -> Delta {
    Delta::new(deck, held, name_of(cards))
}

fn list_boxes(store: &Store) -> Result<Value> {
    let boxes = store.list_boxes()?;
    let decks = store.list_decks()?;
    let free = free_copies(&store.get_collection()?, &boxed_totals(&boxes));
    let list: Vec<Value> = boxes
        .iter()
        .map(|b| {
            let deck = box_deck(&decks, b);
            let mut v = json!({
                "id": b.id,
                "name": b.name,
                "deck": deck.as_ref().map(|d| &d.name),
                "printings": b.cards.len(),
                "copies": b.total(),
            });
            if let Some(d) = &deck {
                let cards = names_for(store, &b.cards, Some(d)).unwrap_or_default();
                v["copies_missing"] = json!(box_needs(d, &b.cards, &cards).short());
            }
            v
        })
        .collect();
    Ok(json!({
        "boxes": list,
        "unassigned": {
            "printings": free.len(),
            "copies": free.values().sum::<i32>(),
        },
    }))
}

fn get_box(store: &Store, a: &Args) -> Result<Value> {
    let boxes = store.list_boxes()?;
    let Some(r) = a.str("box")?.filter(|s| !s.trim().is_empty()) else {
        let free = free_copies(&store.get_collection()?, &boxed_totals(&boxes));
        let cards = names_for(store, &free, None)?;
        return Ok(json!({
            "box": null,
            "unassigned": true,
            "copies": free.values().sum::<i32>(),
            "cards": copies_json(&free, &cards),
        }));
    };
    let b = box_by_ref(&boxes, r)?;
    box_json(store, &b)
}

fn box_json(store: &Store, b: &StorageBox) -> Result<Value> {
    let deck = box_deck(&store.list_decks()?, b);
    let cards = names_for(store, &b.cards, deck.as_ref())?;
    let mut v = json!({
        "id": b.id,
        "name": b.name,
        "deck": deck.as_ref().map(|d| &d.name),
        "copies": b.total(),
        "cards": copies_json(&b.cards, &cards),
    });
    if let Some(d) = &deck {
        let needs = box_needs(d, &b.cards, &cards);
        v["deck_cards"] = json!(
            needs
                .needs
                .iter()
                .map(|n| json!({
                    "name": n.name,
                    "needed": n.needed,
                    "in_sideboard": n.sideboard,
                    "in_box": n.owned,
                    "missing": n.short(),
                }))
                .collect::<Vec<_>>()
        );
        v["copies_needed"] = json!(needs.needed());
        v["copies_missing"] = json!(needs.short());
    }
    Ok(v)
}

fn create_box(store: &mut Store, a: &Args) -> Result<Value> {
    let name = a.required("name")?;
    // Find the deck first, so a bad one creates no box.
    let deck = a.str("deck")?.map(|r| deck_by_ref(store, r)).transpose()?;
    let mut b = store.create_box(name)?;
    if let Some(d) = &deck {
        store.link_box(&b.id, &d.id)?;
        b.deck_id = d.id.clone();
    }
    box_json(store, &b)
}

fn rename_box(store: &mut Store, a: &Args) -> Result<Value> {
    let b = find_box(store, a)?;
    let name = a.required("name")?.trim();
    store.rename_box(&b.id, name)?;
    Ok(json!({ "id": b.id, "old_name": b.name, "name": name }))
}

fn delete_box(store: &mut Store, a: &Args) -> Result<Value> {
    let b = find_box(store, a)?;
    store.delete_box(&b.id)?;
    Ok(json!({ "deleted": b.name, "id": b.id, "copies_unassigned": b.total() }))
}

fn link_box(store: &mut Store, a: &Args) -> Result<Value> {
    let mut b = find_box(store, a)?;
    let deck = a.str("deck")?.map(|r| deck_by_ref(store, r)).transpose()?;
    b.deck_id = deck.map(|d| d.id).unwrap_or_default();
    store.link_box(&b.id, &b.deck_id)?;
    box_json(store, &b)
}

fn put_in_box(store: &mut Store, a: &Args) -> Result<Value> {
    let b = find_box(store, a)?;
    let card = load_card(store, a.required("card")?)?;
    let code = card.public_code;
    let before = b.count(&code);
    let after = match (a.int("set")?, a.int("add")?) {
        (Some(n), None) => n,
        (None, Some(d)) => i64::from(before) + d,
        (Some(_), Some(_)) => bail!("give set or add, not both"),
        (None, None) => bail!("give set (an exact count) or add (a change)"),
    };
    if after < 0 {
        bail!("only {before} of {code} are in \"{}\"", b.name);
    }
    let after = i32::try_from(after).map_err(|_| anyhow!("that's too many"))?;
    // As the app does: a printing not owned at all is in hand to be boxed,
    // so the copies going in are counted owned.
    let owned = store.get_collection()?.get(&code).copied().unwrap_or(0);
    let newly_owned = if owned == 0 && after > before {
        after
    } else {
        0
    };
    if newly_owned > 0 {
        store.set_owned(&code, newly_owned)?;
    }
    if let Err(e) = store.set_boxed(&b.id, &code, after) {
        if newly_owned > 0 {
            store.set_owned(&code, 0)?;
        }
        return Err(e);
    }
    let mut v = json!({
        "box": b.name,
        "code": code,
        "name": card.display_name,
        "in_box_before": before,
        "in_box": after,
    });
    if newly_owned > 0 {
        v["newly_owned"] = json!(newly_owned);
    }
    Ok(v)
}

fn fill_box(store: &mut Store, a: &Args) -> Result<Value> {
    let boxes = store.list_boxes()?;
    let mut b = box_by_ref(&boxes, a.required("box")?)?;
    let Some(deck) = box_deck(&store.list_decks()?, &b) else {
        bail!("\"{}\" holds no deck: link_box names one", b.name);
    };
    let owned = store.get_collection()?;
    let free = free_copies(&owned, &boxed_totals(&boxes));
    let mut codes: Vec<String> = free.keys().cloned().collect();
    codes.extend(b.cards.keys().cloned());
    codes.extend(deck.unique_codes());
    let cards = store.get_cards_by_code_map(&codes)?;
    let plan = fill_plan(&deck, &b.cards, &free, name_of(&cards));
    if !plan.is_empty() {
        store.add_to_box(&b.id, &plan)?;
    }
    for (code, n) in &plan {
        *b.cards.entry(code.clone()).or_default() += n;
    }
    let needs = box_needs(&deck, &b.cards, &cards);
    Ok(json!({
        "box": b.name,
        "deck": deck.name,
        "moved": plan.iter().map(|(_, n)| n).sum::<i32>(),
        "moved_cards": plan
            .iter()
            .map(|(code, n)| json!({
                "code": code,
                "name": cards.get(code).map(|c| c.display_name.as_str()),
                "copies": n,
            }))
            .collect::<Vec<_>>(),
        "copies_missing": needs.short(),
        "missing": needs
            .needs
            .iter()
            .filter(|n| n.short() > 0)
            .map(|n| json!({ "name": n.name, "missing": n.short() }))
            .collect::<Vec<_>>(),
    }))
}
