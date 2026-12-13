//! Ex commands: the `:` command table, parsing, and Tab completion.

use crate::models::{CardType, Domain, Rarity, SortField, SortOrder};

/// What a command's argument completes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arg {
    None,
    /// The rest of the line is one deck name.
    Deck,
    /// Free text (no completion).
    Text,
    File,
    /// Card data: `.json` files.
    Json,
    Export,
    Domains,
    Rarities,
    Type,
    Sets,
    Tag,
    Champion,
    /// A number or range, e.g. `3`, `2-4`, `5+`.
    Range,
    /// A sort field, then `asc` or `desc`.
    Sort,
}

struct Spec {
    name: &'static str,
    /// The shortest accepted abbreviation, as in Vim's `:e[dit]`.
    min: usize,
    arg: Arg,
    usage: &'static str,
    desc: &'static str,
}

const fn spec(
    name: &'static str,
    min: usize,
    arg: Arg,
    usage: &'static str,
    desc: &'static str,
) -> Spec {
    Spec {
        name,
        min,
        arg,
        usage,
        desc,
    }
}

const SPECS: &[Spec] = &[
    spec(
        "quit",
        1,
        Arg::None,
        "",
        "Quit (decks are saved as you edit)",
    ),
    spec("qall", 2, Arg::None, "", "Quit"),
    spec("wq", 2, Arg::None, "", "Save the open deck and quit"),
    spec("xit", 1, Arg::None, "", "Save the open deck and quit"),
    spec("write", 1, Arg::None, "", "Save the open deck"),
    spec("edit", 1, Arg::Deck, "{deck}", "Open a deck for editing"),
    spec("close", 3, Arg::None, "", "Close the open deck"),
    spec("new", 3, Arg::Text, "[name]", "Create a deck and open it"),
    spec("rename", 3, Arg::Text, "{name}", "Rename the open deck"),
    spec("clone", 2, Arg::Text, "[name]", "Copy the open deck"),
    spec(
        "import",
        2,
        Arg::File,
        "[file]",
        "Import a deck from a decklist file (none: pick, or paste)",
    ),
    spec(
        "export",
        3,
        Arg::Export,
        "[txt|clip|png|note|code]",
        "Export the open deck",
    ),
    spec(
        "importcards",
        7,
        Arg::Json,
        "[path]",
        "Load card data (default: data/cards.json)",
    ),
    spec(
        "updatecards",
        7,
        Arg::None,
        "",
        "Fetch the latest card data from Riot's card gallery",
    ),
    spec(
        "updateprices",
        7,
        Arg::None,
        "",
        "Record today's card prices (TCGplayer market)",
    ),
    spec(
        "push",
        3,
        Arg::None,
        "",
        "Copy the decks and collection to the remote database (! to overwrite its changes)",
    ),
    spec(
        "pull",
        3,
        Arg::None,
        "",
        "Copy the remote database's decks and collection here (! to overwrite local changes)",
    ),
    spec(
        "session",
        4,
        Arg::None,
        "",
        "List what this session added to the collection, and its worth (! to start over)",
    ),
    spec("library", 3, Arg::None, "", "Go to the card library"),
    spec("decks", 4, Arg::None, "", "Go to the deck list"),
    spec("analysis", 3, Arg::None, "", "Go to the deck analysis"),
    spec("collection", 4, Arg::None, "", "Go to the card collection"),
    spec(
        "assignments",
        6,
        Arg::None,
        "",
        "Go to the storage boxes (also :boxes)",
    ),
    spec(
        "link",
        4,
        Arg::Deck,
        "{deck}",
        "Name the deck the selected box holds",
    ),
    spec("unlink", 3, Arg::None, "", "The selected box holds no deck"),
    spec(
        "compare",
        4,
        Arg::Deck,
        "[deck]",
        "Show a deck's cards in the collection (none: the open deck)",
    ),
    spec("search", 2, Arg::Text, "{text}", "Filter cards by name"),
    spec("nohlsearch", 3, Arg::None, "", "Clear the name search"),
    spec("filter", 2, Arg::None, "", "Open the filter picker"),
    spec("nofilter", 3, Arg::None, "", "Clear every card filter"),
    spec(
        "domain",
        3,
        Arg::Domains,
        "{domain}…",
        "Filter to cards with any of these domains",
    ),
    spec(
        "playable",
        2,
        Arg::None,
        "",
        "Filter to cards the open deck's legend allows",
    ),
    spec(
        "rarity",
        3,
        Arg::Rarities,
        "{rarity}…",
        "Filter by rarity (c, u, r, e, s)",
    ),
    spec("type", 2, Arg::Type, "{type}", "Filter by card type"),
    spec("sets", 4, Arg::Sets, "{set}…", "Filter by set code"),
    spec(
        "tag",
        2,
        Arg::Tag,
        "{tag}",
        "Filter by tag, e.g. Ionia or Yordle",
    ),
    spec(
        "champion",
        3,
        Arg::Champion,
        "{name}",
        "Filter to a champion's legends, units and signature cards",
    ),
    spec(
        "energy",
        3,
        Arg::Range,
        "{n|n-m|n+}",
        "Filter by energy cost",
    ),
    spec("power", 3, Arg::Range, "{n|n-m|n+}", "Filter by power cost"),
    spec("might", 3, Arg::Range, "{n|n-m|n+}", "Filter by might"),
    spec(
        "price",
        3,
        Arg::Range,
        "{$|$-$|$+}",
        "Filter by latest price in dollars, e.g. 5+, 0.5-2",
    ),
    spec(
        "sort",
        2,
        Arg::Sort,
        "[field] [asc|desc]",
        "Sort the list: code name energy power might rarity price change (none: code)",
    ),
    spec(
        "printings",
        5,
        Arg::None,
        "",
        "Show or hide alternate printings",
    ),
    spec(
        "links",
        3,
        Arg::None,
        "",
        "Show the selected card's champion cards",
    ),
    spec("draw", 2, Arg::None, "", "Draw a sample opening hand"),
    spec(
        "tokens",
        3,
        Arg::None,
        "",
        "Keep the tokens the open deck's cards make with it",
    ),
    spec("undo", 1, Arg::None, "", "Undo the last deck change"),
    spec("redo", 3, Arg::None, "", "Redo the last undone deck change"),
    spec("help", 1, Arg::None, "", "Show key bindings"),
];

