//! Fetching the card data from Riot's public card gallery feed, the one
//! behind <https://playriftbound.com/en-us/card-gallery/>.
//!
//! The feed is undocumented, so fetching is defensive: pages are retried,
//! and a refresh fails (leaving the old data in place) on a malformed or
//! repeated page, conflicting records, an early empty page, a total that
//! changes mid-fetch, a much smaller result, or a set that disappears.
//!
//! Records are normalized into [`CardRecord`]s but otherwise kept as Riot
//! has them, errors included; [`crate::models::corrections`] fixes those
//! when the data is loaded.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::models::{
    Attributes, CardRecord, Image, Printing, SCHEMA_VERSION, SetInfo, SetRef, Snapshot, Source,
    Text,
};

pub const GALLERY: &str = "https://content.publishing.riotgames.com/publishing-content/v2.0/public/channel/riftbound_website/list/";
pub const GALLERY_PAGE: &str = "https://playriftbound.com/en-us/card-gallery/";
pub const LOCALE: &str = "en_US";
const CARDS_LIST: &str = "riftbound_gallery_cards";
const SETS_LIST: &str = "riftbound_gallery_sets";
const PAGE_SIZE: usize = 200;
/// No feed is this big; past it, pagination has gone wrong.
const PAGE_LIMIT: usize = 20_000;
/// Between pages, to go easy on Riot's servers.
const PAGE_PAUSE: Duration = Duration::from_millis(250);
const ATTEMPTS: u32 = 3;

/// Fetches JSON. The real one is [`Http`]; tests stand in their own.
pub trait Fetcher {
    fn get(&mut self, url: &str) -> Result<Value>;
    /// Waits between pages.
    fn wait(&mut self, _d: Duration) {}
}

/// Fetches over HTTPS, retrying failures.
pub struct Http {
    agent: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        Self::with_timeout(Duration::from_secs(20))
    }
}

impl Http {
    /// With each request given up to `timeout`, e.g. for big downloads.
    pub fn with_timeout(timeout: Duration) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .build()
            .into();
        Self { agent }
    }
}

impl Http {
    fn get_once(&self, url: &str) -> Result<Value> {
        let mut resp = self
            .agent
            .get(url)
            .header("Accept", "application/json")
            .header("User-Agent", "rift-shell")
            .call()?;
        if resp.status() != 200 {
            bail!("{} returned HTTP {}", url, resp.status().as_u16());
        }
        let body = resp
            .body_mut()
            .with_config()
            .limit(32 * 1024 * 1024)
            .read_to_string()?;
        Ok(serde_json::from_str(&body)?)
    }
}

impl Http {
    /// Downloads a file of up to `limit` bytes; `None` if it isn't there
    /// (HTTP 404). Retries other failures.
    pub fn get_bytes(&self, url: &str, limit: u64) -> Result<Option<Vec<u8>>> {
        let mut attempt = 0;
        loop {
            let result = self
                .agent
                .get(url)
                .header("User-Agent", "rift-shell")
                .call()
                .map_err(anyhow::Error::from)
                .and_then(|mut resp| {
                    Ok(resp.body_mut().with_config().limit(limit).read_to_vec()?)
                });
            match result {
                Ok(bytes) => return Ok(Some(bytes)),
                Err(e)
                    if matches!(
                        e.downcast_ref::<ureq::Error>(),
                        Some(ureq::Error::StatusCode(404))
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) if attempt + 1 >= ATTEMPTS => {
                    return Err(e.context(format!("download {url}")));
                }
                Err(_) => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(500 * u64::from(attempt)));
                }
            }
        }
    }
}

