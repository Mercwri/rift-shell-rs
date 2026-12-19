//! Turning card data into plain text for a model to read, and reading the
//! ranges and names it sends back.

/// Card text with its icon codes spelled out: `:rb_energy_2:` → `[2]`,
/// `:rb_rune_fury:` → `[Fury]`, `:rb_might:` → `[Might]`.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(":rb_") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        match after.find(':') {
            Some(end) if is_icon(&after[..end]) => {
                out.push_str(&format!("[{}]", icon(&after[..end])));
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(":rb_");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_icon(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn icon(name: &str) -> String {
    if let Some(n) = name.strip_prefix("energy_") {
        return n.to_string();
    }
    match name {
        "rune_rainbow" => return "Any rune".into(),
        "might" => return "Might".into(),
        "exhaust" => return "Exhaust".into(),
        _ => {}
    }
    let name = name.strip_prefix("rune_").unwrap_or(name);
    title(&name.replace('_', " "))
}

/// `fury` → `Fury`.
pub fn title(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first
            .to_uppercase()
            .chain(c.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

/// A stat bound, as given to the app's `:energy`: `3` (exactly), `2-4`,
/// `5+` or `>=5`, `-3` or `<=3` (3 or less; `<3`/`>5` are strict), `2..4`,
/// or `{"min": 2, "max": 4}`. Stats are never negative, so a negative
/// number, which a model easily sends for "-3", also means "or less".
pub fn range(v: &serde_json::Value) -> Result<(Option<i32>, Option<i32>), String> {
    const HELP: &str =
        "a range is a number, text like \"2-4\", \"5+\" or \"<=3\", or {\"min\", \"max\"}";
    if let Some(n) = v.as_i64() {
        let n = n as i32;
        return Ok(if n < 0 {
            (None, Some(-n))
        } else {
            (Some(n), Some(n))
        });
    }
    if let Some(o) = v.as_object() {
        let side = |k: &str| match o.get(k) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(x) => x
                .as_i64()
                .map(|n| Some(n as i32))
                .ok_or(format!("{k} must be a number")),
        };
        if o.keys().any(|k| k != "min" && k != "max") {
            return Err(HELP.into());
        }
        return Ok((side("min")?, side("max")?));
    }
    let s = v.as_str().ok_or(HELP)?.trim();
    let bad = || format!("\"{s}\" isn't a range: {HELP}");
    let num = |t: &str| t.trim().parse::<i32>().map_err(|_| bad());
    for (op, lo, hi) in [
        ("<=", None, Some(0)),
        (">=", Some(0), None),
        ("<", None, Some(-1)),
        (">", Some(1), None),
    ] {
        if let Some(t) = s.strip_prefix(op) {
            let n = num(t)?;
            return Ok((lo.map(|d| n + d), hi.map(|d| n + d)));
        }
    }
    if let Some(t) = s.strip_suffix('+') {
        return Ok((Some(num(t)?), None));
    }
    if let Some(t) = s.strip_prefix('-') {
        return Ok((None, Some(num(t)?)));
    }
    if let Some((lo, hi)) = s.split_once("..").or_else(|| s.split_once('-')) {
        let (lo, hi) = (lo.trim_end_matches('='), hi.trim_start_matches('='));
        let side = |t: &str| {
            if t.trim().is_empty() {
                Ok(None)
            } else {
                num(t).map(Some)
            }
        };
        return Ok((side(lo)?, side(hi)?));
    }
    let n = num(s)?;
    Ok((Some(n), Some(n)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spells_out_icons() {
        assert_eq!(
            plain(
                ":rb_exhaust:: Give +2 :rb_might:. Pay :rb_energy_1::rb_rune_fury::rb_rune_rainbow:."
            ),
            "[Exhaust]: Give +2 [Might]. Pay [1][Fury][Any rune]."
        );
        assert_eq!(plain("a:b :rb_ :rb_X:"), "a:b :rb_ :rb_X:");
    }

    #[test]
    fn reads_ranges() {
        assert_eq!(range(&json!(3)), Ok((Some(3), Some(3))));
        assert_eq!(range(&json!("2-4")), Ok((Some(2), Some(4))));
        assert_eq!(range(&json!("5+")), Ok((Some(5), None)));
        assert_eq!(range(&json!("-3")), Ok((None, Some(3))));
        // What models actually send.
        assert_eq!(range(&json!(-2)), Ok((None, Some(2))));
        assert_eq!(range(&json!("<=2")), Ok((None, Some(2))));
        assert_eq!(range(&json!("<2")), Ok((None, Some(1))));
        assert_eq!(range(&json!(">=5")), Ok((Some(5), None)));
        assert_eq!(range(&json!(">5")), Ok((Some(6), None)));
        assert_eq!(range(&json!("2..4")), Ok((Some(2), Some(4))));
        assert_eq!(range(&json!("2..")), Ok((Some(2), None)));
        assert_eq!(range(&json!({ "max": 2 })), Ok((None, Some(2))));
        assert_eq!(
            range(&json!({ "min": 1, "max": 3 })),
            Ok((Some(1), Some(3)))
        );
        assert!(range(&json!({ "low": 1 })).is_err());
        assert!(range(&json!("lots")).is_err());
    }
}