/// Commands whose short forms don't follow the abbreviation rule.
const ALIASES: &[(&str, &str)] = &[
    ("q!", "quit"),
    ("qa!", "quit"),
    ("x", "xit"),
    ("wqa", "wq"),
    ("enew", "new"),
    ("bd", "close"),
    ("bdelete", "close"),
    ("lib", "library"),
    ("boxes", "assignments"),
    ("h", "help"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Txt,
    Clip,
    Png,
    Note,
    Code,
}

pub const EXPORT_KINDS: &[(ExportKind, &str, &str)] = &[
    (
        ExportKind::Txt,
        "txt",
        "Save a decklist .txt in the current directory",
    ),
    (
        ExportKind::Clip,
        "clip",
        "Copy the decklist to the clipboard",
    ),
    (ExportKind::Png, "png", "Save a deck image .png"),
    (
        ExportKind::Note,
        "note",
        "Save a phone-sized .png of the decklist and the cards missing",
    ),
    (
        ExportKind::Code,
        "code",
        "Copy the deck code to the clipboard",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewName {
    Library,
    Decks,
    Analysis,
    Collection,
    Assignments,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Quit,
    Write,
    WriteQuit,
    Edit(String),
    Close,
    New(String),
    Rename(String),
    Clone(String),
    /// Empty: open the import picker.
    Import(String),
    /// `None`: open the export picker.
    Export(Option<ExportKind>),
    ImportCards(String),
    UpdateCards,
    UpdatePrices,
    /// `:push`; `force` (`:push!`) overwrites another machine's push.
    Push {
        force: bool,
    },
    /// `:session`: what this session added to the collection; `reset`
    /// (`:session!`) starts the tally over.
    Session {
        reset: bool,
    },
    /// `:pull`; `force` (`:pull!`) overwrites local changes.
    Pull {
        force: bool,
    },
    View(ViewName),
    /// `:link {deck}`: the selected box holds this deck.
    Link(String),
    Unlink,
    /// `:compare [deck]`: the collection's deck; empty is the open deck.
    Compare(String),
    Search(String),
    NoHlSearch,
    Filter,
    NoFilter,
    /// Empty: any domain.
    Domains(Vec<Domain>),
    Playable,
    /// Empty: any rarity.
    Rarities(Vec<Rarity>),
    Type(Option<CardType>),
    Sets(Vec<String>),
    Tag(String),
    Champion(String),
    /// A stat bound: `None` on either side is open.
    Range(Stat, Option<i32>, Option<i32>),
    /// Latest price bounds, in cents.
    PriceRange(Option<i64>, Option<i64>),
    /// `:sort`: the library's (or the collection's) order.
    Sort(SortField, SortOrder),
    Printings,
    Links,
    Draw,
    /// `:tokens`: add the tokens the deck's cards make.
    Tokens,
    Undo,
    Redo,
    Help,
}

fn find_spec(word: &str) -> Option<&'static Spec> {
    let word = ALIASES
        .iter()
        .find(|(a, _)| *a == word)
        .map_or(word, |(_, full)| full);
    SPECS.iter().find(|s| s.name == word).or_else(|| {
        SPECS
            .iter()
            .find(|s| word.len() >= s.min && s.name.starts_with(word))
    })
}

/// A card stat a range filter applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    Energy,
    Power,
    Might,
}

pub const TYPES: &[(&str, Option<CardType>)] = &[
    ("any", None),
    ("legend", Some(CardType::Legend)),
    ("unit", Some(CardType::Unit)),
    ("spell", Some(CardType::Spell)),
    ("gear", Some(CardType::Gear)),
    ("battlefield", Some(CardType::Battlefield)),
    ("rune", Some(CardType::Rune)),
];

const DOMAINS: &[(&str, Domain)] = &[
    ("fury", Domain::Fury),
    ("calm", Domain::Calm),
    ("mind", Domain::Mind),
    ("body", Domain::Body),
    ("chaos", Domain::Chaos),
    ("order", Domain::Order),
    ("colorless", Domain::Colorless),
];

const RARITY_NAMES: &[(&str, Rarity)] = &[
    ("c", Rarity::Common),
    ("u", Rarity::Uncommon),
    ("r", Rarity::Rare),
    ("e", Rarity::Epic),
    ("s", Rarity::Showcase),
];

/// Parses a stat range: `3`, `2-4`, `5+`, `-2` (up to 2), or `any`.
fn parse_range(s: &str) -> Result<(Option<i32>, Option<i32>), String> {
    let s = s.trim();
    parse_bounds(s, |t| {
        t.trim()
            .parse()
            .map_err(|_| format!("Not a number or range: {s} (e.g. 3, 2-4, 5+)"))
    })
}

/// Parses a price range in dollars, to cents: `5`, `0.5-2`, `$10+`, `-1`,
/// or `any`.
fn parse_price_range(s: &str) -> Result<(Option<i64>, Option<i64>), String> {
    let s = s.trim();
    parse_bounds(s, |t| {
        t.trim()
            .trim_start_matches('$')
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| (v * 100.0).round() as i64)
            .ok_or_else(|| format!("Not a price or range: {s} (e.g. 5, 0.5-2, 10+)"))
    })
}

