//! The position forms: the web's (`pages/Positions.tsx`: Add position, Set quantity, Record buy,
//! Record split, Close) and the Linux app's own that the server allows and the web has no form
//! for (Record sale, Record vest, Transfer shares out, Rename, Reopen; L66, L95). Quantities,
//! prices and amounts stay decimal strings; Purser checks the history and works out the cash and
//! the basis.
use super::{Method, Value, json, segment};
use rust_decimal::Decimal;
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Create,
    Close,
    Count,
    Buy,
    Split,
    Sell,
    Vest,
    Transfer,
    Rename,
    Reopen,
}
use Action::*;

/// What a field takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Words (a ticker).
    Text,
    /// A decimal: shares, a price, an amount, typed as a decimal string.
    Number,
    /// A day, with the date field.
    Date,
    /// One of a few named choices.
    Choice(&'static [(&'static str, &'static str)]),
    /// On or off.
    Check,
}

/// One field of a position form: its key in the request, its label and what it takes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub optional: bool,
    pub help: Option<&'static str>,
}

const fn field(key: &'static str, label: &'static str, kind: Kind) -> Field {
    Field {
        key,
        label,
        kind,
        optional: false,
        help: None,
    }
}
const fn optional(mut f: Field) -> Field {
    f.optional = true;
    f
}
const fn help(mut f: Field, words: &'static str) -> Field {
    f.help = Some(words);
    f
}

/// A symbol's type (the web's `KINDS`).
pub(super) const KINDS: &[(&str, &str)] = &[("security", "Stock or fund"), ("crypto", "Crypto")];
/// The lots a split's fractional share comes from.
pub(super) const SPLIT_LOTS: &[(&str, &str)] = &[
    ("fifo", "First in, first out"),
    ("lifo", "Last in, first out"),
    ("hifo", "Highest basis first"),
];
/// The lots a sale or a transfer draws on: the account's own choice, or one for this event.
pub(super) const DRAW_LOTS: &[(&str, &str)] = &[
    ("", "The account's default"),
    ("fifo", "First in, first out"),
    ("lifo", "Last in, first out"),
    ("hifo", "Highest cost first"),
];