impl Fetcher for Http {
    fn get(&mut self, url: &str) -> Result<Value> {
        let mut attempt = 0;
        loop {
            match self.get_once(url) {
                Ok(v) => return Ok(v),
                Err(e) if attempt + 1 >= ATTEMPTS => {
                    return Err(e.context(format!("fetch {url}")));
                }
                Err(_) => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(500 * u64::from(attempt)));
                }
            }
        }
    }

    fn wait(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Every row of one of the gallery's lists, in feed order, page by page.
pub fn fetch_rows(list: &str, f: &mut dyn Fetcher) -> Result<Vec<Value>> {
    let mut rows: Vec<Value> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut expected: Option<u64> = None;
    for from in (0..PAGE_LIMIT).step_by(PAGE_SIZE) {
        let url = format!("{GALLERY}{list}?locale={LOCALE}&from={from}&limit={PAGE_SIZE}");
        let payload = f.get(&url)?;
        let data = payload
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("malformed gallery page"))?;
        if let Some(total) = payload
            .pointer("/metadata/totalItems")
            .and_then(Value::as_u64)
        {
            if expected.is_some_and(|e| e != total) {
                bail!("the gallery changed while it was being fetched; try again later");
            }
            expected = Some(total);
        }
        if data.is_empty() {
            if expected.is_some_and(|e| (from as u64) < e) {
                bail!("unexpected empty gallery page");
            }
            return Ok(rows);
        }
        let mut added = 0;
        for row in data {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| anyhow!("gallery record has no ID"))?;
            match index.get(id) {
                Some(&i) if rows[i] != *row => bail!("conflicting gallery records for {id}"),
                Some(_) => {}
                None => {
                    index.insert(id.to_string(), rows.len());
                    rows.push(row.clone());
                    added += 1;
                }
            }
        }
        if added == 0 {
            bail!("gallery pagination repeated a page");
        }
        // A page can hold fewer visible rows than its size, so a short page
        // doesn't mean the end; the advertised total does.
        if expected.is_some_and(|e| (from + PAGE_SIZE) as u64 >= e) {
            return Ok(rows);
        }
        f.wait(PAGE_PAUSE);
    }
    bail!("the gallery passed the pagination safety limit")
}

/// Fetches and normalizes the whole gallery.
pub fn fetch_snapshot(f: &mut dyn Fetcher) -> Result<Snapshot> {
    let cards = fetch_rows(CARDS_LIST, f).context("fetch cards")?;
    let sets = fetch_rows(SETS_LIST, f).context("fetch sets")?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    build_snapshot(&cards, &sets, now)
}

/// Refuses a fetched snapshot that looks broken next to the data it would
/// replace: well under the previous card count, or missing a set.
pub fn check_refresh(
    new: &Snapshot,
    previous_total: usize,
    previous_sets: &[String],
) -> Result<()> {
    let floor = 100.max(previous_total * 95 / 100);
    if (new.total as usize) < floor {
        bail!(
            "the gallery returned only {} cards (had {previous_total}); the card data wasn't replaced",
            new.total
        );
    }
    let missing: Vec<&str> = previous_sets
        .iter()
        .filter(|old| !new.sets.iter().any(|s| s.id == **old))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        bail!(
            "sets disappeared from the gallery ({}); the card data wasn't replaced",
            missing.join(", ")
        );
    }
    Ok(())
}

