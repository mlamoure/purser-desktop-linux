//! Stale prices are recommendations. The server flags each line and supplies its value.
use super::*;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub(super) struct Portfolio {
    pub(super) as_of: String,
    accounts: Vec<Account>,
}
#[derive(Debug, Clone, Deserialize, PartialEq)]
struct Account {
    account_id: String,
    name: String,
    currency: String,
    lines: Vec<Holding>,
}
#[derive(Debug, Clone, Deserialize, PartialEq)]
struct Holding {
    symbol: String,
    stale_price: bool,
    market_value: Option<String>,
    price_as_of: Option<String>,
}

impl Model {
    pub(super) fn can_record_price(&self, date: &str, close: &str) -> bool {
        let date = date.trim();
        !close.trim().is_empty()
            && !date.is_empty()
            && crate::register::views::valid_day(date)
            && self
                .portfolio
                .ready()
                .is_some_and(|p| date <= p.as_of.as_str())
    }

    pub(super) fn price_cards(&self, t: &AttentionType) -> Vec<Card> {
        if let Some(message) = self.message(t, &self.portfolio, "the holdings") {
            return vec![message];
        }
        let mut cards = Vec::new();
        for account in self.portfolio.ready().into_iter().flat_map(|p| &p.accounts) {
            if !self.account.is_empty() && self.account != account.account_id {
                continue;
            }
            let key = format!("prices:{}", account.account_id);
            let mut c = Card::new(key.clone(), &t.key, CardKind::Item, &account.name);
            c.anchor = AnchorOf::Account {
                id: account.account_id.clone(),
            };
            c.open = Some(Route::AccountHoldings {
                account_id: account.account_id.clone(),
            });
            let busy = self.busy.contains(&key);
            for line in account.lines.iter().filter(|l| l.stale_price) {
                let value = line
                    .market_value
                    .as_deref()
                    .and_then(crate::money::Amount::parse)
                    .map(|a| a.display_in(&account.currency))
                    .unwrap_or_else(|| "—".into());
                let date = line
                    .price_as_of
                    .as_deref()
                    .map(words::date)
                    .unwrap_or_else(|| "—".into());
                c.lines.push(muted(format!(
                    "{} · {value} at the price of {date}",
                    line.symbol
                )));
                c.actions.push(
                    act(
                        ActId::RecordPrice(line.symbol.clone()),
                        format!("Record price: {}", line.symbol),
                        Style::Outline,
                    )
                    .enabled(!busy),
                );
            }
            if c.actions.is_empty() {
                continue;
            }
            if let Some(Panel::Price {
                key: k,
                symbol,
                date,
                close,
            }) = &self.panel
                && k == &key
            {
                let mut p = PanelView::new(format!("Record price: {symbol}"));
                p.fields.push(Field {
                    key: "close",
                    label: "Price per share".into(),
                    value: close.clone(),
                });
                p.fields.push(Field {
                    key: "date",
                    label: "Date (YYYY-MM-DD)".into(),
                    value: date.clone(),
                });
                p.actions.push(
                    act(ActId::SavePrice, "Save price", Style::Primary)
                        .enabled(!busy && self.can_record_price(date, close)),
                );
                p.actions
                    .push(act(ActId::PanelCancel, "Cancel", Style::Ghost));
                p.error = self.errors.get(&key).cloned();
                if busy {
                    p.busy = Some("Saving price…".into())
                }
                c.panel = Some(p);
            } else {
                c.error = self.errors.get(&key).cloned();
            }
            cards.push(c);
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_prices_use_the_ledger_day_and_preserve_the_exact_close() {
        let mut m = Model::new();
        m.read_done(&ReadKey::Summary,Ok(json!({"types":[{"key":"stale_prices","title":"Stale prices","level":"recommended","count":1}]})));
        assert!(m.wanted().contains(&ReadKey::Portfolio));
        m.read_done(&ReadKey::Portfolio,Ok(json!({"as_of":"2026-12-18","accounts":[{"account_id":"a","name":"Broker","currency":"USD","lines":[{"symbol":"XYZ","stale_price":true,"market_value":"120.00","price_as_of":"2026-09-01"},{"symbol":"ABC","stale_price":false}]}]})));
        let card = m.cards().into_iter().find(|c| c.key == "prices:a").unwrap();
        assert_eq!(card.actions.len(), 1);
        assert_eq!(m.summary.ready().unwrap().counted, 0);
        m.act(&card.key, &card.actions[0].id);
        assert_eq!(m.open_panel_view().unwrap().fields[1].value, "2026-12-18");
        m.panel_field("close", " 3.141592 ".into());
        m.panel_field("date", "2026-12-19".into());
        assert!(m.panel_act(&ActId::SavePrice).is_empty());
        m.panel_field("date", "2026-12-17".into());
        let Effect::Call {
            method,
            path,
            body,
            then,
        } = m.panel_act(&ActId::SavePrice).remove(0)
        else {
            panic!()
        };
        assert_eq!((method, path.as_str()), ("POST", "/prices"));
        assert_eq!(
            body.unwrap(),
            json!({"symbol":"XYZ","date":"2026-12-17","close":"3.141592"})
        );
        assert!(m.panel_act(&ActId::SavePrice).is_empty());
        m.call_done(then.clone(), Err("offline".into()));
        assert_eq!(
            m.open_panel_view().unwrap().error.as_deref(),
            Some("offline")
        );
        assert_eq!(m.panel_act(&ActId::SavePrice).len(), 1);
        m.call_done(then, Ok((200, Value::Null)));
        assert!(m.panel.is_none());
    }
}
