//! What each button does ([`Model::act`], [`Model::panel_act`]) and what a write's answer
//! changes ([`Model::call_done`]). Every write is one call, as the web page makes it; the lists
//! are read again after it.

use super::panels::{date_choices, link_flags};
use super::*;

/// A write's answer: the HTTP status and body, or why there was none.
pub type Answer = Result<(u16, Value), String>;

impl Model {
    fn call(
        method: &'static str,
        path: impl Into<String>,
        body: Option<Value>,
        then: Then,
    ) -> Effect {
        Effect::Call {
            method,
            path: path.into(),
            body,
            then,
        }
    }

    /// The `/matching/link-preview` read for the open link (or merge) panel.
    pub(super) fn link_preview(&self, counts: bool) -> Option<Effect> {
        let ids = self.link_ids()?;
        Some(Effect::Get {
            key: ReadKey::LinkPreview(counts),
            path: "/matching/link-preview".into(),
            query: Vec::new(),
            body: Some(json!({"transaction_ids": ids, "counts": counts})),
        })
    }

    /// The rows the open link panel would link.
    fn link_ids(&self) -> Option<Vec<String>> {
        match &self.panel {
            Some(Panel::Link { id, .. }) => {
                let s = self.find_suggestion(id)?;
                Some(match s.kind.as_str() {
                    "transfer_pair" => vec![
                        s.draft_str("outgoing_id")?.to_string(),
                        s.draft_str("incoming_id")?.to_string(),
                    ],
                    _ => {
                        let mut v = vec![s.draft_str("split_transaction_id")?.to_string()];
                        v.extend(
                            s.draft
                                .get("rows")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .filter_map(|r| r.get("id").and_then(Value::as_str))
                                .map(String::from),
                        );
                        v
                    }
                })
            }
            Some(Panel::Merge {
                account,
                entries,
                rows,
                ..
            }) => {
                let g = self.merge_group(account)?;
                let mut v: Vec<String> = Vec::new();
                for (e, on) in g.entries.iter().zip(entries) {
                    if *on && !v.contains(&e.transaction_id) {
                        v.push(e.transaction_id.clone());
                    }
                }
                for (r, on) in g.rows.iter().zip(rows) {
                    if *on {
                        v.push(r.transaction_id.clone());
                    }
                }
                Some(v)
            }
            _ => None,
        }
    }

    /// Close the open panel (Esc, Cancel); the focus goes back to its card.
    pub fn close_panel(&mut self) -> Vec<Effect> {
        if self.panel.take().is_some() {
            vec![Effect::FocusList]
        } else {
            Vec::new()
        }
    }

    fn open(&mut self, panel: Panel, mut reads: Vec<Effect>) -> Vec<Effect> {
        if let Some(old) = &self.panel {
            self.errors.remove(&old.card_key());
        }
        self.errors.remove(&panel.card_key());
        self.panel = Some(panel);
        reads.push(Effect::FocusPanel);
        reads
    }

