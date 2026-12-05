//! Riftbound deck codes: a deck as one shareable string, e.g.
//! `CMAAAAAAAAAACAQAAAVKMAIAAACAEAAA…`.
//!
//! The format is Piltover Archive's (`@piltoverarchive/riftbound-deck-codes`,
//! Apache-2.0), itself adapted from Riot's Legends of Runeterra deck codes.
//! A code is unpadded RFC 4648 base32 of these bytes:
//!
//! - A header byte: format 1 in the high nibble, the version (1–6) in the
//!   low one.
//! - The main deck (legend, chosen champion, deck, battlefields and runes),
//!   by copy count from 12 down to 1: for each count, how many groups, then
//!   each group's card count, set byte, variant byte and card numbers.
//!   Counts and numbers are LEB128 varints; sets and variants single bytes.
//! - From version 2, the sideboard, the same way with counts 3 down to 1.
//! - From version 3, the chosen champion: 0 for none, or 1 and the card.
//! - From version 4, a flag byte before each card number: 0 for a plain
//!   number ("042"), 1 for a rune's ("R01"), 2 for a special one ("SP1").
//! - Version 5 is sparse: after the header, a byte saying whether the flags
//!   are present; then each section lists only the counts it uses (how many
//!   counts, then each count and its groups), allowing any count.
//! - Version 6 adds, after the champion, any additional legends.
//!
//! [`encode`] picks the oldest version that holds the deck, as the
//! reference library does, so codes match its byte for byte.

use anyhow::{Result, anyhow, bail};

use super::Deck;

/// Set codes by their byte in a deck code.
const SETS: [&str; 7] = ["OGN", "OGS", "ARC", "SFD", "UNL", "VEN", "RAD"];

const FORMAT: u8 = 1;
const MAX_VERSION: u8 = 6;
const MAIN_COUNTS: u32 = 12;
const SIDEBOARD_COUNTS: u32 = 3;
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// A card as a deck code names it: set, number and variant, e.g. OGN-042a.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CodeCard {
    /// The set's byte: an index into the set table.
    set: u8,
    kind: NumberKind,
    number: u32,
    variant: Variant,
}

/// How a collector number is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum NumberKind {
    /// "042"
    Plain,
    /// "R01"
    Rune,
    /// "SP1"
    Special,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Variant {
    Base,
    /// "a": alternate art.
    Alternate,
    /// "*": signed.
    Signed,
    /// "b"
    B,
}

impl Variant {
    fn from_byte(b: u8) -> Result<Variant> {
        Ok(match b {
            0 => Variant::Base,
            1 => Variant::Alternate,
            2 => Variant::Signed,
            3 => Variant::B,
            _ => bail!("unknown card variant {b}"),
        })
    }

    fn byte(self) -> u8 {
        self as u8
    }

    fn suffix(self) -> &'static str {
        match self {
            Variant::Base => "",
            Variant::Alternate => "a",
            Variant::Signed => "*",
            Variant::B => "b",
        }
    }
}

impl CodeCard {
    /// Reads a printed code: "OGN-042a/298", "OGN-300*", "RAD-R01a",
    /// "VEN-SP1" (the "/298" part is ignored, case too).
    pub fn parse(code: &str) -> Result<CodeCard> {
        let bad = || anyhow!("{code} can't go in a deck code");
        let short = code.split('/').next().unwrap_or(code);
        let (set, rest) = short.split_once('-').ok_or_else(bad)?;
        let set = SETS
            .iter()
            .position(|s| s.eq_ignore_ascii_case(set))
            .ok_or_else(|| anyhow!("{code}: set {set} isn't in deck codes yet"))?;
        let upper = rest.to_ascii_uppercase();
        let (kind, digits) = if let Some(d) = upper.strip_prefix("SP") {
            (NumberKind::Special, d)
        } else if let Some(d) = upper.strip_prefix('R') {
            (NumberKind::Rune, d)
        } else {
            (NumberKind::Plain, upper.as_str())
        };
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let number: u32 = digits[..end].parse().map_err(|_| bad())?;
        let variant = match &digits[end..] {
            "" => Variant::Base,
            "A" => Variant::Alternate,
            "*" | "S" => Variant::Signed,
            "B" => Variant::B,
            _ => return Err(bad()),
        };
        Ok(CodeCard {
            set: set as u8,
            kind,
            number,
            variant,
        })
    }

