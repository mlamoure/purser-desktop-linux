//! A server-identified competition between two scheduled transactions and two bank rows.

use super::*;

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct Competitor {
    suggestion_id: String,
    match_id: String,
    source_match_id: String,
    draft: Value,
}

#[derive(Clone, Debug)]
pub(super) struct ConfirmedPair {
    source: Suggestion,
    other: Competitor,
    swapped: bool,
    match_ids: [String; 2],
}

#[derive(serde::Deserialize)]
struct ConfirmedMatch {
    id: String,
}

impl Model {
    pub(super) fn competing_reads(&mut self, suggestions: &[Suggestion]) -> Vec<Effect> {
        self.competitors
            .retain(|id, _| suggestions.iter().any(|s| s.id == *id));
        suggestions
            .iter()
            .filter(|s| s.draft_str("reason") == Some("ambiguous"))
            .map(|s| self.get(ReadKey::Competitor(s.id.clone())))
            .collect()
    }

    pub(super) fn competitor_done(&mut self, id: &str, result: Result<Value, String>) {
        if self.find_suggestion(id).is_none() {
            return;
        }
        match result {
            Ok(value) => {
                let next = serde_json::from_value::<Competitor>(value).ok();
                if next.as_ref() != self.competitors.get(id) {
                    self.pair_choices.remove(id);
                }
                if let Some(other) = next {
                    self.competitors.insert(id.into(), other);
                } else {
                    self.competitors.remove(id);
                }
            }
            Err(_) => {
                self.competitors.remove(id);
                self.pair_choices.remove(id);
            }
        }
    }

    pub(super) fn competing_cards(
        &self,
        t: &AttentionType,
        suggestions: impl Iterator<Item = Suggestion>,
    ) -> Vec<Card> {
        let suggestions: Vec<_> = suggestions.collect();
        let mut seen = HashSet::new();
        let mut cards = Vec::new();
        for pair in self.confirmed_pairs.values() {
            seen.extend([pair.source.id.as_str(), pair.other.suggestion_id.as_str()]);
            cards.push(self.competing_card(t, &pair.source, &pair.other, Some(pair)));
        }
        let groups: HashMap<_, _> = suggestions
            .iter()
            .filter_map(|s| {
                let other = self.competitors.get(&s.id)?;
                if self.outcomes.contains_key(&s.id)
                    || self.outcomes.contains_key(&other.suggestion_id)
                    || self.individual_matches.contains(&s.id)
                    || self.individual_matches.contains(&other.suggestion_id)
                {
                    return None;
                }
                Some((s.id.as_str(), other))
            })
            .collect();
        let grouped: HashSet<_> = groups
            .values()
            .map(|other| other.suggestion_id.as_str())
            .collect();
        for s in &suggestions {
            if seen.contains(s.id.as_str()) {
                continue;
            }
            if let Some(other) = groups.get(s.id.as_str()) {
                if seen.insert(other.suggestion_id.as_str()) {
                    seen.insert(s.id.as_str());
                    cards.push(self.competing_card(t, s, other, None));
                }
            } else if !grouped.contains(s.id.as_str()) {
                cards.push(self.suggestion_card(t, s));
            }
        }
        cards
    }