    /// The action `id` of the card `key` (a click, or its number key).
    pub fn act(&mut self, key: &str, id: &ActId) -> Vec<Effect> {
        let (prefix, rest) = key.split_once(':').unwrap_or((key, ""));
        match id {
            ActId::FeedSettings(id, name) => vec![Effect::FeedSettings(Route::Account {
                id: id.clone(),
                name: name.clone(),
            })],
            ActId::Selection(ids) => vec![Effect::Navigate(Route::Selection {
                ids: ids.clone(),
                note: String::new(),
            })],
            ActId::Retry => {
                // The failed read of the card's type, again.
                let ty = rest.split(':').next().unwrap_or_default().to_string();
                let keys: Vec<ReadKey> = self
                    .wanted()
                    .into_iter()
                    .filter(|k| self.read_failed(k))
                    .collect();
                let _ = ty;
                keys.into_iter()
                    .map(|k| {
                        self.set_loading_force(&k);
                        self.get(k)
                    })
                    .collect()
            }
            ActId::OpenType(type_key) => vec![Effect::Navigate(Route::NeedsAttention {
                type_key: Some(type_key.clone()),
            })],
            ActId::DismissNotice(nid) => {
                self.notices.retain(|(_, i, _)| i != nid);
                self.bank_texts.retain(|h| h.key.host != *nid);
                Vec::new()
            }
            ActId::RecordPrice(symbol) => {
                let Some(portfolio) = self.portfolio.ready() else {
                    return vec![];
                };
                if self.busy.contains(key) {
                    return vec![];
                }
                self.open(
                    Panel::Price {
                        key: key.into(),
                        symbol: symbol.clone(),
                        date: portfolio.as_of.clone(),
                        close: String::new(),
                    },
                    vec![],
                )
            }
            ActId::DismissAllAsk => {
                let count = self
                    .summary
                    .ready()
                    .and_then(|s| s.types.iter().find(|t| t.key == rest))
                    .map(|t| t.count)
                    .unwrap_or(0);
                self.open(
                    Panel::DismissAll {
                        type_key: rest.to_string(),
                        count,
                    },
                    Vec::new(),
                )
            }
            ActId::ComparePair
            | ActId::ReviewPairIndividually
            | ActId::SelectPair(_)
            | ActId::ConfirmPair
            | ActId::UndoPair => self.pair_act(rest, id),
            ActId::ConfirmBulk => {
                let Some(t) = self
                    .summary
                    .ready()
                    .and_then(|s| s.types.iter().find(|t| t.key == rest))
                    .cloned()
                else {
                    return Vec::new();
                };
                let ids = self.bulk_ids(&t).unwrap_or_default();
                if ids.is_empty() {
                    return Vec::new();
                }
                self.busy.insert(key.to_string());
                self.errors.remove(key);
                vec![self.bulk_step(rest.to_string(), ids, 0, Vec::new())]
            }
            ActId::More => {
                let e = self
                    .kinds
                    .entry(rest.to_string())
                    .or_insert((Load::Idle, PAGE));
                e.1 += PAGE;
                vec![self.get(ReadKey::Kind(rest.to_string()))]
            }
            ActId::BillFind | ActId::BillSettle | ActId::BillDate | ActId::BillSkip => {
                let which = match id {
                    ActId::BillFind => BillPanel::Find,
                    ActId::BillSettle => BillPanel::Settle,
                    ActId::BillDate => BillPanel::Date,
                    _ => BillPanel::Skip,
                };
                let tid = rest.to_string();
                // The same button again closes its panel (it toggles, as aria-expanded says).
                if matches!(&self.panel, Some(Panel::Bill { id, which: w, .. }) if *id == tid && *w == which)
                {
                    return self.close_panel();
                }
                let reads = vec![self.get(ReadKey::Expected(tid.clone()))];
                self.open(
                    Panel::Bill {
                        id: tid,
                        entry: prefix == "e",
                        which,
                        detail: Load::Loading,
                        candidates: Load::Idle,
                        days: None,
                        cursor: 0,
                        picked: None,
                        amount: String::new(),
                        date: String::new(),
                        choice: 0,
                        own: String::new(),
                        problem: None,
                    },
                    reads,
                )
            }
            ActId::BillRemind => {
                let Some(b) = self.bill(rest).cloned() else {
                    return Vec::new();
                };
                self.busy.insert(key.to_string());
                self.errors.remove(key);
                vec![Self::call(
                    "POST",
                    format!("/expected/{}/remind", b.transaction_id),
                    None,
                    Then::Bill {
                        id: b.transaction_id.clone(),
                        entry: false,
                        kind: "remind",
                        name: words::bill_name(&b, false),
                        recurring: words::is_recurring(&b),
                        extra: String::new(),
                    },
                )]
            }
            // The bill's schedule opens in its form on Bills & income (the web's
            // `/schedules?edit=<id>`).
            ActId::EditSchedule => vec![Effect::Navigate(
                match self.bill(rest).and_then(|b| b.schedule_id.clone()) {
                    Some(id) => Route::EditSchedule { id },
                    None => Route::BillsAndIncome,
                },
            )],
            ActId::EditEntry | ActId::OpenRegister => self
                .cards()
                .into_iter()
                .find(|c| c.key == key)
                .and_then(Card::open_effect)
                .into_iter()
                .collect(),
            ActId::Go(route) => vec![Effect::Navigate(route.clone())],
            ActId::Decide(decision, scope) => {
                let Some(s) = self.find_suggestion(rest).cloned() else {
                    return Vec::new();
                };
                self.busy.insert(key.to_string());
                self.errors.remove(key);
                vec![Self::call(
                    "POST",
                    format!("/suggestions/{}/decide", s.id),
                    Some(json!({"decision": decision, "reject_scope": scope})),
                    Then::Decide {
                        id: s.id.clone(),
                        kind: s.kind.clone(),
                        decision,
                    },
                )]
            }
            ActId::RejectAsk => {
                self.rejecting.insert(rest.to_string());
                Vec::new()
            }
            ActId::RejectCancel => {
                self.rejecting.remove(rest);
                Vec::new()
            }
            ActId::LinkOpen => {
                let Some(s) = self.find_suggestion(rest).cloned() else {
                    return Vec::new();
                };
                let label = if s.kind == "transfer_pair" {
                    "Link as transfer"
                } else {
                    "Match to the split entry"
                };
                let mut out = self.open(
                    Panel::Link {
                        id: s.id.clone(),
                        label,
                        preview: Load::Loading,
                        counted: Load::Idle,
                        checked: None,
                        earlier: false,
                    },
                    Vec::new(),
                );
                out.extend(self.link_preview(false));
                out
            }
            ActId::Undo => {
                self.busy.insert(key.to_string());
                self.errors.remove(key);
                vec![Self::call(
                    "POST",
                    format!("/suggestions/{rest}/undo"),
                    None,
                    Then::Undo {
                        id: rest.to_string(),
                    },
                )]
            }
            ActId::PickOpen => {
                let id = rest.to_string();
                let panel = Panel::Pick {
                    id: id.clone(),
                    rows: Load::Loading,
                    cursor: 0,
                };
                self.panel = Some(panel);
                let read = self.get(ReadKey::Posted(id));
                vec![read, Effect::FocusPanel]
            }
            ActId::Evidence => {
                if matches!(&self.panel, Some(Panel::Evidence { id, .. }) if id == rest) {
                    return self.close_panel();
                }
                let read = self.get(ReadKey::Evidence(rest.to_string()));
                self.open(
                    Panel::Evidence {
                        id: rest.to_string(),
                        detail: Load::Loading,
                    },
                    vec![read],
                )
            }
            ActId::AmountWithin | ActId::AmountAny => {
                let Some(Outcome::Confirmed { offer: Some(o), .. }) = self.outcomes.get(rest)
                else {
                    return Vec::new();
                };
                let label = self
                    .find_suggestion(rest)
                    .and_then(|s| s.draft_str("label"))
                    .unwrap_or("This schedule")
                    .to_string();
                let (body, text) = match (id, &o.suggested_percent) {
                    (ActId::AmountWithin, Some(p)) => (
                        json!({"amount_match": "within", "within_percent": p}),
                        format!("{label} is now confirmed automatically within {p}%."),
                    ),
                    _ => (
                        json!({"amount_match": "any"}),
                        format!("{label} is now confirmed automatically at any amount."),
                    ),
                };
                self.busy.insert(key.to_string());
                vec![Self::call(
                    "PATCH",
                    format!("/schedules/{}", o.schedule_id),
                    Some(body),
                    Then::AmountMatch {
                        id: rest.to_string(),
                        text,
                    },
                )]
            }
            ActId::AmountNo | ActId::PriceNo => {
                if let Some(Outcome::Confirmed {
                    offer_done,
                    price_done,
                    ..
                }) = self.outcomes.get_mut(rest)
                {
                    if *id == ActId::AmountNo {
                        *offer_done = true;
                    } else {
                        *price_done = true;
                    }
                }
                Vec::new()
            }
            ActId::PriceUpdate => {
                let Some(Outcome::Confirmed { price: Some(p), .. }) = self.outcomes.get(rest)
                else {
                    return Vec::new();
                };
                let label = self
                    .find_suggestion(rest)
                    .and_then(|s| s.draft_str("label"))
                    .unwrap_or("This schedule")
                    .to_string();
                let text = format!("{label} is now {}.", money(Some(&p.to_amount)));
                let call = Self::call(
                    "PATCH",
                    format!("/schedules/{}", p.schedule_id),
                    Some(json!({"amount": p.to_amount})),
                    Then::PriceChange {
                        id: rest.to_string(),
                        text,
                    },
                );
                self.busy.insert(key.to_string());
                vec![call]
            }
            ActId::Activate => {
                let Some(Outcome::RuleCreated { rule_id, .. }) = self.outcomes.get(rest) else {
                    return Vec::new();
                };
                let call = Self::call(
                    "POST",
                    format!("/rules/{rule_id}/state"),
                    Some(json!({"state": "active"})),
                    Then::Activate {
                        id: rest.to_string(),
                    },
                );
                self.busy.insert(key.to_string());
                vec![call]
            }
            ActId::LeaveDraft => {
                self.forget_card(rest);
                self.refresh_all()
            }
            ActId::SendToReview => {
                self.busy.insert(key.to_string());
                vec![Self::call(
                    "POST",
                    format!("/matching/{rest}/review"),
                    None,
                    Then::SendToReview {
                        id: rest.to_string(),
                    },
                )]
            }
            ActId::UndoAttached => {
                self.busy.insert(key.to_string());
                vec![Self::call(
                    "POST",
                    format!("/suggestions/{rest}/undo"),
                    None,
                    Then::UndoAttached {
                        id: rest.to_string(),
                    },
                )]
            }
            ActId::OtherSnooze | ActId::OtherNever | ActId::OtherRestore => {
                let decision = match id {
                    ActId::OtherSnooze => "snooze",
                    ActId::OtherNever => "never",
                    _ => "restore",
                };
                self.busy.insert(key.to_string());
                self.errors.remove(key);
                vec![Self::call(
                    "POST",
                    "/attention/dismiss",
                    Some(json!({"kind": "uncategorized_other", "decision": decision})),
                    Then::DismissOther,
                )]
            }
            ActId::MergeReview => {
                let mut parts = rest.rsplitn(2, ':');
                let ix: usize = parts.next().and_then(|i| i.parse().ok()).unwrap_or(0);
                let account = parts.next().unwrap_or_default().to_string();
                let Some(g) = self.merge_group(&account) else {
                    return Vec::new();
                };
                let Some(c) = g.combinations.get(ix) else {
                    return Vec::new();
                };
                let entries = g
                    .entries
                    .iter()
                    .map(|e| {
                        c.entries
                            .iter()
                            .any(|x| x.transaction_id == e.transaction_id && x.line == e.line)
                    })
                    .collect();
                let rows = g
                    .rows
                    .iter()
                    .map(|r| r.transaction_id == c.row.transaction_id)
                    .collect();
                self.open(
                    Panel::Merge {
                        account,
                        combination: ix,
                        entries,
                        rows,
                        cursor: 0,
                        preview: None,
                        preview_key: String::new(),
                        link: None,
                    },
                    Vec::new(),
                )
            }
            _ => self.panel_act(id),
        }
    }