/// Builds a snapshot from the gallery's card and set rows.
pub fn build_snapshot(
    raw_cards: &[Value],
    raw_sets: &[Value],
    fetched_at: String,
) -> Result<Snapshot> {
    if raw_cards.is_empty() || raw_sets.is_empty() {
        bail!("empty gallery snapshot");
    }
    let mut cards: Vec<CardRecord> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for raw in raw_cards {
        let card = normalize_card(raw)?;
        match index.get(&card.id) {
            Some(&i) if cards[i] != card => bail!("conflicting printing ID: {}", card.id),
            Some(_) => {}
            None => {
                index.insert(card.id.clone(), cards.len());
                cards.push(card);
            }
        }
    }

    let mut sets: Vec<SetInfo> = Vec::new();
    for raw in raw_sets {
        let set: FeedSet = serde_json::from_value(raw.clone()).context("read gallery set")?;
        let (Some(id), Some(name)) = (set.id.filter(|s| !s.is_empty()), set.name) else {
            bail!("incomplete gallery set");
        };
        let id = id.to_uppercase();
        sets.retain(|s| s.id != id);
        sets.push(SetInfo {
            id,
            name,
            collector_number_max: set.collector_number_max,
            known_printings: 0,
        });
    }
    // Sets only cards name are kept, without a collector number count.
    for card in &cards {
        if !sets.iter().any(|s| s.id == card.set.id) {
            sets.push(SetInfo {
                id: card.set.id.clone(),
                name: card.set.name.clone(),
                collector_number_max: None,
                known_printings: 0,
            });
        }
    }

    let mut snapshot = Snapshot {
        schema_version: SCHEMA_VERSION,
        locale: LOCALE.into(),
        fetched_at,
        source: Source {
            name: "Riot public card gallery".into(),
            page: GALLERY_PAGE.into(),
            cards: format!("{GALLERY}{CARDS_LIST}"),
            sets: format!("{GALLERY}{SETS_LIST}"),
        },
        total: 0,
        sets,
        cards,
    };
    tidy(&mut snapshot);
    Ok(snapshot)
}

/// Sorts a snapshot's cards (by set, then code) and sets, and counts them.
fn tidy(s: &mut Snapshot) {
    s.cards.sort_by(|a, b| {
        let code = |c: &CardRecord| c.public_code.clone().unwrap_or_else(|| c.id.clone());
        a.set
            .id
            .cmp(&b.set.id)
            .then_with(|| natural_cmp(&code(a), &code(b)))
            .then_with(|| a.id.cmp(&b.id))
    });
    s.sets.sort_by(|a, b| a.id.cmp(&b.id));
    for set in &mut s.sets {
        set.known_printings = s.cards.iter().filter(|c| c.set.id == set.id).count() as u32;
    }
    s.total = s.cards.len() as u32;
}

/// Keeps the cards of `old` that `new` lacks: the gallery sometimes stops
/// listing a card (SFD-054 Jax - Unmatched vanished in December 2026), and
/// a deck holding it would lose it. Returns the codes kept.
pub fn carry_forward(new: &mut Snapshot, old: &Snapshot) -> Vec<String> {
    let missing: Vec<CardRecord> = old
        .cards
        .iter()
        .filter(|c| !new.cards.iter().any(|n| n.id == c.id))
        .cloned()
        .collect();
    let codes = missing
        .iter()
        .map(|c| c.public_code.clone().unwrap_or_else(|| c.id.clone()))
        .collect();
    for card in &missing {
        if !new.sets.iter().any(|s| s.id == card.set.id)
            && let Some(set) = old.sets.iter().find(|s| s.id == card.set.id)
        {
            new.sets.push(set.clone());
        }
    }
    new.cards.extend(missing);
    tidy(new);
    codes
}

// ── The feed's records ──────────────────────────────────────────────────────

