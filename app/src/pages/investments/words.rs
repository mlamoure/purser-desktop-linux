//! The investment pages' values in words, the web's (`lib/holdingColumns.tsx`,
//! `lib/performance.ts`, `components/HoldingLinks.tsx`, `lib/labels.ts`,
//! `pages/holding/LotDrawer.tsx`), on top of `kit::values`. No figure is worked out here: every
//! amount, share count, rate and weight is the server's, only written out.
use crate::appearance::{hsla, tokens};
use crate::kit::values as v;
use gpui::{AnyElement, App, IntoElement, ParentElement as _, Styled as _, div};
use serde_json::Value;

/// A field of a server row as text ("" when missing).
pub fn s<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}

/// Shares and units: "30", "12.5"; "—" when missing.
pub fn shares(value: &Value) -> String {
    value.as_str().map_or_else(|| v::MISSING.into(), v::units)
}

/// Money in the account's currency; "—" when missing.
pub fn money(value: &Value, currency: &str) -> String {
    v::money(value.as_str(), currency)
}

/// A price: money, with a coin's small price at the digits it has (the web's
/// `formatCoinPrice`).
pub fn price(value: &Value, currency: &str, crypto: bool) -> String {
    match value.as_str() {
        Some(p) if crypto && v::sign(p) > 0 && p.trim_start_matches('0').starts_with('.') => {
            format!("{} {currency}", v::units(p)).trim().to_owned()
        }
        other => v::money(other, currency),
    }
}

/// "8.1%", "+8.1%" with `sign`: a percent the server sent, without trailing zeros (the web's
/// `pctText`).
pub fn pct(value: &Value, sign: bool) -> String {
    let Some(p) = value.as_str() else {
        return v::MISSING.into();
    };
    let trimmed = trim(p);
    if sign && v::sign(p) > 0 {
        format!("+{trimmed}%")
    } else {
        format!("{trimmed}%")
    }
}

/// "8.10" → "8.1", "10.00" → "10".
pub fn trim(value: &str) -> String {
    if value.contains('.') {
        value
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        value.to_string()
    }
}

/// "+1.3 pts": points the server sent.
pub fn points(value: &Value) -> String {
    match value.as_str() {
        None => v::MISSING.into(),
        Some(p) => format!("{}{} pts", if v::sign(p) > 0 { "+" } else { "" }, trim(p)),
    }
}

/// "8.12%", "8.12% a year" (`short`: "8.12%/yr"), or "—" when the server could not work it out.
pub fn rate(rate: &Value, short: bool) -> String {
    match rate["value"].as_str() {
        None => v::MISSING.into(),
        Some(r) => {
            let yearly = rate["basis"] == "yearly";
            let suffix = match (yearly, short) {
                (true, true) => "/yr",
                (true, false) => " a year",
                _ => "",
            };
            format!("{}%{suffix}", trim(r))
        }
    }
}

/// Why a figure is unknown, in the web's words (`reasonText`).
pub fn reason(code: Option<&str>) -> &'static str {
    match code.unwrap_or("") {
        "nothing_invested" => "nothing was invested",
        "no_rate" => "no rate fits these amounts",
        "value_wiped_out" => "the value fell to zero",
        "no_value" => "no value in this period",
        "no_provider" => "no market-data provider",
        "pending" => "still fetching its prices",
        "no_closes" => "no prices that early",
        "no_total_return" => "no dividend data for a day",
        "no_basis" => "no cost basis",
        "no_target" => "no target mix for this scope",
        "no_class_benchmark" => "a class in the target has no ETF",
        "scope_only" => "the target mix compares the whole scope",
        _ => "not known",
    }
}

/// A signed figure in its colour: positive green, negative red, else the text colour.
pub fn toned(text: impl Into<String>, value: Option<&str>, cx: &App) -> AnyElement {
    let t = tokens(cx);
    let colour = match value.map(v::sign) {
        Some(1) => t.positive,
        Some(-1) => t.negative,
        _ => t.text,
    };
    div()
        .text_color(hsla(colour))
        .child(text.into())
        .into_any_element()
}

/// A gain: "+$1,268.40", in its colour, with "+16.09%" beside it when given (the web's
/// `GainText`); "—" when the server sent none.
pub fn gain(amount: &Value, pct_value: Option<&Value>, currency: &str, cx: &App) -> AnyElement {
    let Some(a) = amount.as_str() else {
        return muted(v::MISSING, cx);
    };
    let mut text = v::money_signed(a, currency);
    if let Some(p) = pct_value.filter(|p| p.is_string()) {
        text = format!("{text} {}", pct(p, true));
    }
    toned(text, Some(a), cx)
}

/// Words in the secondary colour.
pub fn muted(text: impl Into<String>, cx: &App) -> AnyElement {
    div()
        .text_color(hsla(tokens(cx).text_secondary))
        .child(text.into())
        .into_any_element()
}