/// `n`, `lo-hi`, `n+`, `-n` or `any`, with `num` reading each number.
fn parse_bounds<T: PartialOrd + Copy>(
    s: &str,
    num: impl Fn(&str) -> Result<T, String>,
) -> Result<(Option<T>, Option<T>), String> {
    if s.is_empty() || s == "any" {
        return Ok((None, None));
    }
    if let Some(n) = s.strip_suffix('+') {
        return Ok((Some(num(n)?), None));
    }
    if let Some(n) = s.strip_prefix('-') {
        return Ok((None, Some(num(n)?)));
    }
    if let Some((lo, hi)) = s.split_once('-') {
        let (lo, hi) = (num(lo)?, num(hi)?);
        if lo > hi {
            return Err(format!("Empty range: {s}"));
        }
        return Ok((Some(lo), Some(hi)));
    }
    let n = num(s)?;
    Ok((Some(n), Some(n)))
}

/// `:sort [field] [asc|desc]`: a field by name or prefix; no field is
/// collector code order. With no order, the field's own.
fn parse_sort(s: &str) -> Result<Command, String> {
    let mut words = s.split_whitespace();
    let Some(word) = words.next() else {
        return Ok(Command::Sort(SortField::Code, SortOrder::Asc));
    };
    let word = word.to_lowercase();
    let field = SortField::ALL
        .iter()
        .find(|(_, n)| *n == word)
        .or_else(|| SortField::ALL.iter().find(|(_, n)| n.starts_with(&word)))
        .map(|(f, _)| *f)
        .ok_or_else(|| {
            let names: Vec<&str> = SortField::ALL.iter().map(|(_, n)| *n).collect();
            format!("Can't sort by {word} ({})", names.join(", "))
        })?;
    let order = match words.next().map(str::to_lowercase).as_deref() {
        None => field.default_order(),
        Some("asc" | "a" | "up") => SortOrder::Asc,
        Some("desc" | "d" | "down") => SortOrder::Desc,
        Some(other) => return Err(format!("Not an order: {other} (asc, desc)")),
    };
    if let Some(extra) = words.next() {
        return Err(format!("Too many arguments: {extra}"));
    }
    Ok(Command::Sort(field, order))
}

