//! Filling in past prices from tcgcsv's daily archives, e.g.
//! <https://tcgcsv.com/archive/tcgplayer/prices-2025-11-01.ppmd.7z>.
//!
//! Each archive is a 7z file (about 4 MB) holding that day's prices for every
//! game TCGplayer sells, at `{date}/{category}/{group}/prices`, in the same
//! form as the live feed. It has no product lists, but TCGplayer's product
//! ids don't change, so today's products match the old prices to cards.
//!
//! Days that already have prices are skipped, so a backfill can be stopped
//! and run again, and never replaces what `:updateprices` recorded.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{Days, NaiveDate, Utc};
use serde_json::Value;
use sevenz_rust2::{ArchiveReader, EntryDecision, Password};

use super::{CATEGORY, Group, Quote, fetch_groups, imported, match_quotes, results};
use crate::gallery::{Fetcher, Http};
use crate::store::SharedStore;

pub const ARCHIVE: &str = "https://tcgcsv.com/archive/tcgplayer";
/// Riftbound's first singles were listed on TCGplayer in October 2025.
pub const EARLIEST: NaiveDate = NaiveDate::from_ymd_opt(2025, 10, 1).expect("valid date");
/// No day's archive is anywhere near this big.
const ARCHIVE_LIMIT: u64 = 256 * 1024 * 1024;
/// Between downloads, to go easy on tcgcsv.
const PAUSE: Duration = Duration::from_millis(500);

/// Gets a day's archive; `None` if there's none for that day.
pub trait Archives {
    fn get(&mut self, date: NaiveDate) -> Result<Option<Vec<u8>>>;
    /// Waits between downloads.
    fn wait(&mut self) {}
}

impl Archives for Http {
    fn get(&mut self, date: NaiveDate) -> Result<Option<Vec<u8>>> {
        self.get_bytes(
            &format!("{ARCHIVE}/prices-{}.ppmd.7z", date.format("%Y-%m-%d")),
            ARCHIVE_LIMIT,
        )
    }

    fn wait(&mut self) {
        std::thread::sleep(PAUSE);
    }
}

/// Which days to fill in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// The first day; earlier days aren't fetched.
    pub from: NaiveDate,
    /// The last day, usually yesterday (today is `:updateprices`'s).
    pub to: NaiveDate,
    /// Days between the days fetched: 7 is weekly, 1 every day.
    pub every: u64,
}

impl Plan {
    /// Weekly from [`EARLIEST`] to yesterday.
    pub fn weekly() -> Plan {
        let today = Utc::now().date_naive();
        Plan {
            from: EARLIEST,
            to: today - Days::new(1),
            every: 7,
        }
    }

    /// The days, oldest first: counted back from `to`, so the latest is
    /// always included.
    pub fn days(&self) -> Vec<NaiveDate> {
        let mut days = Vec::new();
        let mut d = self.to;
        while d >= self.from {
            days.push(d);
            match d.checked_sub_days(Days::new(self.every.max(1))) {
                Some(prev) => d = prev,
                None => break,
            }
        }
        days.reverse();
        days
    }
}

/// What happened to one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Day {
    /// Prices were saved for this many printings.
    Saved(usize),
    /// It already had prices.
    Had,
    /// There's no archive for it.
    Missing,
    /// The archive had no prices for our cards (before they were sold).
    Empty,
}

/// What a backfill did, in days.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub saved: usize,
    pub had: usize,
    pub missing: usize,
    pub empty: usize,
    /// Prices saved, over every day.
    pub prices: usize,
}

/// Fills in the prices of the days in `plan`, calling `progress` after each
/// with its index, the day and what happened. Fails on the first day whose
/// archive can't be read, keeping the days saved before it.
pub fn backfill(
    store: &SharedStore,
    feed: &mut dyn Fetcher,
    archives: &mut dyn Archives,
    plan: &Plan,
    progress: &mut dyn FnMut(usize, NaiveDate, &Day),
) -> Result<Report> {
    let (sets, codes) = imported(store)?;
    let groups = fetch_groups(feed, &sets)?;
    let had: HashSet<String> = store.lock().price_dates()?;
    let mut report = Report::default();
    let mut fetched = false;
    for (i, date) in plan.days().into_iter().enumerate() {
        let key = date.format("%Y-%m-%d").to_string();
        let day = if had.contains(&key) {
            Day::Had
        } else {
            if fetched {
                archives.wait();
            }
            fetched = true;
            match archives.get(date)? {
                None => Day::Missing,
                Some(bytes) => {
                    let quotes = day_quotes(&bytes, &key, &groups, &codes)
                        .with_context(|| format!("read the archive for {key}"))?;
                    if quotes.is_empty() {
                        Day::Empty
                    } else {
                        Day::Saved(store.lock().save_prices(&key, &quotes)?)
                    }
                }
            }
        };
        match day {
            Day::Saved(n) => {
                report.saved += 1;
                report.prices += n;
            }
            Day::Had => report.had += 1,
            Day::Missing => report.missing += 1,
            Day::Empty => report.empty += 1,
        }
        progress(i, date, &day);
    }
    Ok(report)
}