    /// The card's code without the set size: "OGN-042a", "RAD-R01",
    /// "VEN-SP1", "OGN-300*".
    pub fn code(&self) -> String {
        let number = match self.kind {
            NumberKind::Plain => format!("{:03}", self.number),
            NumberKind::Rune => format!("R{:02}", self.number),
            NumberKind::Special => format!("SP{}", self.number),
        };
        format!(
            "{}-{number}{}",
            SETS[self.set as usize],
            self.variant.suffix()
        )
    }

    fn flag(&self) -> u8 {
        self.kind as u8
    }
}

/// A deck as a code holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeDeck {
    /// Every main-deck card and its copies, the chosen champion's included.
    pub main: Vec<(CodeCard, u32)>,
    pub sideboard: Vec<(CodeCard, u32)>,
    pub champion: Option<CodeCard>,
    /// Legends beyond the one in the main deck (version 6).
    pub legends: Vec<CodeCard>,
}

impl CodeDeck {
    /// `deck` as a code holds it: the chosen champion's copy counts in the
    /// main deck, as well as being named.
    pub fn of(deck: &Deck) -> Result<CodeDeck> {
        let mut main: Vec<(CodeCard, u32)> = Vec::new();
        for e in deck.main_entries().iter().filter(|e| e.quantity > 0) {
            let card = CodeCard::parse(&e.card_code)?;
            match main.iter_mut().find(|(c, _)| *c == card) {
                Some((_, n)) => *n += e.quantity as u32,
                None => main.push((card, e.quantity as u32)),
            }
        }
        let sideboard = deck
            .sideboard
            .iter()
            .filter(|e| e.quantity > 0)
            .map(|e| Ok((CodeCard::parse(&e.card_code)?, e.quantity as u32)))
            .collect::<Result<_>>()?;
        Ok(CodeDeck {
            main,
            sideboard,
            champion: deck.champion.as_deref().map(CodeCard::parse).transpose()?,
            legends: Vec::new(),
        })
    }
}

/// Whether `s` looks like a deck code rather than a decklist or a path:
/// one word of base32 starting with format 1's header.
pub fn looks_like_code(s: &str) -> bool {
    let s = s.trim();
    s.len() >= 8
        && s.starts_with(['C', 'c'])
        && s.bytes()
            .all(|b| ALPHABET.contains(&b.to_ascii_uppercase()))
}

// ── Decoding ────────────────────────────────────────────────────────────────

