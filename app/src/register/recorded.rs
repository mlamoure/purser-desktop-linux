//! What a recommended match makes of its bank row (purser#1573, server decision 426; the web's
//! `RecommendedMatchBody` and `matchWords`): the schedule or entry it matches, the scheduled and
//! the bank amount with their difference, and the category or lines the row is recorded as, the
//! line that takes the difference marked. The server computes the lines; nothing here places a
//! difference. The register's preview and Needs attention's match card show the same content.

use super::wire::ProposedMatch;
use crate::bills::dates::format_date;
use crate::bills::rows::sign;
use crate::splits::{self, Card, Change, Line, spoken_signed};

/// The tag on lines the match does not write yet: the schedule asks when the amount differs, and
/// the row's split card proposes them afterwards.
pub const ASKS_FIRST: &str = "asks you first";
pub const LEFT_TO_PLACE: &str = "Left to place";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    /// "Paycheck · scheduled Dec 21, 2026".
    pub subject: String,
    /// Scheduled (or Expected), This deposit (or This payment), and Difference when there is one.
    pub figures: Vec<(&'static str, String)>,
    /// The lines, grouped as the split card groups them, their total the bank row's amount.
    pub lines: Option<Card>,
    /// The one category, by name, when there are no lines.
    pub category: Option<String>,
    pub asks_first: bool,
    /// What the lines leave of the bank amount: only when the schedule has no category line to
    /// put a difference on, so its split card asks for one.
    pub left: Option<String>,
    /// "Recorded as: Salary plus $4,994.78 (…), …. Total plus $3,194.78", or "Category Taxes".
    pub recorded_words: String,
    /// The whole preview for a screen reader.
    pub words: String,
}

impl Recorded {
    /// The preview of `m` on a bank row of `amount`; `None` from a server that does not send
    /// what the row is recorded as.
    pub fn of(
        m: &ProposedMatch,
        amount: &str,
        name: &dyn Fn(&str) -> String,
        currency: &str,
    ) -> Option<Recorded> {
        let recorded = m.recorded_lines.as_ref()?;
        let money_out = sign(amount) < 0;
        let subject = subject(m);

        let mut figures = Vec::new();
        if let Some(expected) = &m.expected_row_amount {
            let label = if m.schedule_name.is_some() {
                "Scheduled"
            } else {
                "Expected"
            };
            figures.push((label, expected.clone()));
        }
        figures.push((
            if money_out {
                "This payment"
            } else {
                "This deposit"
            },
            amount.to_string(),
        ));
        if let Some(v) = m.variance.as_deref().filter(|v| sign(v) != 0) {
            figures.push(("Difference", v.to_string()));
        }

        let lines: Vec<Line> = recorded
            .iter()
            .map(|l| Line {
                target: &l.target,
                amount: &l.amount,
                unbacked: false,
                change: l.difference.as_deref().map(|difference| Change {
                    difference,
                    scheduled: l.scheduled_amount.as_deref(),
                }),
            })
            .collect();
        let card = splits::card(&lines, "", None, name).map(|mut card| {
            card.total = amount.to_string();
            card.total_label = format!(
                "Total · {}",
                if money_out {
                    "this payment"
                } else {
                    "this deposit"
                }
            );
            // A share says nothing about a match: every line shows its amount alone.
            for l in card.groups.iter_mut().flat_map(|g| &mut g.lines) {
                l.share = None;
            }
            card
        });
        let left = card
            .as_ref()
            .and_then(|_| splits::left_of(amount, recorded.iter().map(|l| l.amount.as_str())));
        let category = card
            .is_none()
            .then(|| m.recorded_category.as_deref().map(name))
            .flatten();

        let said = |v: &str| spoken_signed(v, currency);
        let recorded_words = if card.is_some() {
            let mut named: Vec<String> = lines
                .iter()
                .map(|l| {
                    let text = format!("{} {}", splits::line_name(l, name), said(l.amount));
                    match l.change {
                        None => text,
                        Some(Change {
                            difference,
                            scheduled: Some(scheduled),
                        }) => format!(
                            "{text} (difference {}, scheduled {})",
                            said(difference),
                            said(scheduled)
                        ),
                        Some(_) => format!("{text} (added line)"),
                    }
                })
                .collect();
            if let Some(rest) = &left {
                named.push(format!("{LEFT_TO_PLACE} {}", said(rest)));
            }
            format!(
                "Recorded as{}: {}. Total {}",
                if m.asks_first {
                    format!(" ({ASKS_FIRST})")
                } else {
                    String::new()
                },
                named.join(", "),
                said(amount)
            )
        } else {
            category
                .as_ref()
                .map(|c| format!("Category {c}"))
                .unwrap_or_default()
        };
        let mut parts = vec![
            subject.clone(),
            figures
                .iter()
                .map(|(label, value)| format!("{label} {}", said(value)))
                .collect::<Vec<_>>()
                .join(", "),
        ];
        if !recorded_words.is_empty() {
            parts.push(recorded_words.clone());
        }
        Some(Recorded {
            subject,
            figures,
            lines: card,
            category,
            asks_first: m.asks_first,
            left,
            recorded_words,
            words: parts.join(". "),
        })
    }
}

/// "Paycheck · scheduled Dec 21, 2026"; an entry that is not a schedule's by its payee or
/// description and its date alone.
fn subject(m: &ProposedMatch) -> String {
    let name = m
        .schedule_name
        .as_deref()
        .or(m.expected_payee.as_deref())
        .or(m.expected_description.as_deref())
        .unwrap_or("An expected row");
    match m.expected_date.as_deref() {
        Some(date) => format!(
            "{name} · {}{}",
            if m.schedule_name.is_some() {
                "scheduled "
            } else {
                ""
            },
            format_date(Some(date))
        ),
        None => name.to_string(),
    }
}