    fn competing_card(
        &self,
        t: &AttentionType,
        source: &Suggestion,
        other: &Competitor,
        confirmed: Option<&ConfirmedPair>,
    ) -> Card {
        let key = format!("s:{}", source.id);
        let counterpart = Suggestion {
            draft: other.draft.clone(),
            ..Suggestion::default()
        };
        let first_name = scheduled_name(source);
        let second_name = scheduled_name(&counterpart);
        let mut card = Card::new(
            key.clone(),
            &t.key,
            CardKind::Item,
            format!("{first_name} and {second_name}"),
        );
        card.lines.push(muted(self.match_account(source)));
        if let Some(pair) = confirmed {
            card.status = Some("Both matches confirmed.".into());
            card.actions
                .push(act(ActId::UndoPair, "Undo both", Style::Outline));
            card.table = Some(pair_table(source, &counterpart, Some(pair.swapped), true));
            self.offer_bank_text(&key, true, &mut card);
        } else {
            let choice = self.pair_choices.get(&source.id);
            card.badges
                .push(("2 possible pairings".into(), Tone::Warning));
            card.table = Some(pair_table(
                source,
                &counterpart,
                choice.copied().flatten(),
                choice.is_some(),
            ));
            match choice {
                None => {
                    card.actions
                        .push(act(ActId::ComparePair, "Compare pairings", Style::Outline))
                }
                Some(swapped) => {
                    for (option, bank) in [(false, source), (true, &counterpart)] {
                        let date = words::comparison_date(
                            bank.draft_str("posted_date").unwrap_or_default(),
                            source.draft_str("expected_date").unwrap_or_default(),
                        );
                        let description = bank
                            .draft_str("posted_description")
                            .unwrap_or("Bank transaction");
                        let amount = money(bank.draft_str("posted_amount"));
                        let selected = if *swapped == Some(option) {
                            " (selected)"
                        } else {
                            ""
                        };
                        let option_label = if option { "Bank B" } else { "Bank A" };
                        let label = format!("{option_label} · {date} · {amount}{selected}");
                        card.actions.push(
                            act(ActId::SelectPair(option), label, Style::Outline).named(format!(
                                "{first_name}: {description} · {date} · {amount}{selected}"
                            )),
                        );
                    }
                    card.actions.push(
                        act(ActId::ConfirmPair, "Confirm both", Style::Primary)
                            .enabled(swapped.is_some()),
                    );
                    if swapped.is_none() {
                        card.lines.push(muted(format!("Choose the bank transaction for {first_name}. The other transaction goes to {second_name}.")));
                    }
                    if let Some(swapped) = swapped {
                        let banks = if *swapped {
                            [&counterpart, source]
                        } else {
                            [source, &counterpart]
                        };
                        for (scheduled, bank) in [source, &counterpart].into_iter().zip(banks) {
                            let (difference, large) = words::match_difference(
                                scheduled.draft_str("expected_amount").unwrap_or("0"),
                                bank.draft_str("posted_amount").unwrap_or("0"),
                                scheduled.draft_str("expected_date").unwrap_or_default(),
                                bank.draft_str("posted_date").unwrap_or_default(),
                            );
                            let text = format!("{} · {difference}", scheduled_name(scheduled));
                            card.lines
                                .push(if large { warn(text) } else { muted(text) });
                        }
                    }
                }
            }
            card.actions.push(act(
                ActId::ReviewPairIndividually,
                "Review individually",
                Style::Ghost,
            ));
        }
        let ids: Vec<_> = [source, &counterpart]
            .into_iter()
            .flat_map(|s| {
                ["expected_id", "posted_id"]
                    .into_iter()
                    .filter_map(|field| s.draft_str(field))
                    .map(String::from)
            })
            .collect();
        if !ids.is_empty() {
            card.actions
                .push(act(ActId::Selection(ids), "Details", Style::Link));
        }
        if self.busy.contains(&key) {
            for action in &mut card.actions {
                action.enabled = false;
            }
        }
        card.error = self.errors.get(&key).cloned();
        card
    }

    pub(super) fn pair_act(&mut self, id: &str, action: &ActId) -> Vec<Effect> {
        let key = format!("s:{id}");
        if self.busy.contains(&key) {
            return Vec::new();
        }
        let effect = match action {
            ActId::UndoPair => {
                let Some(pair) = self.confirmed_pairs.get(id) else {
                    return Vec::new();
                };
                Effect::Call {
                    method: "POST",
                    path: "/matching/undo-proposals".into(),
                    body: Some(json!({"match_ids": pair.match_ids})),
                    then: Then::Pair {
                        id: id.into(),
                        undo: true,
                    },
                }
            }
            _ => {
                let Some(other) = self.competitors.get(id) else {
                    return Vec::new();
                };
                match action {
                    ActId::ReviewPairIndividually => {
                        self.individual_matches
                            .extend([id.to_string(), other.suggestion_id.clone()]);
                        self.pair_choices.remove(id);
                        return Vec::new();
                    }
                    ActId::ComparePair => {
                        self.pair_choices.insert(id.into(), None);
                        return Vec::new();
                    }
                    ActId::SelectPair(swapped) => {
                        self.pair_choices.insert(id.into(), Some(*swapped));
                        return Vec::new();
                    }
                    ActId::ConfirmPair => {
                        let Some(swapped) = self.pair_choices.get(id).copied().flatten() else {
                            return Vec::new();
                        };
                        Effect::Call {
                            method: "POST",
                            path: "/matching/confirm-proposals".into(),
                            body: Some(json!({
                                "suggestion_ids": [id, other.suggestion_id.as_str()],
                                "match_ids": [other.source_match_id.as_str(), other.match_id.as_str()],
                                "swapped": swapped,
                            })),
                            then: Then::Pair {
                                id: id.into(),
                                undo: false,
                            },
                        }
                    }
                    _ => return Vec::new(),
                }
            }
        };
        if !matches!(action, ActId::UndoPair)
            && let (Some(source), Some(other), Some(swapped)) = (
                self.find_suggestion(id).cloned(),
                self.competitors.get(id).cloned(),
                self.pair_choices.get(id).copied().flatten(),
            )
        {
            self.pending_pairs
                .insert(id.into(), (source, other, swapped));
        }
        self.busy.insert(key.clone());
        self.errors.remove(&key);
        vec![effect]
    }