/// Our printings' prices in one day's archive.
fn day_quotes(
    archive: &[u8],
    date: &str,
    groups: &[Group],
    codes: &HashSet<String>,
) -> Result<Vec<Quote>> {
    let wanted: HashMap<String, &Group> = groups
        .iter()
        .map(|g| (format!("{date}/{CATEGORY}/{}/prices", g.id), g))
        .collect();
    let files = extract(archive, &wanted.keys().cloned().collect())?;
    let mut quotes = Vec::new();
    for (name, bytes) in files {
        let prices = results(serde_json::from_slice::<Value>(&bytes)?)
            .with_context(|| format!("read {name}"))?;
        let g = wanted[&name];
        quotes.extend(match_quotes(&g.set, &g.products, &prices, codes));
    }
    quotes.sort_by(|a, b| a.card_code.cmp(&b.card_code));
    Ok(quotes)
}

/// The files of a 7z archive named in `names`, by name. Stops reading once
/// it has them all.
pub fn extract(archive: &[u8], names: &HashSet<String>) -> Result<HashMap<String, Vec<u8>>> {
    let mut reader = ArchiveReader::new(Cursor::new(archive), Password::empty())
        .context("open the 7z archive")?;
    let mut out = HashMap::new();
    reader
        .for_each_entries_with_decision(|entry, data| {
            if names.contains(entry.name()) {
                let mut bytes = Vec::new();
                data.read_to_end(&mut bytes)?;
                out.insert(entry.name().to_string(), bytes);
                if out.len() == names.len() {
                    return Ok(EntryDecision::Stop);
                }
            }
            Ok(EntryDecision::Continue)
        })
        .context("read the 7z archive")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::Fetcher;
    use crate::store::Store;
    use serde_json::json;

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn plans_count_back_from_the_last_day() {
        let plan = Plan {
            from: date("2026-11-01"),
            to: date("2026-11-20"),
            every: 7,
        };
        assert_eq!(
            plan.days(),
            [date("2026-11-06"), date("2026-11-13"), date("2026-11-20")]
        );
        let daily = Plan { every: 1, ..plan };
        assert_eq!(daily.days().len(), 20);
        let none = Plan {
            from: date("2026-11-21"),
            ..plan
        };
        assert!(none.days().is_empty());
    }

    /// A 7z archive of `files`, as tcgcsv's are laid out.
    fn archive(files: &[(&str, Value)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut w = sevenz_rust2::ArchiveWriter::new(&mut buf).unwrap();
        for (name, body) in files {
            let bytes = serde_json::to_vec(body).unwrap();
            w.push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file(name),
                Some(Cursor::new(bytes)),
            )
            .unwrap();
        }
        w.finish().unwrap();
        buf.into_inner()
    }

    struct Feed;

    impl Fetcher for Feed {
        fn get(&mut self, url: &str) -> Result<Value> {
            Ok(if url.ends_with("/groups") {
                json!({"success": true, "results": [{"groupId": 10, "abbreviation": "OGN"}]})
            } else {
                json!({"success": true, "results": [
                    {"productId": 2, "name": "A", "extendedData": [{"name": "Number", "value": "001/298"}]}
                ]})
            })
        }
    }

    struct Days(HashMap<NaiveDate, Vec<u8>>, Vec<NaiveDate>);

    impl Archives for Days {
        fn get(&mut self, d: NaiveDate) -> Result<Option<Vec<u8>>> {
            self.1.push(d);
            Ok(self.0.get(&d).cloned())
        }
    }

    fn prices(day: &str, cents: f64) -> Vec<u8> {
        archive(&[
            (
                &format!("{day}/1/5/prices"),
                json!({"success": true, "results": [
                    {"productId": 2, "subTypeName": "Normal", "marketPrice": 999.0}
                ]}),
            ),
            (
                &format!("{day}/89/10/prices"),
                json!({"success": true, "results": [
                    {"productId": 2, "subTypeName": "Normal", "marketPrice": cents}
                ]}),
            ),
        ])
    }

    #[test]
    fn fills_in_days_without_prices() {
        let mut s = Store::open_in_memory().unwrap();
        s.import_cards_from_json(std::path::Path::new("data/cards.json"))
            .unwrap();
        let store = SharedStore::new(s);
        // Already recorded: kept as it is, and not downloaded.
        store
            .lock()
            .save_prices(
                "2026-11-15",
                &[Quote {
                    card_code: "OGN-001/298".into(),
                    cents: 1,
                    foil: false,
                    product_id: 2,
                }],
            )
            .unwrap();
        let mut days = Days(
            HashMap::from([
                (date("2026-11-08"), prices("2026-11-08", 0.25)),
                (date("2026-11-22"), archive(&[])),
            ]),
            Vec::new(),
        );
        let plan = Plan {
            from: date("2026-11-01"),
            to: date("2026-11-29"),
            every: 7,
        };
        let mut seen = Vec::new();
        let report = backfill(&store, &mut Feed, &mut days, &plan, &mut |_, d, day| {
            seen.push((d, day.clone()))
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                (date("2026-11-01"), Day::Missing),
                (date("2026-11-08"), Day::Saved(1)),
                (date("2026-11-15"), Day::Had),
                (date("2026-11-22"), Day::Empty),
                (date("2026-11-29"), Day::Missing),
            ]
        );
        assert!(!days.1.contains(&date("2026-11-15")));
        assert_eq!(
            report,
            Report {
                saved: 1,
                had: 1,
                missing: 2,
                empty: 1,
                prices: 1
            }
        );
        assert_eq!(
            store.lock().price_history("OGN-001/298").unwrap(),
            [("2026-11-08".into(), 25), ("2026-11-15".into(), 1)]
        );
    }
}