/// Parses a command line (without the leading ':').
pub fn parse(line: &str) -> Result<Command, String> {
    let line = line.trim();
    let (word, rest) = match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    };
    if word.is_empty() {
        return Err(String::new());
    }
    // A `!` after the name, as in `:pull!` (`:q!` is an alias).
    let (word, bang) = match word.strip_suffix('!') {
        Some(w) if !ALIASES.iter().any(|(a, _)| *a == word) => (w, true),
        _ => (word, false),
    };
    let spec = find_spec(word).ok_or_else(|| format!("Not a command: {word}"))?;
    if bang && !matches!(spec.name, "push" | "pull" | "session") {
        return Err(format!("No ! allowed: {}", spec.name));
    }
    let need = |what: &str| -> Result<String, String> {
        if rest.is_empty() {
            Err(format!("Argument required: {what}"))
        } else {
            Ok(rest.to_string())
        }
    };
    if spec.arg == Arg::None && !rest.is_empty() {
        return Err(format!("Trailing characters: {rest}"));
    }
    Ok(match spec.name {
        "quit" | "qall" => Command::Quit,
        "wq" | "xit" => Command::WriteQuit,
        "write" => Command::Write,
        "edit" => Command::Edit(need("deck name")?),
        "close" => Command::Close,
        "new" => Command::New(rest.to_string()),
        "rename" => Command::Rename(need("new name")?),
        "clone" => Command::Clone(rest.to_string()),
        "import" => Command::Import(rest.to_string()),
        "export" => Command::Export(match rest {
            "" => None,
            r => Some(
                EXPORT_KINDS
                    .iter()
                    .find(|(_, n, _)| *n == r)
                    .map(|(k, _, _)| *k)
                    .ok_or_else(|| {
                        format!("Unknown export format: {r} (txt, clip, png, note, code)")
                    })?,
            ),
        }),
        "importcards" => Command::ImportCards(rest.to_string()),
        "updatecards" => Command::UpdateCards,
        "updateprices" => Command::UpdatePrices,
        "push" => Command::Push { force: bang },
        "session" => Command::Session { reset: bang },
        "pull" => Command::Pull { force: bang },
        "library" => Command::View(ViewName::Library),
        "decks" => Command::View(ViewName::Decks),
        "analysis" => Command::View(ViewName::Analysis),
        "collection" => Command::View(ViewName::Collection),
        "assignments" => Command::View(ViewName::Assignments),
        "link" => Command::Link(need("deck name")?),
        "unlink" => Command::Unlink,
        "compare" => Command::Compare(rest.to_string()),
        "search" => Command::Search(rest.to_string()),
        "nohlsearch" => Command::NoHlSearch,
        "filter" => Command::Filter,
        "nofilter" => Command::NoFilter,
        "domain" => {
            let mut domains = Vec::new();
            for w in rest.split(|c: char| c.is_whitespace() || c == ',' || c == '/') {
                let w = w.to_lowercase();
                if w.is_empty() || w == "any" {
                    continue;
                }
                let d = DOMAINS
                    .iter()
                    .find(|(n, _)| n.starts_with(&w))
                    .map(|(_, d)| d.clone())
                    .ok_or_else(|| format!("Unknown domain: {w}"))?;
                if !domains.contains(&d) {
                    domains.push(d);
                }
            }
            Command::Domains(domains)
        }
        "playable" => Command::Playable,
        "rarity" => {
            let mut rarities = Vec::new();
            for w in rest.split(|c: char| c.is_whitespace() || c == ',') {
                let w = w.to_lowercase();
                if w.is_empty() || w == "any" {
                    continue;
                }
                let r = RARITY_NAMES
                    .iter()
                    .find(|(n, _)| *n == w)
                    .map(|(_, r)| r.clone())
                    .ok_or_else(|| format!("Unknown rarity: {w} (c, u, r, e, s)"))?;
                if !rarities.contains(&r) {
                    rarities.push(r);
                }
            }
            Command::Rarities(rarities)
        }
        "type" => {
            let w = need("type")?.to_lowercase();
            let t = TYPES
                .iter()
                .find(|(n, _)| n.starts_with(&w))
                .map(|(_, t)| t.clone())
                .ok_or_else(|| format!("Unknown type: {w}"))?;
            Command::Type(t)
        }
        "sets" => Command::Sets(
            rest.split([' ', ','])
                .filter(|s| !s.is_empty() && *s != "any")
                .map(str::to_uppercase)
                .collect(),
        ),
        "tag" => Command::Tag(rest.to_string()),
        "champion" => Command::Champion(rest.to_string()),
        "energy" | "power" | "might" => {
            let stat = match spec.name {
                "energy" => Stat::Energy,
                "power" => Stat::Power,
                _ => Stat::Might,
            };
            let (lo, hi) = parse_range(rest)?;
            Command::Range(stat, lo, hi)
        }
        "price" => match parse_price_range(rest)? {
            // One exact price is never what's meant.
            (Some(lo), Some(hi)) if lo == hi => {
                return Err(format!(
                    "Give a price range: {rest}+, -{rest} or e.g. 1-{rest}"
                ));
            }
            (lo, hi) => Command::PriceRange(lo, hi),
        },
        "sort" => parse_sort(rest)?,
        "printings" => Command::Printings,
        "links" => Command::Links,
        "draw" => Command::Draw,
        "tokens" => Command::Tokens,
        "undo" => Command::Undo,
        "redo" => Command::Redo,
        "help" => Command::Help,
        other => return Err(format!("Not a command: {other}")),
    })
}