    pub(super) fn pair_done(
        &mut self,
        id: String,
        undo: bool,
        ok: bool,
        body: Value,
        error: String,
    ) {
        let key = format!("s:{id}");
        self.busy.remove(&key);
        let pending = self.pending_pairs.remove(&id);
        if !ok {
            self.errors.insert(key, error);
        } else if undo {
            self.confirmed_pairs.remove(&id);
            self.bank_texts.retain(|h| h.key.host != key);
        } else if let Some((source, other, swapped)) = pending {
            match serde_json::from_value::<[ConfirmedMatch; 2]>(body.clone()) {
                Ok(matches) => {
                    for m in body.as_array().into_iter().flatten() {
                        let second = other.draft.get("expected_id") == m.get("expected_id");
                        let counterpart = Suggestion {
                            draft: other.draft.clone(),
                            ..Suggestion::default()
                        };
                        let name = scheduled_name(if second { &counterpart } else { &source });
                        self.keep_offer(&key, &name, m);
                    }
                    self.confirmed_pairs.insert(
                        id,
                        ConfirmedPair {
                            source,
                            other,
                            swapped,
                            match_ids: matches.map(|m| m.id),
                        },
                    );
                }
                Err(_) => {
                    self.errors.insert(
                        key,
                        "The server did not return both confirmed matches.".into(),
                    );
                }
            }
        }
    }
}

fn scheduled_name(s: &Suggestion) -> String {
    let label = s.draft_str("label").unwrap_or("Scheduled transaction");
    match s
        .draft_str("note")
        .filter(|note| !note.trim().is_empty() && *note != label)
    {
        Some(note) => format!("{label} · {note}"),
        None => label.into(),
    }
}

fn pair_table(
    source: &Suggestion,
    other: &Suggestion,
    choice: Option<bool>,
    comparing: bool,
) -> Table {
    let mut rows = Vec::new();
    let banks = if choice == Some(true) {
        [other, source]
    } else {
        [source, other]
    };
    for (index, (scheduled, bank)) in [source, other].into_iter().zip(banks).enumerate() {
        let due = scheduled.draft_str("expected_date").unwrap_or_default();
        let posted = bank.draft_str("posted_date").unwrap_or_default();
        let estimated = scheduled
            .draft
            .get("amount_estimated")
            .and_then(Value::as_bool)
            == Some(true);
        rows.push(vec![
            "Scheduled".into(),
            words::comparison_date(due, posted),
            scheduled_name(scheduled),
            format!(
                "{}{}",
                if estimated { "≈ " } else { "" },
                money(scheduled.draft_str("expected_amount"))
            ),
        ]);
        if choice.is_some() {
            let bank_index = if choice == Some(true) {
                1 - index
            } else {
                index
            };
            rows.push(bank_row(bank, due, posted, bank_index));
        }
    }
    if comparing && choice.is_none() {
        for (index, bank) in banks.into_iter().enumerate() {
            rows.push(bank_row(
                bank,
                source.draft_str("expected_date").unwrap_or_default(),
                bank.draft_str("posted_date").unwrap_or_default(),
                index,
            ));
        }
    }
    Table {
        headers: vec![
            "Row".into(),
            "Date".into(),
            "Description".into(),
            "Amount".into(),
        ],
        rows,
    }
}

fn bank_row(bank: &Suggestion, due: &str, posted: &str, index: usize) -> Vec<String> {
    vec![
        if index == 0 { "Bank A" } else { "Bank B" }.into(),
        words::comparison_date(posted, due),
        bank.draft_str("posted_description")
            .unwrap_or_default()
            .into(),
        money(bank.draft_str("posted_amount")),
    ]
}
