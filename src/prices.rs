//! Card prices: TCGplayer's market prices, from the free daily dump at
//! <https://tcgcsv.com>.
//!
//! TCGplayer lists each set as a "group" whose abbreviation is the set's
//! code (OGN, SFD…), and each card printing as a product whose `Number` is
//! the collector number as printed ("027a/298", "R01"), so a product
//! matches the card whose code is `{SET}-{Number}`. Sealed product has no
//! number, and printings TCGplayer doesn't list (tokens) go unpriced.
//!
//! A product can have a normal and a foil price; a printing's price is its
//! normal one, or its foil one when it only comes in foil (alternate arts,
//! signatures).
//!
//! Past prices come from tcgcsv's daily archives: see [`backfill`].

pub mod backfill;

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use crate::gallery::Fetcher;
use crate::models::CardFilter;
use crate::store::SharedStore;

/// TCGplayer's category for Riftbound.
pub const CATEGORY: u32 = 89;
pub const BASE: &str = "https://tcgcsv.com/tcgplayer";
pub const SOURCE_PAGE: &str = "https://tcgcsv.com";

/// One printing's price on a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub card_code: String,
    pub cents: i64,
    /// Only a foil price was listed.
    pub foil: bool,
    pub product_id: i64,
}

/// One of our sets as TCGplayer lists it.
#[derive(Debug, Clone)]
pub struct Group {
    /// Our set code, e.g. "OGN".
    pub set: String,
    /// TCGplayer's group id.
    pub id: i64,
    pub products: Vec<Value>,
}

/// TCGplayer's groups for the sets in `sets`, with their products. Sets
/// TCGplayer doesn't list are left out.
pub fn fetch_groups(f: &mut dyn Fetcher, sets: &[String]) -> Result<Vec<Group>> {
    let mut out = Vec::new();
    for group in results(f.get(&format!("{BASE}/{CATEGORY}/groups"))?)? {
        let Some(abbr) = group.get("abbreviation").and_then(Value::as_str) else {
            continue;
        };
        let Some(set) = sets.iter().find(|s| s.eq_ignore_ascii_case(abbr)) else {
            continue;
        };
        let id = group
            .get("groupId")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow!("price group {abbr} has no id"))?;
        let products = results(f.get(&format!("{BASE}/{CATEGORY}/{id}/products"))?)?;
        out.push(Group {
            set: set.clone(),
            id,
            products,
        });
    }
    if out.is_empty() {
        bail!("TCGplayer lists none of the imported sets");
    }
    Ok(out)
}

/// Fetches today's prices of the printings whose codes are in `codes`, for
/// the sets in `sets`. Sets TCGplayer doesn't list are skipped.
pub fn fetch_quotes(
    f: &mut dyn Fetcher,
    sets: &[String],
    codes: &HashSet<String>,
) -> Result<Vec<Quote>> {
    let mut quotes = Vec::new();
    for g in fetch_groups(f, sets)? {
        let prices = results(f.get(&format!("{BASE}/{CATEGORY}/{}/prices", g.id))?)?;
        quotes.extend(match_quotes(&g.set, &g.products, &prices, codes));
    }
    if quotes.is_empty() {
        bail!("no card prices found: TCGplayer listed none of the imported sets");
    }
    Ok(quotes)
}

/// What an update saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    /// Printings priced.
    pub priced: usize,
    /// Printings imported.
    pub cards: usize,
    /// The day the prices are recorded under.
    pub date: String,
}

/// Fetches today's prices for every imported printing and records them
/// under today's date (UTC). The store is locked only to read the cards and
/// to save, not while fetching.
pub fn update(store: &SharedStore, f: &mut dyn Fetcher) -> Result<Updated> {
    let (sets, codes) = imported(store)?;
    let quotes = fetch_quotes(f, &sets, &codes)?;
    let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let priced = store.lock().save_prices(&date, &quotes)?;
    Ok(Updated {
        priced,
        cards: codes.len(),
        date,
    })
}

/// The imported sets' codes and every printing's code.
fn imported(store: &SharedStore) -> Result<(Vec<String>, HashSet<String>)> {
    let store = store.lock();
    let sets: Vec<String> = store.get_all_sets()?.into_iter().map(|s| s.code).collect();
    let all = CardFilter {
        all_printings: true,
        ..Default::default()
    };
    let codes: HashSet<String> = store
        .query_cards(&crate::models::CardQuery {
            filter: all,
            ..Default::default()
        })?
        .into_iter()
        .map(|c| c.public_code)
        .collect();
    if codes.is_empty() {
        bail!("no cards imported yet: run :importcards first");
    }
    Ok((sets, codes))
}

/// The `results` array of a tcgcsv response.
pub(crate) fn results(mut payload: Value) -> Result<Vec<Value>> {
    if payload.get("success").and_then(Value::as_bool) == Some(false) {
        bail!("the price feed returned an error");
    }
    match payload.get_mut("results").map(Value::take) {
        Some(Value::Array(rows)) => Ok(rows),
        _ => bail!("malformed price feed response"),
    }
}