/// Live data the completions draw on.
#[derive(Debug, Default, Clone)]
pub struct CompletionSource {
    pub decks: Vec<String>,
    pub sets: Vec<String>,
    pub tags: Vec<String>,
    pub champions: Vec<String>,
    /// `.txt` files in the current directory.
    pub files: Vec<String>,
    /// `.json` files here and in `data/`.
    pub json_files: Vec<String>,
}

/// One completion: the text inserted and a description.
pub type Candidate = (String, String);

/// Completes the command line up to the cursor. Returns the char index the
/// replaced word starts at, and the candidates for it.
pub fn complete(before_cursor: &str, src: &CompletionSource) -> (usize, Vec<Candidate>) {
    let chars: Vec<char> = before_cursor.chars().collect();
    let Some(space) = chars.iter().position(|c| c.is_whitespace()) else {
        // The command name.
        let typed = before_cursor;
        let mut out: Vec<Candidate> = SPECS
            .iter()
            .filter(|s| s.name.starts_with(typed))
            .map(|s| {
                let desc = if s.usage.is_empty() {
                    s.desc.to_string()
                } else {
                    format!("{} {}", s.usage, s.desc)
                };
                (s.name.to_string(), desc)
            })
            .collect();
        out.sort_by_key(|(n, _)| n.len() != typed.len());
        return (0, out);
    };
    let word: String = chars[..space].iter().collect();
    let Some(spec) = find_spec(&word) else {
        return (0, Vec::new());
    };
    let args_start = space
        + chars[space..]
            .iter()
            .take_while(|c| c.is_whitespace())
            .count();
    let args: String = chars[args_start..].iter().collect();

    // Deck names contain spaces, so they complete from the whole argument.
    if spec.arg == Arg::Deck {
        return (args_start, matching(&src.decks, &args));
    }
    // The last word starts after the last space or comma.
    let last_start = args_start
        + args
            .char_indices()
            .rfind(|(_, c)| c.is_whitespace() || *c == ',')
            .map_or(0, |(i, c)| args[..i + c.len_utf8()].chars().count());
    let last: String = chars[last_start..].iter().collect();
    let list = |items: &[&str]| -> Vec<String> { items.iter().map(|s| s.to_string()).collect() };
    let cands = match spec.arg {
        Arg::None | Arg::Text | Arg::Deck | Arg::Range => Vec::new(),
        Arg::Sort => {
            // The field, then the order.
            let words = args.split_whitespace().count() + usize::from(last.is_empty());
            if words <= 1 {
                let names: Vec<&str> = SortField::ALL.iter().map(|(_, n)| *n).collect();
                matching(&list(&names), &last)
            } else {
                matching(&list(&["asc", "desc"]), &last)
            }
        }
        Arg::File => matching(&src.files, &last),
        Arg::Json => matching(&src.json_files, &last),
        Arg::Export => EXPORT_KINDS
            .iter()
            .filter(|(_, n, _)| n.starts_with(&last))
            .map(|(_, n, d)| (n.to_string(), d.to_string()))
            .collect(),
        Arg::Domains => {
            let mut names: Vec<&str> = DOMAINS.iter().map(|(n, _)| *n).collect();
            names.push("any");
            matching(&list(&names), &last)
        }
        Arg::Rarities => matching(&list(&["c", "u", "r", "e", "s", "any"]), &last),
        Arg::Type => matching(
            &list(&TYPES.iter().map(|(n, _)| *n).collect::<Vec<_>>()),
            &last,
        ),
        Arg::Sets => matching(&src.sets, &last),
        // Tags and champion names contain spaces: complete the whole
        // argument.
        Arg::Tag => return (args_start, matching(&src.tags, &args)),
        Arg::Champion => return (args_start, matching(&src.champions, &args)),
    };
    (last_start, cands)
}