    fn read_failed(&self, key: &ReadKey) -> bool {
        match key {
            ReadKey::Summary => matches!(self.summary, Load::Failed(_)),
            ReadKey::Accounts => matches!(self.accounts, Load::Failed(_)),
            ReadKey::Bills => matches!(self.bills, Load::Failed(_)),
            ReadKey::Review => matches!(self.review, Load::Failed(_)),
            ReadKey::RulesConfirmed => matches!(self.confirmed, Load::Failed(_)),
            ReadKey::Attached => matches!(self.attached, Load::Failed(_)),
            ReadKey::Logins => matches!(self.logins, Load::Failed(_)),
            ReadKey::Rules => matches!(self.rules, Load::Failed(_)),
            ReadKey::Portfolio => matches!(self.portfolio, Load::Failed(_)),
            ReadKey::Merges => matches!(self.merges, Load::Failed(_)),
            ReadKey::Kind(k) => self
                .kinds
                .get(k)
                .is_some_and(|(l, _)| matches!(l, Load::Failed(_))),
            _ => false,
        }
    }

    fn set_loading_force(&mut self, key: &ReadKey) {
        if let ReadKey::Kind(k) = key
            && let Some(e) = self.kinds.get_mut(k)
        {
            e.0 = Load::Loading;
            return;
        }
        self.set_loading(key);
    }