/// Pairs one set's products with their prices and our card codes. A code
/// two products claim is left out rather than guessed at.
pub fn match_quotes(
    set: &str,
    products: &[Value],
    prices: &[Value],
    codes: &HashSet<String>,
) -> Vec<Quote> {
    let mut by_code: HashMap<String, Vec<i64>> = HashMap::new();
    for p in products {
        let Some(id) = p.get("productId").and_then(Value::as_i64) else {
            continue;
        };
        let Some(number) = extended(p, "Number") else {
            continue;
        };
        let code = format!("{set}-{number}");
        if codes.contains(&code) {
            by_code.entry(code).or_default().push(id);
        }
    }

    // productId → (normal, foil) in cents.
    let mut cents: HashMap<i64, (Option<i64>, Option<i64>)> = HashMap::new();
    for p in prices {
        let Some(id) = p.get("productId").and_then(Value::as_i64) else {
            continue;
        };
        let Some(c) = ["marketPrice", "midPrice"]
            .iter()
            .find_map(|k| p.get(*k).and_then(Value::as_f64))
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| (v * 100.0).round() as i64)
        else {
            continue;
        };
        let entry = cents.entry(id).or_default();
        match p.get("subTypeName").and_then(Value::as_str) {
            Some("Normal") => entry.0 = Some(c),
            Some(_) => entry.1 = Some(c),
            None => {}
        }
    }

    let mut quotes: Vec<Quote> = by_code
        .into_iter()
        .filter_map(|(code, ids)| {
            let [id] = ids[..] else { return None };
            let (normal, foil) = cents.get(&id).copied().unwrap_or_default();
            let (cents, foil) = match (normal, foil) {
                (Some(n), _) => (n, false),
                (None, Some(f)) => (f, true),
                (None, None) => return None,
            };
            Some(Quote {
                card_code: code,
                cents,
                foil,
                product_id: id,
            })
        })
        .collect();
    quotes.sort_by(|a, b| a.card_code.cmp(&b.card_code));
    quotes
}

/// A product's `extendedData` value named `name`.
fn extended<'a>(product: &'a Value, name: &str) -> Option<&'a str> {
    product
        .get("extendedData")?
        .as_array()?
        .iter()
        .find(|e| e.get("name").and_then(Value::as_str) == Some(name))?
        .get("value")?
        .as_str()
}

/// "$1,234.56".
pub fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let c = cents.unsigned_abs();
    let whole = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{sign}${grouped}.{:02}", c % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn product(id: i64, name: &str, number: Option<&str>) -> Value {
        let ext: Vec<Value> = number
            .map(|n| vec![json!({"name": "Number", "value": n})])
            .unwrap_or_default();
        json!({"productId": id, "name": name, "extendedData": ext})
    }

    fn price(id: i64, sub: &str, market: Option<f64>, mid: Option<f64>) -> Value {
        json!({"productId": id, "subTypeName": sub, "marketPrice": market, "midPrice": mid})
    }

    fn codes(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn matches_printings_by_number() {
        let products = [
            product(1, "Origins - Booster Pack", None),
            product(2, "Blazing Scorcher", Some("001/298")),
            product(3, "Darius (Alternate Art)", Some("027a/298")),
            product(4, "Fury Rune (B)", Some("007b/298")),
            product(5, "No Price", Some("002/298")),
        ];
        let prices = [
            price(1, "Normal", Some(9.43), None),
            price(2, "Normal", Some(0.1), None),
            price(2, "Foil", Some(0.55), None),
            price(3, "Foil", Some(41.999), None),
            price(4, "Normal", Some(1.0), None),
            price(5, "Normal", None, None),
        ];
        let ours = codes(&["OGN-001/298", "OGN-027a/298", "OGN-002/298"]);
        let q = match_quotes("OGN", &products, &prices, &ours);
        assert_eq!(
            q,
            vec![
                Quote {
                    card_code: "OGN-001/298".into(),
                    cents: 10,
                    foil: false,
                    product_id: 2
                },
                Quote {
                    card_code: "OGN-027a/298".into(),
                    cents: 4200,
                    foil: true,
                    product_id: 3
                },
            ]
        );
    }

    #[test]
    fn falls_back_to_mid_price_and_skips_ambiguous_numbers() {
        let products = [
            product(1, "A", Some("001/298")),
            product(2, "B (Oversized)", Some("002/298")),
            product(3, "B", Some("002/298")),
        ];
        let prices = [
            price(1, "Normal", None, Some(2.5)),
            price(2, "Normal", Some(1.0), None),
            price(3, "Normal", Some(1.0), None),
        ];
        let q = match_quotes(
            "OGS",
            &products,
            &prices,
            &codes(&["OGS-001/298", "OGS-002/298"]),
        );
        assert_eq!(q.len(), 1);
        assert_eq!((q[0].card_code.as_str(), q[0].cents), ("OGS-001/298", 250));
    }

    struct Fake(HashMap<String, Value>, Vec<String>);

    impl Fetcher for Fake {
        fn get(&mut self, url: &str) -> Result<Value> {
            self.1.push(url.to_string());
            self.0.get(url).cloned().ok_or_else(|| anyhow!("404 {url}"))
        }
    }

    #[test]
    fn fetches_only_the_imported_sets() {
        let base = format!("{BASE}/{CATEGORY}");
        let mut f = Fake(
            HashMap::from([
                (
                    format!("{base}/groups"),
                    json!({"success": true, "results": [
                        {"groupId": 10, "abbreviation": "OGN"},
                        {"groupId": 11, "abbreviation": "PR"},
                    ]}),
                ),
                (
                    format!("{base}/10/products"),
                    json!({"success": true, "results": [product(2, "X", Some("001/298"))]}),
                ),
                (
                    format!("{base}/10/prices"),
                    json!({"success": true, "results": [price(2, "Normal", Some(3.0), None)]}),
                ),
            ]),
            Vec::new(),
        );
        let q = fetch_quotes(&mut f, &["OGN".into()], &codes(&["OGN-001/298"])).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(f.1.len(), 3, "the PR group isn't fetched");
    }

    #[test]
    fn formats_dollars() {
        assert_eq!(dollars(0), "$0.00");
        assert_eq!(dollars(5), "$0.05");
        assert_eq!(dollars(12_345_678), "$123,456.78");
        assert_eq!(dollars(-1050), "-$10.50");
    }
}