#[derive(Clone, Debug)]
pub(super) struct Change {
    pub action: Action,
    pub id: String,
    pub symbol: String,
    /// The position's share count, and its cost basis (the Set quantity form's hint).
    pub quantity: String,
    pub cost_basis: Option<String>,
    pub tracked: bool,
    /// The position's name (Rename's first value).
    pub name: String,
}
impl Change {
    pub fn new(action: Action, row: &Value) -> Self {
        Self {
            action,
            id: row["id"].as_str().unwrap_or_default().into(),
            symbol: row["symbol"].as_str().unwrap_or_default().into(),
            quantity: row["quantity"].as_str().unwrap_or_default().into(),
            cost_basis: row["cost_basis"].as_str().map(str::to_owned),
            tracked: row["tracks_lots"] == true,
            name: row["name"].as_str().unwrap_or_default().into(),
        }
    }
    /// The form's title, the web's menu item without its "…".
    pub fn title(&self) -> &'static str {
        match self.action {
            Create => "Add position",
            Close => "Close position",
            Count => "Set quantity",
            Buy => "Record buy",
            Split => "Record split",
            Sell => "Record sale",
            Vest => "Record vest",
            Transfer => "Transfer shares out",
            Rename => "Rename position",
            Reopen => "Reopen position",
        }
    }
    /// The words under the form, the web's.
    pub fn help(&self) -> &'static str {
        match self.action {
            Create => {
                "Each position is valued at the newest close for its symbol: a price you record, the daily provider fetch (Settings, Market data), or a price implied by a feed snapshot of the same symbol."
            }
            Close => "This position holds nothing: close it, keeping its history read-only.",
            Count => "Record the share count on a date.",
            Buy => {
                "The shares count from the trade date. A purchase whose lot your broker's lot list already holds is that lot: linking it keeps one lot, and the capture's count already includes the shares. The cost leaves this account's cash only when it was paid from it; a payroll plan purchase is not."
            }
            Split => {
                "2 new for 1 old is a 2-for-1 split; 1 new for 10 old is a reverse split. The effective date is the first day the shares trade split. Each lot keeps its total cost basis and holding period; a wrong split is undone by reversing it."
            }
            Sell => {
                "The shares leave from the trade date. The proceeds, less the fees, reach this account's cash when it is ticked. A wrong sale is undone by reversing it in Events."
            }
            Vest => {
                "Shares received are what reached the account after the shares withheld for tax; units vested are both together. The price is the fair market value of a share at vest, the new lot's cost."
            }
            Transfer => {
                "The shares leave the account without a sale, so no gain is recorded. A wrong transfer is undone by reversing it in Events."
            }
            Rename => "The name shown beside the symbol. Leave it empty to remove it.",
            Reopen => {
                "Reopen this position to correct its history; Purser checks it does not overlap another."
            }
        }
    }
    /// The form's fields, in order (the web's).
    pub fn fields(&self) -> Vec<Field> {
        match self.action {
            Create => vec![
                field("symbol", "Symbol", Kind::Text),
                field("kind", "Type", Kind::Choice(KINDS)),
                field("quantity", "Quantity", Kind::Number),
                field("as_of", "As of", Kind::Date),
                optional(help(
                    field("cost_basis", "Cost basis (total)", Kind::Number),
                    "What the shares cost in all. Left empty, the cost is unknown.",
                )),
            ],
            Close => vec![],
            Count => vec![
                field("quantity", "Quantity", Kind::Number),
                field("occurred_on", "As of", Kind::Date),
                optional(help(
                    field("cost_basis", "Cost basis (total)", Kind::Number),
                    "The total cost basis of the shares after this count. Left empty, a re-count of the same number of shares keeps the basis, a new count makes it unknown, and 0 shares have none.",
                )),
            ],
            Buy => vec![
                field("quantity", "Shares", Kind::Number),
                field("price", "Price per share", Kind::Number),
                optional(field("fees", "Fees", Kind::Number)),
                field("occurred_on", "Trade date", Kind::Date),
                help(
                    field("funded_from", "Paid with cash in this account", Kind::Check),
                    "Untick for shares that came in without this account's cash. They count as money you added.",
                ),
            ],
            Split => vec![
                field("split_numerator", "New shares", Kind::Number),
                field("split_denominator", "Old shares", Kind::Number),
                field("occurred_on", "Effective date", Kind::Date),
                optional(help(
                    field("cash_in_lieu", "Cash in lieu", Kind::Number),
                    "The cash the broker paid for the fractional share the split left, if any",
                )),
                field(
                    "lot_method",
                    "Lots the fractional share comes from",
                    Kind::Choice(SPLIT_LOTS),
                ),
            ],
            Sell => vec![
                field("quantity", "Shares", Kind::Number),
                field("price", "Price per share", Kind::Number),
                optional(field("fees", "Fees", Kind::Number)),
                field("occurred_on", "Trade date", Kind::Date),
                optional(field("settle_on", "Settlement date", Kind::Date)),
                field("lot_method", "Which shares", Kind::Choice(DRAW_LOTS)),
                help(
                    field(
                        "proceeds_to",
                        "Proceeds to this account's cash",
                        Kind::Check,
                    ),
                    "Untick when the money did not reach this account.",
                ),
            ],
            Vest => vec![
                field("quantity", "Shares received", Kind::Number),
                optional(field("gross_quantity", "Units vested", Kind::Number)),
                optional(field("withheld_quantity", "Withheld for tax", Kind::Number)),
                field("price", "Price at vest (fair market value)", Kind::Number),
                field("occurred_on", "Vest date", Kind::Date),
                optional(field("plan", "Plan", Kind::Text)),
                optional(field("external_ref", "Broker's lot reference", Kind::Text)),
            ],
            Transfer => vec![
                field("quantity", "Shares", Kind::Number),
                field("occurred_on", "Date", Kind::Date),
                field("lot_method", "Which shares", Kind::Choice(DRAW_LOTS)),
            ],
            Rename => vec![optional(field("name", "Name", Kind::Text))],
            Reopen => vec![],
        }
    }
    /// A field's first value: today for a date, the position's count for Set quantity, 1 old
    /// share for a split, first in for its lots.
    pub fn default(&self, key: &str, today: &str) -> String {
        match key {
            "occurred_on" | "as_of" => today.into(),
            "quantity" if self.action == Count => super::words::shares(&json!(self.quantity)),
            "symbol" => self.symbol.clone(),
            "kind" => "security".into(),
            "split_denominator" => "1".into(),
            "lot_method" if self.action == Split => "fifo".into(),
            "name" if self.action == Rename => self.name.clone(),
            // A sale's proceeds reach this account's cash unless the person unticks it.
            "proceeds_to" => "yes".into(),
            _ => String::new(),
        }
    }
    /// Whether a field is shown: a split's lots only once cash in lieu is typed, on a position
    /// that tracks lots.
    pub fn shows(&self, key: &str, values: &BTreeMap<&str, String>) -> bool {
        match (key, self.action) {
            // A sale's or a transfer's lots, where the position tracks them.
            ("lot_method", Sell | Transfer) => self.tracked,
            ("lot_method", _) => {
                self.tracked
                    && values
                        .get("cash_in_lieu")
                        .is_some_and(|v| !v.trim().is_empty())
            }
            _ => true,
        }
    }
    /// The request the form sends; the sentence to show when a field cannot be sent yet.
    /// `link_lot` is the captured lot a buy is ("" for a new lot).
    pub fn request(
        &self,
        values: &BTreeMap<&str, String>,
    ) -> Result<(Method, String, Value), String> {
        if self.id.is_empty() {
            return Err("Choose an account or position.".into());
        }
        let get = |k: &str| values.get(k).map(|v| v.trim()).unwrap_or_default();
        let id = segment(&self.id);
        let position = format!("/positions/{id}");
        match self.action {
            Close | Reopen => {
                return Ok((
                    Method::PATCH,
                    position,
                    json!({"closed": self.action == Close}),
                ));
            }
            Rename => {
                let name = get("name");
                if name.chars().count() > 200 {
                    return Err("Use a name of up to 200 characters.".into());
                }
                return Ok((Method::PATCH, position, json!({"name": name})));
            }
            Create => {
                let ticker = get("symbol");
                if ticker.is_empty() || ticker.chars().count() > 15 {
                    return Err("Type a symbol of up to 15 characters.".into());
                }
                number("Quantity", get("quantity"), false)?;
                let mut body =
                    json!({"symbol": ticker, "quantity": get("quantity"), "as_of": get("as_of")});
                if !get("cost_basis").is_empty() {
                    number("Cost basis", get("cost_basis"), false)?;
                    body["cost_basis"] = json!(get("cost_basis"));
                }
                // The type is sent only when the person chose crypto: a symbol keeps its stored
                // type otherwise.
                if get("kind") == "crypto" {
                    body["kind"] = json!("crypto");
                }
                return Ok((Method::POST, format!("/accounts/{id}/positions"), body));
            }
            _ => {}
        }
        if get("occurred_on").is_empty() {
            return Err("Choose the date.".into());
        }
        let body = match self.action {
            Count => {
                number("Quantity", get("quantity"), false)?;
                let mut body = json!({"kind": "set_quantity", "occurred_on": get("occurred_on"), "quantity": get("quantity")});
                if !get("cost_basis").is_empty() {
                    number("Cost basis", get("cost_basis"), false)?;
                    if zero(get("quantity")) && !zero(get("cost_basis")) {
                        return Err("Zero shares have no cost basis.".into());
                    }
                    body["cost_basis"] = json!(get("cost_basis"));
                }
                body
            }
            Buy => {
                number("Shares", get("quantity"), true)?;
                number("Price per share", get("price"), false)?;
                let mut body = json!({
                    "kind": "buy",
                    "occurred_on": get("occurred_on"),
                    "quantity": get("quantity"),
                    "price": get("price"),
                    "funded_from": if get("funded_from") == "yes" { "cash" } else { "none" },
                });
                if !get("fees").is_empty() {
                    number("Fees", get("fees"), false)?;
                    body["fees"] = json!(get("fees"));
                }
                if !get("link_lot").is_empty() {
                    body["link_lot"] = json!(get("link_lot"));
                }
                body
            }
            Split => {
                let whole = |k: &str| {
                    get(k)
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (1..=1_000_000).contains(n))
                        .ok_or("Type whole share counts, such as 2 new for 1 old.")
                };
                let (new, old) = (whole("split_numerator")?, whole("split_denominator")?);
                if new == old {
                    return Err("The split must change the share count.".into());
                }
                let mut body = json!({"kind": "split", "occurred_on": get("occurred_on"), "split_numerator": new, "split_denominator": old});
                if !get("cash_in_lieu").is_empty() {
                    number("Cash in lieu", get("cash_in_lieu"), true)?;
                    body["cash_in_lieu"] = json!(get("cash_in_lieu"));
                    if self.tracked {
                        body["lot_method"] = json!(match get("lot_method") {
                            m @ ("lifo" | "hifo") => m,
                            _ => "fifo",
                        });
                    }
                }
                body
            }
            Sell => {
                number("Shares", get("quantity"), true)?;
                let cash = get("proceeds_to") == "yes";
                if cash && get("price").is_empty() {
                    return Err(
                        "Type the price per share: the proceeds reach this account's cash.".into(),
                    );
                }
                let mut body = json!({
                    "kind": "sell",
                    "occurred_on": get("occurred_on"),
                    "quantity": get("quantity"),
                    "proceeds_to": if cash { "cash" } else { "none" },
                });
                if !get("price").is_empty() {
                    number("Price per share", get("price"), false)?;
                    body["price"] = json!(get("price"));
                }
                if !get("fees").is_empty() {
                    number("Fees", get("fees"), false)?;
                    body["fees"] = json!(get("fees"));
                }
                if !get("settle_on").is_empty() {
                    if get("settle_on") < get("occurred_on") {
                        return Err("The settlement date is before the trade date.".into());
                    }
                    body["settle_on"] = json!(get("settle_on"));
                }
                if let m @ ("fifo" | "lifo" | "hifo") = get("lot_method") {
                    body["lot_method"] = json!(m);
                }
                body
            }
            Vest => {
                let net = number("Shares received", get("quantity"), true)?;
                number("Price at vest", get("price"), true)?;
                let mut body = json!({
                    "kind": "vest",
                    "occurred_on": get("occurred_on"),
                    "quantity": get("quantity"),
                    "price": get("price"),
                });
                if !get("gross_quantity").is_empty() {
                    let gross = number("Units vested", get("gross_quantity"), true)?;
                    let withheld = if get("withheld_quantity").is_empty() {
                        gross - net
                    } else {
                        number("Withheld for tax", get("withheld_quantity"), false)?
                    };
                    if gross < net || gross - net != withheld {
                        return Err(
                            "Units vested must be shares received plus withheld for tax.".into(),
                        );
                    }
                    body["gross_quantity"] = json!(get("gross_quantity"));
                }
                if !get("withheld_quantity").is_empty() {
                    number("Withheld for tax", get("withheld_quantity"), false)?;
                    body["withheld_quantity"] = json!(get("withheld_quantity"));
                }
                let mut lot = json!({});
                for k in ["plan", "external_ref"] {
                    if get(k).chars().count() > 200 {
                        return Err("Use up to 200 characters.".into());
                    }
                    if !get(k).is_empty() {
                        lot[k] = json!(get(k));
                    }
                }
                if lot != json!({}) {
                    body["lot"] = lot;
                }
                body
            }
            Transfer => {
                number("Shares", get("quantity"), true)?;
                let mut body = json!({"kind": "transfer_out", "occurred_on": get("occurred_on"), "quantity": get("quantity")});
                if let m @ ("fifo" | "lifo" | "hifo") = get("lot_method") {
                    body["lot_method"] = json!(m);
                }
                body
            }
            Create | Close | Reopen | Rename => unreachable!(),
        };
        Ok((Method::POST, format!("{position}/events"), body))
    }
}
pub fn zero(s: &str) -> bool {
    s.parse::<Decimal>().is_ok_and(|n| n.is_zero())
}
/// A decimal the server takes for `label`: shares and prices to ten places, amounts to four,
/// cash in lieu to two.
fn number(label: &str, v: &str, positive: bool) -> Result<Decimal, String> {
    let (whole, scale) = match label {
        "Cost basis" | "Fees" => (16, 4),
        "Cash in lieu" => (16, 2),
        _ => (14, 10),
    };
    let (w, f) = v.split_once('.').unwrap_or((v, ""));
    let err = || {
        format!(
            "Check {}. Type {} number with up to {scale} decimals.",
            label.to_lowercase(),
            if positive {
                "a positive"
            } else {
                "a non-negative"
            }
        )
    };
    if !v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || w.trim_start_matches('0').len() > whole
        || f.trim_end_matches('0').len() > scale
    {
        return Err(err());
    }
    let n = Decimal::from_str_exact(v).map_err(|_| err())?;
    if positive && n.is_zero() {
        return Err(err());
    }
    Ok(n)
}
pub fn linkable(lot: &Value, day: &str) -> bool {
    lot["origin"] == "capture"
        && lot["acquired_on"] == day
        && matches!(lot["status"].as_str(), Some("open" | "closed"))
        && lot["linked_by"].is_null()
        && lot["award_vest_id"].is_null()
}

pub fn capture_path(account: &str) -> String {
    format!("/accounts/{}/captures", segment(account))
}
pub fn capture<'a>(entries: &'a Value, row: &Value) -> Option<&'a Value> {
    let id = row["capture_id"].as_str()?;
    entries.as_array()?.iter().find(|r| r["id"] == id)
}

pub fn preferred(history: &Value) -> Option<&Value> {
    let rows = history.as_array()?;
    rows.iter()
        .find(|r| r["closed_at"].is_null())
        .or_else(|| rows.last())
}
pub fn holding<'a>(summary: &'a Value, symbol: &str) -> Option<&'a Value> {
    summary["lines"]
        .as_array()?
        .iter()
        .find(|r| r["symbol"] == symbol)
}