    /// Retry the summary itself (its read failed: the page shows "Retry attention checks").
    pub fn retry_summary(&mut self) -> Vec<Effect> {
        self.summary = Load::Loading;
        vec![self.get(ReadKey::Summary)]
    }

    fn bulk_step(
        &self,
        type_key: String,
        ids: Vec<String>,
        index: usize,
        failed: Vec<String>,
    ) -> Effect {
        let _ = type_key;
        Self::call(
            "POST",
            format!("/suggestions/{}/decide", ids[index]),
            Some(json!({"decision": "accept", "reject_scope": "exact"})),
            Then::Bulk { ids, index, failed },
        )
    }

    /// Keep a decided card on the page (match: its Undo; trade rule: Activate).
    fn keep_card(&mut self, id: &str) {
        let Some(s) = self.find_suggestion(id).cloned() else {
            return;
        };
        let list = self.kept_cards.entry(s.kind.clone()).or_default();
        if !list.iter().any(|k| k.id == s.id) {
            list.push(s);
        }
    }

    fn forget_card(&mut self, id: &str) {
        for v in self.kept_cards.values_mut() {
            v.retain(|s| s.id != id);
        }
        self.outcomes.remove(id);
    }

    /// The open panel's action `id`.
    pub fn panel_act(&mut self, id: &ActId) -> Vec<Effect> {
        let Some(panel) = self.panel.clone() else {
            return Vec::new();
        };
        match (id, panel) {
            (ActId::Selection(_), _) => self.act("", id),
            (
                ActId::SavePrice,
                Panel::Price {
                    key,
                    symbol,
                    date,
                    close,
                },
            ) => {
                if !self.can_record_price(&date, &close) || !self.busy.insert(key.clone()) {
                    return vec![];
                }
                self.errors.remove(&key);
                vec![Self::call(
                    "POST",
                    "/prices",
                    Some(json!({"symbol": symbol, "date": date.trim(), "close": close.trim()})),
                    Then::RecordPrice { key, symbol },
                )]
            }
            (ActId::PanelCancel, _) => self.close_panel(),
            (
                ActId::PanelRetry,
                Panel::Bill {
                    id, which, detail, ..
                },
            ) => {
                if let (BillPanel::Find, Load::Ready(_)) = (which, &detail) {
                    if let Some(Panel::Bill { candidates, .. }) = &mut self.panel {
                        *candidates = Load::Loading;
                    }
                    vec![self.get(ReadKey::Candidates(id))]
                } else {
                    if let Some(Panel::Bill { detail, .. }) = &mut self.panel {
                        *detail = Load::Loading;
                    }
                    vec![self.get(ReadKey::Expected(id))]
                }
            }
            (ActId::PanelRetry, Panel::Pick { id, .. }) => {
                if let Some(Panel::Pick { rows, .. }) = &mut self.panel {
                    *rows = Load::Loading;
                }
                vec![self.get(ReadKey::Posted(id))]
            }
            (ActId::PanelBack, Panel::Bill { .. }) => {
                if let Some(Panel::Bill { picked, .. }) = &mut self.panel {
                    *picked = None;
                }
                Vec::new()
            }
            (ActId::PanelSearchMore, Panel::Bill { id, candidates, .. }) => {
                let wider = candidates.ready().and_then(|c| c.wider_days);
                if let Some(Panel::Bill { days, cursor, .. }) = &mut self.panel {
                    *days = wider;
                    *cursor = 0;
                }
                vec![self.get(ReadKey::Candidates(id))]
            }
            (
                ActId::PanelLink,
                Panel::Bill {
                    id,
                    entry,
                    candidates,
                    picked: Some(i),
                    ..
                },
            ) => {
                let Some(c) = candidates.ready().and_then(|c| c.rows.get(i)).cloned() else {
                    return Vec::new();
                };
                self.bill_call(
                    &id,
                    entry,
                    "link",
                    json!({"posted_id": c.transaction_id}),
                    String::new(),
                )
            }
            (
                ActId::PanelSettle,
                Panel::Bill {
                    id,
                    entry,
                    amount,
                    date,
                    detail,
                    ..
                },
            ) => {
                let negative = detail
                    .ready()
                    .and_then(|d| d.amount.as_deref())
                    .is_some_and(|a| a.trim().starts_with('-'));
                let problem = match (words::typed_amount(&amount), words::parse_typed_date(&date)) {
                    (None, _) => Some("Enter the amount as a number, such as 84.25."),
                    (_, None) => Some("Choose the date it was paid."),
                    _ => None,
                };
                if let Some(p) = problem {
                    if let Some(Panel::Bill { problem, .. }) = &mut self.panel {
                        *problem = Some(p.into());
                    }
                    return Vec::new();
                }
                let typed = words::typed_amount(&amount).expect("checked");
                let iso = words::parse_typed_date(&date).expect("checked");
                let signed = format!("{}{typed}", if negative { "-" } else { "" });
                let extra = format!("{} on {}", money(Some(&signed)), words::date(&iso));
                self.bill_call(
                    &id,
                    entry,
                    "settle",
                    json!({"amount": signed, "date": iso}),
                    extra,
                )
            }
            (
                ActId::PanelChangeDate,
                Panel::Bill {
                    id,
                    entry,
                    choice,
                    own,
                    detail,
                    ..
                },
            ) => {
                let today = detail
                    .ready()
                    .map(|d| d.ledger_today.clone())
                    .unwrap_or_default();
                let date = if choice == 3 {
                    words::parse_typed_date(&own)
                } else {
                    date_choices(&today).get(choice).map(|(_, d)| d.clone())
                };
                let Some(date) = date else {
                    if let Some(Panel::Bill { problem, .. }) = &mut self.panel {
                        *problem = Some("Choose a date.".into());
                    }
                    return Vec::new();
                };
                self.bill_call(
                    &id,
                    entry,
                    "reschedule",
                    json!({"date": date}),
                    date.clone(),
                )
            }
            (ActId::PanelSkip, Panel::Bill { id, entry, .. }) => {
                self.bill_call(&id, entry, "skip", Value::Null, String::new())
            }
            (ActId::PanelDismissAll, Panel::DismissAll { type_key, count }) => {
                let key = format!("h:{type_key}");
                self.busy.insert(key.clone());
                self.errors.remove(&key);
                let mut body = json!({
                    "kind": type_key, "decision": "reject", "confirm_count": count,
                });
                if !self.account.is_empty() {
                    body["account"] = json!(self.account);
                }
                self.panel = None;
                vec![
                    Effect::FocusList,
                    Self::call(
                        "POST",
                        "/attention/dismiss",
                        Some(body),
                        Then::DismissAll { type_key },
                    ),
                ]
            }
            (
                ActId::PanelConfirmLink,
                Panel::Link {
                    id,
                    preview,
                    counted,
                    checked,
                    earlier,
                    ..
                },
            ) => {
                let Some(s) = self.find_suggestion(&id).cloned() else {
                    return Vec::new();
                };
                let mut body = link_flags(&preview, &counted, checked, earlier);
                body.insert("decision".into(), json!("accept"));
                body.insert("reject_scope".into(), json!("exact"));
                self.busy.insert(format!("s:{id}"));
                self.errors.remove(&format!("s:{id}"));
                vec![Self::call(
                    "POST",
                    format!("/suggestions/{id}/decide"),
                    Some(Value::Object(body)),
                    Then::Decide {
                        id,
                        kind: s.kind,
                        decision: "accept",
                    },
                )]
            }
            (ActId::PanelPick, Panel::Pick { id, rows, cursor }) => {
                let Some(row) = rows.ready().and_then(|r| r.get(cursor)).cloned() else {
                    return Vec::new();
                };
                let Some(expected) = self
                    .find_suggestion(&id)
                    .and_then(|s| s.draft_str("expected_id"))
                    .map(String::from)
                else {
                    return Vec::new();
                };
                self.busy.insert(format!("s:{id}"));
                vec![Self::call(
                    "POST",
                    "/matching/match",
                    Some(json!({"expected_id": expected, "posted_id": row.id})),
                    Then::Pick { id },
                )]
            }
            (
                ActId::PanelPreview,
                Panel::Merge {
                    account,
                    combination,
                    ..
                },
            ) => self.merge_call(&account, combination, true),
            (
                ActId::PanelMerge,
                Panel::Merge {
                    account,
                    combination,
                    ..
                },
            ) => self.merge_call(&account, combination, false),
            _ => Vec::new(),
        }
    }