pub fn decode(code: &str) -> Result<CodeDeck> {
    let bytes = base32_decode(code.trim())?;
    let mut r = Reader {
        bytes: &bytes,
        at: 0,
    };
    let header = r.byte()?;
    let (format, version) = (header >> 4, header & 0x0f);
    if format != FORMAT {
        bail!("not a Riftbound deck code (format {format})");
    }
    if version > MAX_VERSION {
        bail!("deck code version {version} is newer than this rift-shell reads ({MAX_VERSION})");
    }
    let mut deck = CodeDeck::default();
    if version >= 5 {
        let flagged = match r.byte()? {
            0 => false,
            1 => true,
            b => bail!("bad deck code (prefix {b})"),
        };
        deck.main = r.sparse_section(flagged)?;
        deck.sideboard = r.sparse_section(flagged)?;
        deck.champion = r.champion(flagged)?;
        if version >= 6 {
            for _ in 0..r.varint()? {
                deck.legends.push(r.card_ref(flagged)?);
            }
        }
    } else {
        let flagged = version >= 4;
        deck.main = r.section(MAIN_COUNTS, flagged)?;
        if version >= 2 {
            deck.sideboard = r.section(SIDEBOARD_COUNTS, flagged)?;
        }
        if version >= 3 {
            deck.champion = r.champion(flagged)?;
        }
    }
    Ok(deck)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self
            .bytes
            .get(self.at)
            .ok_or_else(|| anyhow!("deck code is cut short"))?;
        self.at += 1;
        Ok(b)
    }

    fn varint(&mut self) -> Result<u32> {
        let mut value: u64 = 0;
        for shift in (0..35).step_by(7) {
            let b = self.byte()?;
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return u32::try_from(value).map_err(|_| anyhow!("bad deck code (number too big)"));
            }
        }
        bail!("bad deck code (number too long)")
    }

    fn set(&mut self) -> Result<u8> {
        let set = self.byte()?;
        if usize::from(set) >= SETS.len() {
            bail!("deck code uses a set this rift-shell doesn't know yet (set {set})");
        }
        Ok(set)
    }

    /// A card number, after its flag when `flagged`.
    fn number(&mut self, flagged: bool) -> Result<(NumberKind, u32)> {
        let kind = if flagged {
            match self.byte()? {
                0 => NumberKind::Plain,
                1 => NumberKind::Rune,
                2 => NumberKind::Special,
                b => bail!("bad deck code (number flag {b})"),
            }
        } else {
            NumberKind::Plain
        };
        Ok((kind, self.varint()?))
    }

    /// One group: card count, set, variant, then the numbers.
    fn group(&mut self, copies: u32, flagged: bool, out: &mut Vec<(CodeCard, u32)>) -> Result<()> {
        let n = self.varint()?;
        let set = self.set()?;
        let variant = Variant::from_byte(self.byte()?)?;
        for _ in 0..n {
            let (kind, number) = self.number(flagged)?;
            out.push((
                CodeCard {
                    set,
                    kind,
                    number,
                    variant,
                },
                copies,
            ));
        }
        Ok(())
    }

    fn section(&mut self, max: u32, flagged: bool) -> Result<Vec<(CodeCard, u32)>> {
        let mut out = Vec::new();
        for copies in (1..=max).rev() {
            for _ in 0..self.varint()? {
                self.group(copies, flagged, &mut out)?;
            }
        }
        Ok(out)
    }

    fn sparse_section(&mut self, flagged: bool) -> Result<Vec<(CodeCard, u32)>> {
        let mut out = Vec::new();
        for _ in 0..self.varint()? {
            let copies = self.varint()?;
            for _ in 0..self.varint()? {
                self.group(copies, flagged, &mut out)?;
            }
        }
        Ok(out)
    }

    fn card_ref(&mut self, flagged: bool) -> Result<CodeCard> {
        let set = self.set()?;
        let variant = Variant::from_byte(self.byte()?)?;
        let (kind, number) = self.number(flagged)?;
        Ok(CodeCard {
            set,
            kind,
            number,
            variant,
        })
    }

    fn champion(&mut self, flagged: bool) -> Result<Option<CodeCard>> {
        match self.byte()? {
            0 => Ok(None),
            1 => Ok(Some(self.card_ref(flagged)?)),
            b => bail!("bad deck code (champion marker {b})"),
        }
    }
}