/// Fields that are null or missing read as their default.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FeedCard {
    id: Option<String>,
    public_code: Option<String>,
    collector_number: Option<u32>,
    name: Option<String>,
    subtitle: Option<Subtitle>,
    set: Option<Valued<FeedSetRef>>,
    card_type: Option<FeedCardType>,
    rarity: Option<Valued<Labelled>>,
    domain: Option<Values>,
    energy: Option<Valued<Stat>>,
    power: Option<Valued<Stat>>,
    might: Option<Valued<Stat>>,
    might_bonus: Option<Valued<Stat>>,
    text: Option<Rich>,
    effect: Option<Rich>,
    tags: Option<Tags>,
    flags: Option<Vec<Flag>>,
    card_image: Option<FeedImage>,
    illustrator: Option<Values>,
    orientation: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FeedSet {
    id: Option<String>,
    name: Option<String>,
    collector_number_max: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Valued<T> {
    value: Option<T>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Labelled {
    label: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FeedSetRef {
    id: Option<String>,
    label: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Values {
    values: Option<Vec<Labelled>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FeedCardType {
    #[serde(rename = "type")]
    types: Option<Vec<Labelled>>,
    super_type: Option<Vec<Labelled>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Stat {
    id: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Rich {
    rich_text: Option<Body>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Body {
    body: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Tags {
    tags: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Flag {
    id: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FeedImage {
    url: Option<String>,
    accessibility_text: Option<String>,
    dimensions: Option<Dimensions>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Dimensions {
    width: Option<u32>,
    height: Option<u32>,
}

/// A subtitle is a string, or a labelled value.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Subtitle {
    Text(String),
    Valued { value: Labelled },
    Labelled(Labelled),
}

impl Subtitle {
    fn text(self) -> Option<String> {
        match self {
            Subtitle::Text(s) => Some(s),
            Subtitle::Valued { value } => value.label,
            Subtitle::Labelled(l) => l.label,
        }
    }
}

fn labels(values: Option<Vec<Labelled>>) -> Vec<String> {
    values
        .into_iter()
        .flatten()
        .filter_map(|l| l.label)
        .collect()
}

fn first_label(values: Option<Vec<Labelled>>) -> Option<String> {
    labels(values).into_iter().next()
}

/// A stat's number. Missing, empty and non-numeric values are `None`, and
/// zero is kept.
fn stat(field: Option<Valued<Stat>>) -> Option<u8> {
    let id = field?.value?.id?;
    let n = match id {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) if !s.trim().is_empty() => s.trim().parse().ok()?,
        _ => return None,
    };
    (n.fract() == 0.0 && (0.0..=255.0).contains(&n)).then_some(n as u8)
}

fn rich(field: Option<Rich>) -> String {
    field
        .and_then(|r| r.rich_text)
        .and_then(|b| b.body)
        .unwrap_or_default()
}

/// Turns one gallery record into a [`CardRecord`].
pub fn normalize_card(raw: &Value) -> Result<CardRecord> {
    let raw_id = raw.get("id").and_then(Value::as_str).unwrap_or("(unknown)");
    let feed: FeedCard = serde_json::from_value(raw.clone())
        .with_context(|| format!("read gallery card {raw_id}"))?;
    let incomplete = || anyhow!("incomplete gallery card: {raw_id}");
    let gallery_id = feed.id.filter(|s| !s.is_empty()).ok_or_else(incomplete)?;
    let name = feed.name.filter(|s| !s.is_empty()).ok_or_else(incomplete)?;
    let set = feed
        .set
        .and_then(|s| s.value)
        .filter(|s| s.id.as_deref().is_some_and(|id| !id.is_empty()))
        .ok_or_else(incomplete)?;
    let image = feed.card_image.unwrap_or_default();
    let url = image.url.filter(|u| !u.is_empty()).ok_or_else(incomplete)?;
    if !url.starts_with("https://") {
        bail!("non-HTTPS image URL: {gallery_id}");
    }

    let id = gallery_id.to_lowercase().replace("-star-", "*-");
    let public_code = feed.public_code.filter(|s| !s.is_empty());
    let code = public_code
        .clone()
        .unwrap_or_else(|| id.clone())
        .to_uppercase();
    let flags: Vec<String> = feed
        .flags
        .into_iter()
        .flatten()
        .filter_map(|f| f.id)
        .map(|v| match v {
            Value::String(s) => s.to_lowercase(),
            other => other.to_string().to_lowercase(),
        })
        .collect();
    let alternate_art = number_then(&code, 'A', &['/', '-'])
        || number_then(&id, 'a', &['-'])
        || flags.iter().any(|f| f.contains("alternate"));
    let signature =
        id.contains('*') || code.contains('*') || flags.iter().any(|f| f == "signature");
    let denominator = public_code
        .as_deref()
        .and_then(|c| c.split('/').nth(1))
        .and_then(|d| d.parse::<u32>().ok());
    let overnumbered = matches!((feed.collector_number, denominator), (Some(n), Some(d)) if n > d)
        || flags.iter().any(|f| f == "overnumbered");

    let subtitle = feed.subtitle.and_then(Subtitle::text);
    let display_name = match subtitle.as_deref() {
        Some(s) if !s.is_empty() => format!("{name} - {s}"),
        _ => name.clone(),
    };
    let set_id = set.id.expect("checked above").to_uppercase();
    let set_name = set
        .label
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| set_id.clone());
    let card_type = feed.card_type.unwrap_or_default();

    // A card's own text, and what it gives the unit it's attached to.
    // Without its own text, the effect is the card's text.
    let mut text_rich = rich(feed.text);
    let mut effect_rich = rich(feed.effect);
    if text_rich.is_empty() {
        text_rich = std::mem::take(&mut effect_rich);
    }
    let dims = image.dimensions.unwrap_or_default();

    Ok(CardRecord {
        id,
        gallery_id,
        public_code,
        collector_number: feed.collector_number,
        display_name,
        subtitle,
        set: SetRef {
            id: set_id,
            name: set_name,
        },
        card_type: first_label(card_type.types).map(Into::into),
        supertype: first_label(card_type.super_type).map(Into::into),
        rarity: feed
            .rarity
            .and_then(|r| r.value)
            .and_then(|l| l.label)
            .map(Into::into),
        domains: labels(feed.domain.and_then(|d| d.values))
            .into_iter()
            .map(Into::into)
            .collect(),
        attributes: Attributes {
            energy: stat(feed.energy),
            power: stat(feed.power),
            might: stat(feed.might),
            might_bonus: stat(feed.might_bonus),
        },
        text: Text {
            plain: plain_text(&text_rich),
            rich: text_rich,
        },
        effect: Text {
            plain: plain_text(&effect_rich),
            rich: effect_rich,
        },
        tags: feed.tags.and_then(|t| t.tags).unwrap_or_default(),
        printing: Printing {
            alternate_art,
            signature,
            overnumbered,
        },
        image: Image {
            url,
            width: dims.width.unwrap_or(0),
            height: dims.height.unwrap_or(0),
            alt: image
                .accessibility_text
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| name.clone()),
            artists: labels(feed.illustrator.and_then(|i| i.values)),
        },
        orientation: feed.orientation.filter(|o| !o.is_empty()).map(Into::into),
        name,
    })
}

/// Whether `s` has a digit followed by `letter`, then one of `ends` or the
/// end: the "007a" of an alternate-art code.
fn number_then(s: &str, letter: char, ends: &[char]) -> bool {
    let chars: Vec<char> = s.chars().collect();
    (1..chars.len()).any(|i| {
        chars[i] == letter
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_none_or(|c| ends.contains(c))
    })
}

/// Orders strings with runs of digits compared as numbers: "OGN-9" before
/// "OGN-10".
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let num = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n.trim_start_matches('0').to_string()
                };
                let (x, y) = (num(&mut a), num(&mut b));
                let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if ord.is_ne() {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x
                    .to_lowercase()
                    .cmp(y.to_lowercase())
                    .then_with(|| x.cmp(&y));
                if ord.is_ne() {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// HTML card text as plain text: `<br>` and paragraph breaks become
/// newlines, other tags are dropped, and the common entities decoded.
pub fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let tag = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name == "br" {
            out.push('\n');
        } else if tag.starts_with('/') && name == "p" {
            // "</p> <p>" between paragraphs is a newline.
            let after = rest.trim_start();
            if let Some(next) = after.strip_prefix('<')
                && let Some(end) = next.find('>')
                && is_p_open(&next[..end])
            {
                out.push('\n');
                rest = &next[end + 1..];
            }
        }
    }
    out.push_str(rest);
    decode_entities(&out)
}

fn is_p_open(tag: &str) -> bool {
    let tag = tag.to_ascii_lowercase();
    tag == "p" || tag.starts_with("p ")
}

fn decode_entities(s: &str) -> String {
    const ENTITIES: [(&str, &str); 7] = [
        ("&nbsp;", " "),
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&#39;", "'"),
    ];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match ENTITIES.iter().find(|(e, _)| rest.starts_with(e)) {
            Some((e, r)) => {
                out.push_str(r);
                rest = &rest[e.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fixture(id: &str, code: &str, number: u32) -> Value {
        json!({
            "id": id, "publicCode": code, "collectorNumber": number,
            "name": "Example", "subtitle": "Champion",
            "set": {"value": {"id": "ogn", "label": "Origins"}},
            "cardType": {"type": [{"label": "Unit"}], "superType": [{"label": "Champion"}]},
            "cardImage": {"url": format!("https://cmsassets.rgpub.io/{id}.png"),
                          "dimensions": {"width": 744, "height": 1039}},
            "text": {"richText": {"body": "<p>One<br />Two &amp; three</p><p>Four</p>"}},
            "energy": {"value": {"id": 0}}, "power": {"value": {"id": 2}},
            "tags": {"tags": ["Example"]}
        })
    }

    fn sets() -> Vec<Value> {
        vec![json!({"id": "OGN", "name": "Origins", "collectorNumberMax": 298})]
    }

    #[test]
    fn normalizes_a_card() {
        let mut raw = fixture("ogn-001-298", "OGN-001/298", 1);
        raw["unrelated_private_field"] = json!("must not be exported");
        let card = normalize_card(&raw).unwrap();
        assert_eq!(card.attributes.energy, Some(0));
        assert_eq!(card.attributes.might, None);
        assert_eq!(card.display_name, "Example - Champion");
        assert_eq!(
            card.supertype.as_ref().map(|s| s.as_str()),
            Some("Champion")
        );
        assert_eq!(card.set.id, "OGN");
        assert_eq!(card.image.alt, "Example");
        assert_eq!(card.text.plain, "One\nTwo & three\nFour");
        assert!(card.effect.plain.is_empty());
        assert!(!serde_json::to_string(&card).unwrap().contains("must not"));
    }

    #[test]
    fn keeps_an_equipments_effect_and_might_bonus() {
        let mut raw = fixture("unl-019-219", "UNL-019/219", 19);
        raw["text"] = json!({"richText": {"body": "<p>[Equip] :rb_rune_fury:</p>"}});
        raw["effect"] = json!({"richText": {"body": "<p>Deal 4 to me.</p>"}});
        raw["mightBonus"] = json!({"value": {"id": 4, "label": "+4"}});
        let card = normalize_card(&raw).unwrap();
        assert_eq!(card.text.plain, "[Equip] :rb_rune_fury:");
        assert_eq!(card.effect.plain, "Deal 4 to me.");
        assert_eq!(card.attributes.might_bonus, Some(4));
        // With no text of its own, the effect is the card's text.
        raw["text"] = Value::Null;
        let card = normalize_card(&raw).unwrap();
        assert_eq!(card.text.plain, "Deal 4 to me.");
        assert!(card.effect.plain.is_empty());
    }

    #[test]
    fn subtitles_and_stats_in_other_shapes() {
        let mut raw = fixture("ogn-001-298", "OGN-001/298", 1);
        raw["subtitle"] = json!({"value": {"label": "Valued"}});
        raw["might"] = json!({"value": {"id": "5"}});
        raw["energy"] = json!({"value": {"id": ""}});
        let card = normalize_card(&raw).unwrap();
        assert_eq!(card.subtitle.as_deref(), Some("Valued"));
        assert_eq!(card.attributes.might, Some(5));
        assert_eq!(card.attributes.energy, None);
        raw["subtitle"] = Value::Null;
        assert_eq!(normalize_card(&raw).unwrap().display_name, "Example");
    }

    #[test]
    fn printings_keep_separate_records() {
        let raw = [
            fixture("ogn-001-298", "OGN-001/298", 1),
            fixture("ogn-001a-298", "OGN-001a/298", 1),
            fixture("ogn-299-298", "OGN-299/298", 299),
            fixture("ogn-299-star-298", "OGN-299*/298", 299),
        ];
        let s = build_snapshot(&raw, &sets(), "now".into()).unwrap();
        assert_eq!(s.total, 4);
        let flags: Vec<(&str, Printing)> = s
            .cards
            .iter()
            .map(|c| (c.id.as_str(), c.printing))
            .collect();
        let p = |a, sig, o| Printing {
            alternate_art: a,
            signature: sig,
            overnumbered: o,
        };
        assert_eq!(
            flags,
            [
                ("ogn-001-298", p(false, false, false)),
                ("ogn-001a-298", p(true, false, false)),
                ("ogn-299*-298", p(false, true, true)),
                ("ogn-299-298", p(false, false, true)),
            ]
        );
        assert_eq!(s.cards[2].gallery_id, "ogn-299-star-298");
        assert_eq!(s.sets[0].known_printings, 4);
    }

    #[test]
    fn tokens_and_gallery_only_sets() {
        let mut token = fixture("unl-t04", "UNL-T04", 0);
        token["set"] = json!({"value": {"id": "UNL", "label": "Unleashed"}});
        token["cardType"] = json!({"superType": [{"label": "Token"}]});
        let s = build_snapshot(&[token], &sets(), "now".into()).unwrap();
        let t = &s.cards[0];
        assert_eq!(t.supertype.as_ref().map(|s| s.as_str()), Some("Token"));
        assert_eq!(t.card_type, None);
        assert!(!t.printing.overnumbered, "no denominator to pass");
        let unl = s.sets.iter().find(|s| s.id == "UNL").unwrap();
        assert_eq!(unl.collector_number_max, None);
        assert_eq!(unl.known_printings, 1);
    }

    #[test]
    fn duplicates_collapse_and_conflicts_fail() {
        let raw = fixture("ogn-001-298", "OGN-001/298", 1);
        let s = build_snapshot(&[raw.clone(), raw.clone()], &sets(), "now".into()).unwrap();
        assert_eq!(s.total, 1);
        let mut conflict = raw.clone();
        conflict["name"] = json!("Conflict");
        let err = build_snapshot(&[raw.clone(), conflict], &sets(), "now".into()).unwrap_err();
        assert!(err.to_string().contains("conflicting"), "{err}");
        let mut bad = raw.clone();
        bad["cardImage"]["url"] = json!("javascript:alert(1)");
        assert!(
            normalize_card(&bad)
                .unwrap_err()
                .to_string()
                .contains("HTTPS")
        );
        bad["cardImage"] = json!({});
        assert!(
            normalize_card(&bad)
                .unwrap_err()
                .to_string()
                .contains("incomplete")
        );
    }

    #[test]
    fn sorts_codes_numerically() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("OGN-9/298", "OGN-10/298"), Less);
        assert_eq!(natural_cmp("OGN-007/298", "OGN-007a/298"), Less);
        assert_eq!(natural_cmp("OGN-007a/298", "OGN-008/298"), Less);
        assert_eq!(natural_cmp("a", "a"), Equal);
    }

    #[test]
    fn plain_text_from_html() {
        assert_eq!(
            plain_text("<p>One<br>Two</p>\n <p class=\"x\">Three &lt;4&gt; &amp;c</p>"),
            "One\nTwo\nThree <4> &c"
        );
        assert_eq!(plain_text("a &unknown; < b"), "a &unknown; < b");
    }

    /// Serves pages built by `page(from)`, recording the offsets asked for.
    struct Fake<F: FnMut(usize) -> Result<Value>> {
        page: F,
        offsets: Vec<usize>,
    }

    impl<F: FnMut(usize) -> Result<Value>> Fetcher for Fake<F> {
        fn get(&mut self, url: &str) -> Result<Value> {
            let from: usize = url
                .split("from=")
                .nth(1)
                .and_then(|r| r.split('&').next())
                .and_then(|n| n.parse().ok())
                .unwrap();
            self.offsets.push(from);
            (self.page)(from)
        }
    }

    fn rows(from: usize, n: usize) -> Vec<Value> {
        (0..n)
            .map(|i| json!({"id": format!("{}", from + i)}))
            .collect()
    }

    #[test]
    fn short_pages_do_not_end_the_feed() {
        let mut f = Fake {
            page: |from| {
                let n = if from == 0 { 199 } else { 200 };
                Ok(json!({"data": rows(from, n), "metadata": {"totalItems": 400}}))
            },
            offsets: Vec::new(),
        };
        let got = fetch_rows("cards", &mut f).unwrap();
        assert_eq!(f.offsets, [0, 200]);
        assert_eq!(got.len(), 399);
    }

    #[test]
    fn without_a_total_pages_run_until_empty() {
        let mut f = Fake {
            page: |from| Ok(json!({"data": if from == 0 { rows(0, 1) } else { vec![] }})),
            offsets: Vec::new(),
        };
        assert_eq!(fetch_rows("cards", &mut f).unwrap().len(), 1);
        assert_eq!(f.offsets, [0, 200]);
    }

    #[test]
    fn broken_pagination_fails() {
        for (scenario, want) in [
            ("repeat", "repeated"),
            ("conflict", "conflicting"),
            ("empty", "empty"),
            ("changed", "changed"),
            ("malformed", "malformed"),
        ] {
            let mut f = Fake {
                page: |from| {
                    let next = from > 0;
                    if scenario == "malformed" {
                        return Ok(json!({"data": null}));
                    }
                    let value = if next && scenario == "conflict" { 2 } else { 1 };
                    let data = if next && scenario == "empty" {
                        json!([])
                    } else {
                        json!([{"id": "same", "value": value}])
                    };
                    let total = if next && scenario == "changed" {
                        600
                    } else {
                        400
                    };
                    Ok(json!({"data": data, "metadata": {"totalItems": total}}))
                },
                offsets: Vec::new(),
            };
            let err = fetch_rows("cards", &mut f).unwrap_err().to_string();
            assert!(err.contains(want), "{scenario}: {err}");
        }
    }

    #[test]
    fn cards_the_gallery_drops_are_kept() {
        let raw: Vec<Value> = (1..=3)
            .map(|i| fixture(&format!("ogn-{i}-298"), &format!("OGN-{i}/298"), i))
            .collect();
        let old = build_snapshot(&raw, &sets(), "then".into()).unwrap();
        let mut new = build_snapshot(&raw[..2], &sets(), "now".into()).unwrap();
        assert_eq!(carry_forward(&mut new, &old), ["OGN-3/298"]);
        assert_eq!(new.total, 3);
        assert_eq!(new.sets[0].known_printings, 3);
        assert_eq!(new.cards[2].id, "ogn-3-298");
        assert!(carry_forward(&mut new, &old).is_empty());
    }

    #[test]
    fn refreshes_that_shrink_or_lose_sets_are_refused() {
        let raw: Vec<Value> = (1..=110)
            .map(|i| fixture(&format!("ogn-{i}-298"), &format!("OGN-{i}/298"), i))
            .collect();
        let s = build_snapshot(&raw, &sets(), "now".into()).unwrap();
        check_refresh(&s, 110, &["OGN".into()]).unwrap();
        let small = build_snapshot(&raw[..100], &sets(), "now".into()).unwrap();
        let err = check_refresh(&small, 110, &["OGN".into()]).unwrap_err();
        assert!(err.to_string().contains("only 100 cards"), "{err}");
        let err = check_refresh(&s, 110, &["OGN".into(), "PR".into()]).unwrap_err();
        assert!(
            err.to_string()
                .contains("sets disappeared from the gallery (PR)"),
            "{err}"
        );
    }
}