    fn bill_call(
        &mut self,
        id: &str,
        entry: bool,
        kind: &'static str,
        body: Value,
        extra: String,
    ) -> Vec<Effect> {
        let key = format!("{}:{id}", if entry { "e" } else { "b" });
        let Some(b) = self.bill(id).cloned() else {
            return Vec::new();
        };
        self.busy.insert(key.clone());
        self.errors.remove(&key);
        if let Some(Panel::Bill { problem, .. }) = &mut self.panel {
            *problem = None;
        }
        vec![Self::call(
            "POST",
            format!("/expected/{id}/{kind}"),
            (!body.is_null()).then_some(body),
            Then::Bill {
                id: id.to_string(),
                entry,
                kind,
                name: words::bill_name(&b, entry),
                recurring: words::is_recurring(&b),
                extra,
            },
        )]
    }

    fn merge_call(&mut self, account: &str, combination: usize, dry_run: bool) -> Vec<Effect> {
        let Some(g) = self.merge_group(account).cloned() else {
            return Vec::new();
        };
        let Some(Panel::Merge {
            entries,
            rows,
            link,
            ..
        }) = self.panel.clone()
        else {
            return Vec::new();
        };
        let chosen_entries: Vec<Value> = g
            .entries
            .iter()
            .zip(&entries)
            .filter(|(_, on)| **on)
            .map(|(e, _)| json!({"transaction_id": e.transaction_id, "line": e.line}))
            .collect();
        let chosen_rows: Vec<&str> = g
            .rows
            .iter()
            .zip(&rows)
            .filter(|(_, on)| **on)
            .map(|(r, _)| r.transaction_id.as_str())
            .collect();
        let mut body = json!({
            "entries": chosen_entries,
            "row_ids": chosen_rows,
            "account": g.account_id,
            "dry_run": dry_run,
        });
        if !dry_run {
            // Several entries or rows are never settled on their own, so no rule is offered.
            let flags = match &link {
                Some((preview, checked)) => link_flags(preview, &Load::Idle, *checked, false),
                None => link_flags(&Load::Idle, &Load::Idle, Some(false), false),
            };
            for (k, v) in flags {
                body[k] = v;
            }
        }
        let key = format!("m:{account}:{combination}");
        self.busy.insert(key.clone());
        self.errors.remove(&key);
        vec![Self::call(
            "POST",
            "/merges",
            Some(body),
            Then::Merge {
                account: account.to_string(),
                dry_run,
            },
        )]
    }