fn base32_decode(code: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(code.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in code.bytes() {
        let v = ALPHABET
            .iter()
            .position(|&a| a == c.to_ascii_uppercase())
            .ok_or_else(|| anyhow!("not a deck code: {:?} isn't base32", c as char))?;
        buffer = (buffer << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

// ── Encoding ────────────────────────────────────────────────────────────────

pub fn encode(deck: &CodeDeck) -> Result<String> {
    let all = || deck.main.iter().chain(&deck.sideboard).map(|(c, _)| c);
    let refs = || all().chain(&deck.champion).chain(&deck.legends);
    if let Some((c, _)) = deck
        .main
        .iter()
        .chain(&deck.sideboard)
        .find(|(_, n)| *n == 0)
    {
        bail!("{} has no copies", c.code());
    }
    let over = deck.main.iter().any(|(_, n)| *n > MAIN_COUNTS)
        || deck.sideboard.iter().any(|(_, n)| *n > SIDEBOARD_COUNTS);
    let special = refs().any(|c| c.kind == NumberKind::Special);
    let rune = refs().any(|c| c.kind == NumberKind::Rune);
    let version = if !deck.legends.is_empty() {
        6
    } else if over || special {
        5
    } else if rune {
        4
    } else {
        3
    };
    let flagged = if version >= 5 {
        rune || special
    } else {
        version >= 4
    };

    let mut out = vec![(FORMAT << 4) | version];
    if version >= 5 {
        out.push(u8::from(flagged));
        sparse_section(&mut out, &deck.main, flagged);
        sparse_section(&mut out, &deck.sideboard, flagged);
    } else {
        section(&mut out, &deck.main, MAIN_COUNTS, flagged);
        section(&mut out, &deck.sideboard, SIDEBOARD_COUNTS, flagged);
    }
    match &deck.champion {
        Some(c) => {
            out.push(1);
            card_ref(&mut out, c, flagged);
        }
        None => out.push(0),
    }
    if version >= 6 {
        varint(&mut out, deck.legends.len() as u32);
        for c in &deck.legends {
            card_ref(&mut out, c, flagged);
        }
    }
    Ok(base32_encode(&out))
}

/// The cards with `copies` copies, grouped by set then variant, each
/// group's cards in number order (plain, then rune, then special).
fn groups(cards: &[(CodeCard, u32)], copies: u32) -> Vec<Vec<&CodeCard>> {
    let mut at: Vec<&CodeCard> = cards
        .iter()
        .filter(|(_, n)| *n == copies)
        .map(|(c, _)| c)
        .collect();
    at.sort_by_key(|c| (c.set, c.variant, c.kind, c.number));
    let mut out: Vec<Vec<&CodeCard>> = Vec::new();
    for c in at {
        match out.last_mut() {
            Some(g) if g[0].set == c.set && g[0].variant == c.variant => g.push(c),
            _ => out.push(vec![c]),
        }
    }
    out
}

fn write_groups(out: &mut Vec<u8>, groups: &[Vec<&CodeCard>], flagged: bool) {
    varint(out, groups.len() as u32);
    for g in groups {
        varint(out, g.len() as u32);
        out.push(g[0].set);
        out.push(g[0].variant.byte());
        for c in g {
            if flagged {
                out.push(c.flag());
            }
            varint(out, c.number);
        }
    }
}

fn section(out: &mut Vec<u8>, cards: &[(CodeCard, u32)], max: u32, flagged: bool) {
    for copies in (1..=max).rev() {
        write_groups(out, &groups(cards, copies), flagged);
    }
}

fn sparse_section(out: &mut Vec<u8>, cards: &[(CodeCard, u32)], flagged: bool) {
    let mut counts: Vec<u32> = cards.iter().map(|(_, n)| *n).collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    counts.dedup();
    varint(out, counts.len() as u32);
    for copies in counts {
        varint(out, copies);
        write_groups(out, &groups(cards, copies), flagged);
    }
}

fn card_ref(out: &mut Vec<u8>, c: &CodeCard, flagged: bool) {
    out.push(c.set);
    out.push(c.variant.byte());
    if flagged {
        out.push(c.flag());
    }
    varint(out, c.number);
}

fn varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Calm/Chaos Vex deck, from another deck builder.
    const VEX: &str = "CMAAAAAAAAAACAQAAAVKMAIAAACAEAAAFWYACAIDACIQCAYFAAVSYYYBAYAGWAYBAMAIKAICAQADLEIBAEDAA2QFAUAAAOSDVEA2YANAAIAQGABVAYCAAKUAAGBQDEYBSYA4CAIBAUAHEAQGACOQDIYBAAAQEBIAEUUAIAIAACUQCAIDAAWQEBAAHSAACAQGAAUWKAIEACLAC";

    fn card(code: &str) -> CodeCard {
        CodeCard::parse(code).unwrap()
    }

    #[test]
    fn decodes_a_deck_and_encodes_it_back() {
        let deck = decode(VEX).unwrap();
        let copies = |code: &str| {
            deck.main
                .iter()
                .find(|(c, _)| c.code() == code)
                .map(|(_, n)| *n)
        };
        assert_eq!(copies("OGN-042"), Some(6), "Calm Rune");
        assert_eq!(copies("OGN-166"), Some(6), "Chaos Rune");
        assert_eq!(
            copies("UNL-150"),
            Some(1),
            "the champion counts in the deck"
        );
        assert_eq!(deck.main.iter().map(|(_, n)| n).sum::<u32>(), 56);
        assert_eq!(deck.sideboard.iter().map(|(_, n)| n).sum::<u32>(), 10);
        assert_eq!(
            deck.champion.as_ref().map(CodeCard::code).as_deref(),
            Some("UNL-150")
        );
        assert!(deck.legends.is_empty());
        assert_eq!(encode(&deck).unwrap(), VEX);
    }

    #[test]
    fn encodes_a_deck() {
        let deck = Deck {
            champion: Some("OGN-030/298".into()),
            entries: vec![
                crate::models::DeckEntry::new("OGN-030/298", 2),
                crate::models::DeckEntry::new("OGN-007a/298", 6),
            ],
            sideboard: vec![crate::models::DeckEntry::new("OGN-004/298", 2)],
            ..Default::default()
        };
        let code = CodeDeck::of(&deck).unwrap();
        assert_eq!(code.main, [(card("OGN-030"), 3), (card("OGN-007a"), 6)]);
        assert_eq!(code.sideboard, [(card("OGN-004"), 2)]);
        assert_eq!(code.champion, Some(card("OGN-030")));
        assert_eq!(
            decode(&encode(&code).unwrap()).unwrap().champion,
            code.champion
        );
        let token = Deck {
            entries: vec![crate::models::DeckEntry::new("UNL-T04", 1)],
            ..Default::default()
        };
        assert!(CodeDeck::of(&token).is_err());
    }

    #[test]
    fn card_codes_round_trip() {
        for (printed, code) in [
            ("OGN-042a/298", "OGN-042a"),
            ("ogn-300*/298", "OGN-300*"),
            ("OGN-300s", "OGN-300*"),
            ("RAD-R01a", "RAD-R01a"),
            ("VEN-SP01", "VEN-SP1"),
            ("SFD-007b/221", "SFD-007b"),
        ] {
            assert_eq!(card(printed).code(), code, "{printed}");
        }
        for bad in ["UNL-T04", "XYZ-001", "OGN-abc", "OGN-001c", "OGN001"] {
            assert!(CodeCard::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn picks_the_version_a_deck_needs() {
        let deck = |main: Vec<(&str, u32)>| CodeDeck {
            main: main.into_iter().map(|(c, n)| (card(c), n)).collect(),
            ..Default::default()
        };
        let version = |d: &CodeDeck| base32_decode(&encode(d).unwrap()).unwrap()[0] & 0x0f;
        let plain = deck(vec![("OGN-001", 3), ("OGN-002a", 1)]);
        let runes = deck(vec![("OGN-001", 3), ("RAD-R01", 6)]);
        let special = deck(vec![("VEN-SP1", 1), ("RAD-R01a", 6)]);
        let many = deck(vec![("OGN-007", 14)]);
        let legends = CodeDeck {
            legends: vec![card("OGN-247")],
            ..plain.clone()
        };
        for (d, v) in [
            (&plain, 3),
            (&runes, 4),
            (&special, 5),
            (&many, 5),
            (&legends, 6),
        ] {
            assert_eq!(version(d), v);
            let back = decode(&encode(d).unwrap()).unwrap();
            let mut want = d.main.clone();
            let mut got = back.main.clone();
            want.sort();
            got.sort();
            assert_eq!(got, want, "version {v}");
            assert_eq!(back.legends, d.legends);
        }
    }

    #[test]
    fn rejects_what_it_cant_read() {
        assert!(looks_like_code(VEX) && looks_like_code(&VEX.to_lowercase()));
        assert!(!looks_like_code("vex.txt") && !looks_like_code("1 OGN-001/298"));
        assert!(decode("C").is_err(), "cut short");
        assert!(decode("CM!A").is_err(), "not base32");
        // Version 7, format 2, and set 9.
        assert!(
            decode(&base32_encode(&[0x17, 0]))
                .unwrap_err()
                .to_string()
                .contains("newer")
        );
        assert!(decode(&base32_encode(&[0x23])).is_err());
        let set9 = [0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 9, 0, 1];
        assert!(
            decode(&base32_encode(&set9))
                .unwrap_err()
                .to_string()
                .contains("set 9")
        );
        assert!(
            encode(&CodeDeck {
                main: vec![(card("OGN-001"), 0)],
                ..Default::default()
            })
            .is_err()
        );
    }
}