/// How a lot was acquired (the web's `ACQUISITION`).
pub fn acquisition(code: &str) -> &'static str {
    match code {
        "buy" => "Buy",
        "rsu_vest" => "RSU vest",
        "plan_purchase" => "Plan purchase",
        "espp_purchase" => "ESPP purchase",
        "transfer_in" => "Transfer in",
        "drip" => "Dividend reinvestment",
        "gift" => "Gift",
        _ => "Unknown source",
    }
}

/// How a sale chose its lots (the web's `SELECTION`).
pub fn selection(code: &str) -> String {
    match code {
        "fifo" => "First in, first out".into(),
        "lifo" => "Last in, first out".into(),
        "hifo" => "Highest cost first".into(),
        "specific" => "Lot chosen by name (specific lot)".into(),
        other => v::humanize(other),
    }
}

/// An account's investment kind (the web's `INVESTMENT_KIND_LABELS`).
pub fn kind(code: &str) -> String {
    match code {
        "brokerage" => "Brokerage".into(),
        "stock_plan" => "Stock plan".into(),
        "traditional_ira" => "Traditional IRA".into(),
        "roth_ira" => "Roth IRA".into(),
        "401k" => "401(k) or 403(b)".into(),
        "roth_401k" => "Roth 401(k)".into(),
        "hsa" => "HSA".into(),
        "529" => "529 plan".into(),
        "" => v::MISSING.into(),
        other => v::humanize(other),
    }
}

/// An account group: "Brokerage", "Retirement", "Other".
pub fn group(code: &str) -> String {
    match code {
        "brokerage" => "Brokerage".into(),
        "retirement" => "Retirement".into(),
        "other" => "Other".into(),
        "" => v::MISSING.into(),
        other => v::humanize(other),
    }
}

/// A tax type: "Taxable", "Tax-deferred", "Tax-free".
pub fn tax(code: &str) -> String {
    v::choice(v::TAX_TREATMENTS, Some(code))
}

/// What a tax type means, under its heading (the web's `TAX_NOTES`).
pub fn tax_note(code: &str) -> &'static str {
    match code {
        "taxable" => "gains are taxed when you sell",
        "tax_deferred" => "taxed when you withdraw",
        "tax_free" => "no tax on growth",
        _ => "",
    }
}

/// A holding's tags and what each means (the web's `Flags`): its words and, where the web
/// explains it, the explanation.
pub fn flags(line: &Value) -> Vec<(&'static str, Option<&'static str>, bool)> {
    let mut out = Vec::new();
    if line["kind"] == "crypto" {
        out.push(("crypto", None, false));
    }
    if line["manual_price"] == true {
        out.push((
            "manual price",
            Some("This price was entered by hand"),
            false,
        ));
    }
    if line["stale_price"] == true {
        out.push(("stale", None, true));
    }
    if line["no_price"] == true {
        out.push(("no price", None, true));
    }
    if line["unpriceable"] == true {
        out.push((
            "not a ticker",
            Some("The feed sent a description, not a ticker"),
            true,
        ));
    }
    if line["value_out_of_range"] == true {
        out.push(("check the share count", None, true));
    }
    out
}

/// "Long" or "Short", the term a lot has.
pub fn term(code: &str) -> &'static str {
    if code == "long" { "Long" } else { "Short" }
}

/// The number of days from `from` to `to` (both `YYYY-MM-DD`); `None` for a malformed day.
pub fn days_between(from: &str, to: &str) -> Option<i64> {
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
    Some((day(to)? - day(from)?).num_days())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn figures_read_as_the_web_writes_them() {
        assert_eq!(shares(&json!("30.0000000000")), "30");
        assert_eq!(shares(&Value::Null), "—");
        assert_eq!(pct(&json!("16.0900"), true), "+16.09%");
        assert_eq!(pct(&json!("-2.50"), true), "-2.5%");
        assert_eq!(pct(&json!("56.61"), false), "56.61%");
        assert_eq!(points(&json!("1.30")), "+1.3 pts");
        assert_eq!(
            rate(&json!({"value":"21.90","basis":"yearly"}), false),
            "21.9% a year"
        );
        assert_eq!(
            rate(&json!({"value":"21.90","basis":"yearly"}), true),
            "21.9%/yr"
        );
        assert_eq!(rate(&json!({"value":null,"reason":"no_basis"}), true), "—");
        assert_eq!(reason(Some("no_basis")), "no cost basis");
        assert_eq!(price(&json!("62.2400"), "USD", false), "$62.24");
        assert_eq!(kind("401k"), "401(k) or 403(b)");
        assert_eq!(tax("tax_deferred"), "Tax-deferred");
        assert_eq!(acquisition("rsu_vest"), "RSU vest");
        assert_eq!(days_between("2026-12-24", "2027-03-15"), Some(81));
    }
}