/// Items starting with `typed` (case-insensitively), then items containing
/// it.
fn matching(items: &[String], typed: &str) -> Vec<Candidate> {
    let t = typed.to_lowercase();
    let mut prefix = Vec::new();
    let mut infix = Vec::new();
    for item in items {
        let l = item.to_lowercase();
        if l.starts_with(&t) {
            prefix.push((item.clone(), String::new()));
        } else if l.contains(&t) {
            infix.push((item.clone(), String::new()));
        }
    }
    prefix.extend(infix);
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abbreviations_and_aliases() {
        assert_eq!(parse("q"), Ok(Command::Quit));
        assert_eq!(parse("q!"), Ok(Command::Quit));
        assert_eq!(parse("x"), Ok(Command::WriteQuit));
        assert_eq!(parse("w"), Ok(Command::Write));
        assert_eq!(
            parse("e Kai'Sa Tempo"),
            Ok(Command::Edit("Kai'Sa Tempo".into()))
        );
        assert_eq!(parse("noh"), Ok(Command::NoHlSearch));
        assert_eq!(parse("ana"), Ok(Command::View(ViewName::Analysis)));
        assert!(parse("ne").is_err(), "below the minimum abbreviation");
        assert!(parse("frobnicate").unwrap_err().contains("Not a command"));
        assert!(parse("w extra").unwrap_err().contains("Trailing"));
        assert!(parse("e").unwrap_err().contains("Argument required"));
    }

    #[test]
    fn filter_commands() {
        assert_eq!(
            parse("domain Fury, mi"),
            Ok(Command::Domains(vec![Domain::Fury, Domain::Mind]))
        );
        assert_eq!(parse("dom any"), Ok(Command::Domains(Vec::new())));
        assert!(parse("domain void").is_err());
        assert_eq!(
            parse("rarity r, E"),
            Ok(Command::Rarities(vec![Rarity::Rare, Rarity::Epic]))
        );
        assert_eq!(parse("rarity any"), Ok(Command::Rarities(Vec::new())));
        assert!(parse("rarity lr").is_err());
        assert_eq!(parse("ty sp"), Ok(Command::Type(Some(CardType::Spell))));
        assert_eq!(parse("type any"), Ok(Command::Type(None)));
        assert_eq!(
            parse("sets ogn, sfd"),
            Ok(Command::Sets(vec!["OGN".into(), "SFD".into()]))
        );
        assert_eq!(
            parse("champion Kai'Sa"),
            Ok(Command::Champion("Kai'Sa".into()))
        );
        assert_eq!(
            parse("tag Bandle City"),
            Ok(Command::Tag("Bandle City".into()))
        );
        assert_eq!(
            parse("export png"),
            Ok(Command::Export(Some(ExportKind::Png)))
        );
        assert!(parse("export msa").is_err());
    }

    #[test]
    fn sorts() {
        use SortField as F;
        use SortOrder::{Asc, Desc};
        assert_eq!(parse("sort"), Ok(Command::Sort(F::Code, Asc)));
        assert_eq!(parse("sort price"), Ok(Command::Sort(F::Price, Desc)));
        assert_eq!(parse("so pr asc"), Ok(Command::Sort(F::Price, Asc)));
        assert_eq!(parse("sort ch"), Ok(Command::Sort(F::Change, Desc)));
        assert_eq!(parse("sort Name desc"), Ok(Command::Sort(F::Name, Desc)));
        assert_eq!(parse("sort owned"), Ok(Command::Sort(F::Owned, Desc)));
        assert!(parse("sort colour").is_err());
        assert!(parse("sort price sideways").is_err());
        assert!(parse("sort price asc now").is_err());
    }

    #[test]
    fn price_ranges() {
        assert_eq!(parse("price 5+"), Ok(Command::PriceRange(Some(500), None)));
        assert_eq!(
            parse("pri $0.5-2"),
            Ok(Command::PriceRange(Some(50), Some(200)))
        );
        assert_eq!(
            parse("price -1.25"),
            Ok(Command::PriceRange(None, Some(125)))
        );
        assert_eq!(parse("price any"), Ok(Command::PriceRange(None, None)));
        assert!(parse("price 5").is_err(), "one exact price");
        assert!(parse("price 5-1").is_err());
        assert!(parse("price cheap").is_err());
    }

    #[test]
    fn stat_ranges() {
        assert_eq!(
            parse("energy 3"),
            Ok(Command::Range(Stat::Energy, Some(3), Some(3)))
        );
        assert_eq!(
            parse("pow 1-2"),
            Ok(Command::Range(Stat::Power, Some(1), Some(2)))
        );
        assert_eq!(
            parse("might 5+"),
            Ok(Command::Range(Stat::Might, Some(5), None))
        );
        assert_eq!(
            parse("energy -2"),
            Ok(Command::Range(Stat::Energy, None, Some(2)))
        );
        assert_eq!(
            parse("energy"),
            Ok(Command::Range(Stat::Energy, None, None))
        );
        assert!(parse("energy 4-2").is_err());
        assert!(parse("energy lots").is_err());
    }

    #[test]
    fn completes_names_and_args() {
        let src = CompletionSource {
            decks: vec!["Kai'Sa Tempo".into(), "Fury Aggro".into()],
            sets: vec!["OGN".into(), "OGS".into(), "SFD".into()],
            tags: vec!["Bandle City".into(), "Bilgewater".into()],
            ..Default::default()
        };
        let (start, c) = complete("ex", &src);
        assert_eq!(start, 0);
        assert_eq!(c[0].0, "export");
        let (start, c) = complete("e Ka", &src);
        assert_eq!((start, c[0].0.as_str()), (2, "Kai'Sa Tempo"));
        let (start, c) = complete("sets OGN O", &src);
        assert_eq!(start, 9);
        assert_eq!(
            c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["OGN", "OGS"]
        );
        let (start, c) = complete("tag Bandle C", &src);
        assert_eq!((start, c[0].0.as_str()), (4, "Bandle City"));
        let (_, c) = complete("export ", &src);
        let names: Vec<&str> = c.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, ["txt", "clip", "png", "note", "code"]);
        assert_eq!(
            parse("export note"),
            Ok(Command::Export(Some(ExportKind::Note)))
        );
        let names = |line: &str| -> Vec<String> {
            complete(line, &src).1.into_iter().map(|x| x.0).collect()
        };
        assert_eq!(names("sort p"), ["power", "price"]);
        assert_eq!(names("sort price "), ["asc", "desc"]);
        assert_eq!(names("sort price d"), ["desc"]);
        assert_eq!(
            parse("export code"),
            Ok(Command::Export(Some(ExportKind::Code)))
        );
        // Every command parses by its full name (arguments aside).
        for s in SPECS {
            let line = if s.arg == Arg::None {
                s.name.to_string()
            } else {
                format!("{} x", s.name)
            };
            let r = parse(&line);
            assert!(
                r.is_ok() || !r.unwrap_err().contains("Not a command"),
                "{}",
                s.name
            );
        }
    }

    #[test]
    fn bang_forces_a_sync() {
        assert_eq!(parse("push"), Ok(Command::Push { force: false }));
        assert_eq!(parse("push!"), Ok(Command::Push { force: true }));
        assert_eq!(parse("sess"), Ok(Command::Session { reset: false }));
        assert_eq!(parse("session!"), Ok(Command::Session { reset: true }));
        assert_eq!(parse("pul!"), Ok(Command::Pull { force: true }));
        assert_eq!(parse("q!"), Ok(Command::Quit));
        assert!(parse("edit! x").is_err());
    }

    #[test]
    fn documented_short_forms_parse() {
        for (short, full) in [
            ("ren x", "rename"),
            ("cl", "clone"),
            ("im", "import"),
            ("exp", "export"),
            ("importc", "importcards"),
            ("updatec", "updatecards"),
            ("updatep", "updateprices"),
            ("so price", "sort"),
            ("pri 5+", "price"),
            ("pus", "push"),
            ("pul!", "pull"),
            ("lib", "library"),
            ("deck", "decks"),
            ("ana", "analysis"),
            ("coll", "collection"),
            ("assign", "assignments"),
            ("boxes", "assignments"),
            ("link x", "link"),
            ("unl", "unlink"),
            ("comp x", "compare"),
            ("comp", "compare"),
            ("se x", "search"),
            ("noh", "nohlsearch"),
            ("fi", "filter"),
            ("nof", "nofilter"),
            ("dom fury", "domain"),
            ("pl", "playable"),
            ("rar e", "rarity"),
            ("ty unit", "type"),
            ("sets", "sets"),
            ("ta", "tag"),
            ("cha", "champion"),
            ("ene 2", "energy"),
            ("pow 1", "power"),
            ("mig 3+", "might"),
            ("print", "printings"),
            ("lin", "links"),
            ("dr", "draw"),
            ("tok", "tokens"),
            ("u", "undo"),
            ("red", "redo"),
            ("h", "help"),
        ] {
            assert!(
                parse(short).is_ok(),
                ":{short} should parse as :{full}: {:?}",
                parse(short)
            );
        }
    }
}