    /// "Also match this bank text next time": the schedule of the offer `key` takes `text`, what
    /// the person left in its field.
    pub fn also_match(&mut self, key: &OfferKey, text: &str) -> Vec<Effect> {
        let Some(h) = self
            .bank_texts
            .iter_mut()
            .find(|h| h.key == *key && h.added.is_none() && !h.busy)
        else {
            return Vec::new();
        };
        h.busy = true;
        h.error = None;
        let (path, body) = h.offer.request(text);
        vec![Self::call(
            "PATCH",
            path,
            Some(body),
            Then::AlsoMatch {
                key: key.clone(),
                text: text.to_string(),
            },
        )]
    }

    /// No thanks: the offer goes, and the match stays.
    pub fn drop_offer(&mut self, key: &OfferKey) {
        self.bank_texts.retain(|h| h.key != *key);
    }

    /// The person typed after a refusal: its words no longer say anything about the field.
    pub fn offer_edited(&mut self, key: &OfferKey) {
        for h in self.bank_texts.iter_mut().filter(|h| h.key == *key) {
            h.error = None;
        }
    }

    // ---- answers -------------------------------------------------------------------------------

    /// A write's answer. Returns what to do next (read again, the next bulk confirm, focus).
    pub fn call_done(&mut self, then: Then, answer: Answer) -> Vec<Effect> {
        let ok = matches!(&answer, Ok((s, _)) if (200..300).contains(s));
        let error = match &answer {
            Ok((_, body)) if !ok => error_detail(body),
            Err(e) => e.clone(),
            _ => String::new(),
        };
        let body = answer.map(|(_, b)| b).unwrap_or(Value::Null);
        let mut refresh = ok;
        let mut out = Vec::new();
        match then {
            Then::RecordPrice { key, symbol } => {
                self.busy.remove(&key);
                if ok {
                    self.notices.push((
                        "stale_prices".into(),
                        key.clone(),
                        format!("Recorded price for {symbol}."),
                    ));
                    if matches!(&self.panel, Some(Panel::Price {key:k, symbol:s,..}) if *k==key && *s==symbol)
                    {
                        out.extend(self.close_panel());
                    }
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::AlsoMatch { key, text } => {
                if let Some(h) = self.bank_texts.iter_mut().find(|h| h.key == key) {
                    h.busy = false;
                    if ok {
                        h.added = Some(text);
                    } else {
                        h.error = Some(error);
                    }
                }
            }
            Then::Pair { id, undo } => self.pair_done(id, undo, ok, body, error),
            Then::Bill {
                id,
                entry,
                kind,
                name,
                recurring,
                extra,
            } => {
                let key = format!("{}:{id}", if entry { "e" } else { "b" });
                self.busy.remove(&key);
                let ty = if entry {
                    "unmatched_entries"
                } else {
                    "late_bills"
                };
                if ok {
                    let answer = body.clone();
                    let extra = if kind == "remind" {
                        serde_json::from_value::<ActionOut>(body)
                            .ok()
                            .and_then(|a| a.remind_on)
                            .unwrap_or_default()
                    } else {
                        extra
                    };
                    if matches!(&self.panel, Some(p) if p.card_key() == key) {
                        self.panel = None;
                        out.push(Effect::FocusList);
                    }
                    self.notice(ty, &id, words::done_text(kind, &name, recurring, &extra));
                    // Find payment: the bank text it offers the schedule goes with the notice.
                    self.keep_offer(&id, &name, &answer);
                } else if let Some((_, resolution)) = settled_detail(&body) {
                    // Settled by something else: nothing was changed; say what settled it.
                    if matches!(&self.panel, Some(p) if p.card_key() == key) {
                        self.panel = None;
                        out.push(Effect::FocusList);
                    }
                    self.notice(ty, &id, words::settled_text(&name, Some(&resolution)));
                    refresh = true;
                } else {
                    // A bank row taken meanwhile: back to a fresh list.
                    if kind == "link"
                        && let Some(Panel::Bill { picked, .. }) = &mut self.panel
                    {
                        *picked = None;
                        out.push(self.get(ReadKey::Candidates(id.clone())));
                    }
                    self.errors.insert(key, error);
                }
            }
            Then::Decide { id, kind, decision } => {
                let key = format!("s:{id}");
                self.busy.remove(&key);
                if ok {
                    self.rejecting.remove(&id);
                    self.keep_offer(&key, &self.match_name(&id), &body["match"]);
                    let d: DecisionOut = serde_json::from_value(body).unwrap_or_default();
                    if matches!(&self.panel, Some(p) if p.card_key() == key) {
                        self.panel = None;
                        out.push(Effect::FocusList);
                    }
                    match (kind.as_str(), decision) {
                        ("match", "accept") => {
                            self.keep_card(&id);
                            self.outcomes.insert(
                                id.clone(),
                                Outcome::Confirmed {
                                    offer: d.amount_match_offer,
                                    price: d.price_change_offer,
                                    offer_text: None,
                                    price_text: None,
                                    offer_done: false,
                                    price_done: false,
                                },
                            );
                        }
                        ("match", "reject") => {
                            self.keep_card(&id);
                            self.outcomes.insert(id.clone(), Outcome::NotThis);
                        }
                        ("trade_rule", "accept") if d.rule.is_some() => {
                            self.keep_card(&id);
                            self.outcomes.insert(
                                id.clone(),
                                Outcome::RuleCreated {
                                    rule_id: d.rule.map(|r| r.id).unwrap_or_default(),
                                    projected: d.projected_matches.unwrap_or(0),
                                },
                            );
                        }
                        _ => {
                            let ty = self.type_of_kind(&kind);
                            let text = match (kind.as_str(), decision) {
                                (_, "snooze") => "Snoozed for 30 days.".to_string(),
                                (_, "reject") => "Rejected. Purser remembers it.".to_string(),
                                ("sign_change", _) => "Acknowledged. Purser tells you again only if the bank re-sends another transaction this way.".to_string(),
                                ("schedule", _) => "Scheduled transaction created.".to_string(),
                                ("split", _) => "Split as suggested.".to_string(),
                                ("transfer_pair", _) => "Linked as one transfer.".to_string(),
                                ("split_backing", _) => "Matched to the split entry.".to_string(),
                                _ => "Done.".to_string(),
                            };
                            self.notice(&ty, &id, text);
                        }
                    }
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::Undo { id } => {
                let key = format!("s:{id}");
                self.busy.remove(&key);
                if ok {
                    self.outcomes.remove(&id);
                    self.bank_texts.retain(|h| h.key.host != key);
                    if matches!(&self.panel, Some(p) if p.card_key() == key) {
                        self.panel = None;
                    }
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::Pick { id } => {
                let key = format!("s:{id}");
                self.busy.remove(&key);
                if ok {
                    self.outcomes.insert(id.clone(), Outcome::Picked);
                    self.keep_offer(&key, &self.match_name(&id), &body);
                    self.panel = None;
                    out.push(Effect::FocusList);
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::AmountMatch { id, text } | Then::PriceChange { id, text } => {
                let key = format!("s:{id}");
                self.busy.remove(&key);
                let amount = matches!(
                    self.outcomes.get(&id),
                    Some(Outcome::Confirmed {
                        offer: Some(_),
                        offer_done: false,
                        ..
                    })
                ) && text.contains("automatically");
                if ok {
                    if let Some(Outcome::Confirmed {
                        offer_done,
                        price_done,
                        offer_text,
                        price_text,
                        ..
                    }) = self.outcomes.get_mut(&id)
                    {
                        if amount {
                            *offer_done = true;
                            *offer_text = Some(text);
                        } else {
                            *price_done = true;
                            *price_text = Some(text);
                        }
                    }
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::Activate { id } => {
                let key = format!("s:{id}");
                self.busy.remove(&key);
                if ok {
                    self.forget_card(&id);
                    self.notice("category_rules", &id, "The rule is active.".into());
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::SendToReview { id } | Then::UndoAttached { id } => {
                let key = format!("d:{id}");
                self.busy.remove(&key);
                if ok {
                    self.notice(
                        "confirmed_automatically",
                        &id,
                        "Sent back for your review.".into(),
                    );
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::DismissAll { type_key } => {
                let key = format!("h:{type_key}");
                self.busy.remove(&key);
                // Either way the count and the cards are read again.
                refresh = true;
                if ok {
                    let d: DismissOut = serde_json::from_value(body).unwrap_or_default();
                    self.dismissed.insert(type_key, d.dismissed.unwrap_or(0));
                } else if error.contains("confirm_count=") {
                    self.errors.insert(
                        key,
                        "The list changed since this page loaded. Check it and dismiss again."
                            .into(),
                    );
                } else {
                    self.errors.insert(key, error);
                }
            }
            Then::DismissOther => {
                self.busy.remove("o:other");
                if ok {
                    let d: DismissOut = serde_json::from_value(body).unwrap_or_default();
                    self.other_done = (d.hidden == Some(true)).then_some(d);
                    if !self.kept_types.contains(&"uncategorized_other".to_string()) {
                        self.kept_types.push("uncategorized_other".into());
                    }
                } else {
                    self.errors.insert("o:other".into(), error);
                }
            }
            Then::Bulk {
                ids,
                index,
                mut failed,
            } => {
                if ok {
                    self.keep_card(&ids[index]);
                    let (host, name) = (format!("s:{}", ids[index]), self.match_name(&ids[index]));
                    self.keep_offer(&host, &name, &body["match"]);
                    self.outcomes.insert(
                        ids[index].clone(),
                        Outcome::Confirmed {
                            offer: None,
                            price: None,
                            offer_text: None,
                            price_text: None,
                            offer_done: true,
                            price_done: true,
                        },
                    );
                } else {
                    failed.push(error);
                }
                if index + 1 < ids.len() {
                    // One at a time, as the web does.
                    return vec![self.bulk_step(String::new(), ids, index + 1, failed)];
                }
                let key = format!("h:{}", self.type_of_kind("match"));
                self.busy.remove(&key);
                if let Some(first) = failed.first() {
                    self.errors.insert(
                        key,
                        format!("{} could not be confirmed: {first}", failed.len()),
                    );
                }
                refresh = true;
            }
            Then::Merge { account, dry_run } => {
                let key = self
                    .panel
                    .as_ref()
                    .map(Panel::card_key)
                    .unwrap_or_else(|| format!("m:{account}:0"));
                self.busy.remove(&key);
                if !ok {
                    if dry_run && let Some(Panel::Merge { preview, .. }) = &mut self.panel {
                        *preview = None;
                    }
                    self.errors.insert(key, error);
                    return out;
                }
                let m: MergeOut = serde_json::from_value(body).unwrap_or_default();
                if dry_run {
                    let sel = self.merge_selection_key();
                    let one_to_one = m.entries.len() == 1 && m.rows.len() == 1;
                    if let Some(Panel::Merge {
                        preview,
                        preview_key,
                        link,
                        ..
                    }) = &mut self.panel
                    {
                        *preview = Some(m);
                        *preview_key = sel;
                        *link = one_to_one.then_some((Load::Loading, None));
                    }
                    if one_to_one {
                        out.extend(self.link_preview(false));
                    }
                    refresh = false;
                } else {
                    // The combination leaves the list when it is read again: said above it.
                    self.notice(
                        "split_entries",
                        &key,
                        format!(
                            "Matched {}.",
                            plural(m.entries.len() as i64, "split entry", "split entries")
                        ),
                    );
                    self.panel = None;
                    out.push(Effect::FocusList);
                }
            }
        }
        if refresh {
            out.extend(self.refresh_all());
        }
        out
    }

    /// The type a suggestion kind belongs to (from the summary).
    fn type_of_kind(&self, kind: &str) -> String {
        self.summary
            .ready()
            .and_then(|s| {
                s.types
                    .iter()
                    .find(|t| t.kinds.iter().any(|k| k.kind == kind))
            })
            .map(|t| t.key.clone())
            .unwrap_or_default()
    }
}
