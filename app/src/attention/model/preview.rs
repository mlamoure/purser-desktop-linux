//! The Overview's Needs attention card (issue #9): a calm preview of the page, as the web
//! Dashboard's card (server main, `components/NeedsAttention.tsx`) draws it.
//!
//! One tab per problem or decide type with something in it, in the summary's order, then one
//! tab for every recommendation together; a tab shows its type's help line and its first
//! [`PREVIEW`] items as the page's own cards (the same buttons, keys and panels), and a "See
//! all …" entry only when it left items out. What was done for the person is one quiet line
//! per type at the bottom. Every entry that leads on opens the Needs attention page on its type
//! ([`ActId::OpenType`]).
//!
//! The tab selection follows the web: the first (most urgent) tab once the counts first arrive,
//! then only the person moves it; a tab whose type has emptied stays while it is selected, so a
//! decided card keeps its Undo.

use super::*;

/// How many items a tab shows.
pub const PREVIEW: usize = 3;

/// The tab that holds every recommendation (no type has this key).
pub const RECOMMENDATIONS: &str = "level:recommended";

/// One tab of the card.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub key: String,
    pub title: String,
    /// The number the tab adds to the counted total; `None` when a listed tab adds nothing.
    pub count: Option<u32>,
    pub problem: bool,
    /// Nothing is in it now (only the selected tab can be listed so).
    pub emptied: bool,
}

impl Tab {
    /// What a screen reader hears: "Problems: Late bills, 2".
    pub fn label(&self, problems: &str) -> String {
        format!(
            "{}{}{}",
            if self.problem {
                format!("{problems}: ")
            } else {
                String::new()
            },
            self.title,
            self.count.map(|n| format!(", {n}")).unwrap_or_default()
        )
    }
}

fn link_card(type_key: &str, text: String, name: String, open: Route) -> Card {
    let mut c = Card::new(
        format!("all:{type_key}"),
        type_key,
        CardKind::Link,
        text.clone(),
    );
    c.actions
        .push(act(ActId::OpenType(type_key.to_string()), text, Style::Ghost).named(name));
    c.open = Some(open);
    c
}

fn page_on(type_key: &str) -> Route {
    Route::NeedsAttention {
        type_key: Some(type_key.to_string()),
    }
}

impl Model {
    /// The tabs: each problem or decide type with something in it, then the recommendations
    /// together; `keep` (the selected tab) stays even when its count has dropped to zero.
    pub fn preview_tabs(&self, keep: Option<&str>) -> Vec<Tab> {
        let Some(s) = self.summary.ready() else {
            return Vec::new();
        };
        let mut tabs: Vec<Tab> = s
            .types
            .iter()
            .filter(|t| t.level == "problem" || t.level == "decide")
            .filter(|t| t.count > 0 || keep == Some(t.key.as_str()))
            .map(|t| Tab {
                key: t.key.clone(),
                title: t.title.clone(),
                // Uncategorized transactions count only inside the window.
                count: (t.counted > 0).then_some(t.counted),
                problem: t.level == "problem",
                emptied: t.count == 0,
            })
            .collect();
        if let Some(level) = s.levels.iter().find(|l| l.key == "recommended")
            && (level.count > 0 || keep == Some(RECOMMENDATIONS))
        {
            tabs.push(Tab {
                key: RECOMMENDATIONS.into(),
                title: level.title.clone(),
                count: (level.count > 0).then_some(level.count),
                problem: false,
                emptied: level.count == 0,
            });
        }
        tabs
    }

    /// The header's counted numbers: "2 problems", "3 to decide" (problems are the warning).
    pub fn level_badges(&self) -> Vec<(String, bool)> {
        let Some(s) = self.summary.ready() else {
            return Vec::new();
        };
        ["problem", "decide"]
            .iter()
            .filter_map(|k| s.levels.iter().find(|l| l.key == *k))
            .filter(|l| l.counted > 0)
            .map(|l| {
                (
                    words::level_count(&l.key, &l.title, l.counted),
                    l.key == "problem",
                )
            })
            .collect()
    }

    /// The level title a problem tab is read with ("Problems").
    pub fn problems_level_title(&self) -> String {
        self.problems_title()
    }

    /// Show the tab `key`: its type's reads (none for the recommendations).
    pub fn preview_select(&mut self, key: &str) -> Vec<Effect> {
        self.select_type(Some(key.to_string()))
    }

    /// The all-clear line, unless the selected tab is one that has just emptied.
    pub fn preview_clear_line(&self, current: Option<&Tab>) -> Option<&'static str> {
        if current.is_some_and(|t| t.emptied) {
            return None;
        }
        self.summary.ready().and_then(words::clear_line)
    }

    /// The card's entries for the tab `key`, then the Done for you lines: what `j`/`k` move
    /// through. A type's tab is its help line (with what its actions did), its first items and
    /// "See all …" when items were left out; the recommendations' tab is the level's help line
    /// and one entry per recommended type with "Review N".
    pub fn preview_cards(&self, key: &str) -> Vec<Card> {
        let Some(s) = self.summary.ready() else {
            return Vec::new();
        };
        let mut out = if key == RECOMMENDATIONS {
            self.recommendation_cards(s)
        } else if let Some(t) = s.types.iter().find(|t| t.key == key) {
            self.type_preview(t)
        } else {
            Vec::new()
        };
        let done = s.levels.iter().find(|l| l.key == "done");
        for t in s.types.iter().filter(|t| t.level == "done" && t.count > 0) {
            let what = if t.count == 1 { "See it" } else { "See them" };
            let text = format!(
                "{}{} {}",
                done.map(|l| format!("{} · ", l.title)).unwrap_or_default(),
                t.count,
                t.title.to_lowercase()
            );
            let mut c = Card::new(format!("done:{}", t.key), &t.key, CardKind::Message, text);
            c.actions.push(
                act(ActId::OpenType(t.key.clone()), what, Style::Ghost)
                    .named(format!("{what}: {}, on the Needs attention page", t.title)),
            );
            c.open = Some(page_on(&t.key));
            out.push(c);
        }
        out
    }

    fn recommendation_cards(&self, s: &Summary) -> Vec<Card> {
        let mut out = Vec::new();
        if let Some(level) = s.levels.iter().find(|l| l.key == "recommended")
            && !level.help.is_empty()
        {
            out.push(Card::new(
                format!("help:{RECOMMENDATIONS}"),
                RECOMMENDATIONS,
                CardKind::Message,
                &level.help,
            ));
        }
        let types: Vec<&AttentionType> = s
            .types
            .iter()
            .filter(|t| t.level == "recommended" && t.count > 0)
            .collect();
        if types.is_empty() {
            out.push(nothing(RECOMMENDATIONS));
        }
        for t in types {
            let mut c = Card::new(format!("rec:{}", t.key), &t.key, CardKind::Item, &t.title);
            c.lines.push(muted(&t.help));
            c.actions.push(
                act(
                    ActId::OpenType(t.key.clone()),
                    format!("Review {}", t.count),
                    Style::Outline,
                )
                .named(format!("Review {}: {}", t.count, t.title)),
            );
            c.open = Some(page_on(&t.key));
            out.push(c);
        }
        out
    }

    fn type_preview(&self, t: &AttentionType) -> Vec<Card> {
        // The page's cards for this type (the model shows only the selected type).
        let cards: Vec<Card> = self
            .cards()
            .into_iter()
            .filter(|c| c.type_key == t.key)
            .collect();
        let mut out = Vec::new();
        let mut items = Vec::new();
        for c in cards {
            match c.kind {
                // The heading becomes the help line, with what the list's actions did under
                // it; the tab already names the type, and bulk decisions stay on the page.
                CardKind::Heading => {
                    let mut h = c;
                    let help = if h.lines.is_empty() {
                        String::new()
                    } else {
                        h.lines.remove(0).text
                    };
                    h.title = help;
                    h.kind = CardKind::Message;
                    h.count = None;
                    h.problem = false;
                    h.caption = None;
                    h.badges.clear();
                    h.actions
                        .retain(|a| matches!(a.id, ActId::DismissNotice(_)));
                    h.panel = None;
                    out.push(h);
                }
                CardKind::Item => items.push(c),
                // "Show 10 more" is the page's; loading and errors stay.
                _ if c.key.starts_with("more:") => {}
                _ => out.push(c),
            }
        }
        let review = matches!(body_of(t), "uncategorized" | "reconciliation_adjustments");
        if review {
            // The accounts with the most rows first.
            let count = |c: &Card| self.review_rows(t, &c.key);
            items.sort_by(|a, b| count(b).cmp(&count(a)).then_with(|| a.title.cmp(&b.title)));
        }
        let listed = items.len();
        let shown: Vec<Card> = items.into_iter().take(PREVIEW).collect();
        let what = t.title.to_lowercase();
        let all_of = format!("See all {} {what}", t.count);
        let see_all = match body_of(t) {
            "late_bills" | "unmatched_entries" | "suggestions" => {
                (t.count as usize > shown.len() && !shown.is_empty()).then_some(all_of)
            }
            "uncategorized" | "reconciliation_adjustments" | "split_entries" => {
                (listed > PREVIEW).then(|| format!("See all {listed} accounts"))
            }
            "bank_connections" => {
                (listed > PREVIEW).then(|| format!("See all {listed} bank logins"))
            }
            "rules_to_closed_accounts" => {
                (listed > PREVIEW).then(|| format!("See all {listed} rules"))
            }
            // A kind this version cannot draw: the page is where it is.
            "none" if t.count > 0 => Some(if t.count == 1 {
                format!("See 1 {what}")
            } else {
                all_of
            }),
            _ => None,
        };
        let loading = out.iter().any(|c| c.key.starts_with("x:"));
        if shown.is_empty() && !loading && see_all.is_none() {
            out.retain(|c| !c.key.starts_with("x:"));
            out.push(nothing(&t.key));
        }
        out.extend(shown);
        if let Some(text) = see_all {
            let name = format!("{text}: {}, on the Needs attention page", t.title);
            out.push(link_card(&t.key, text, name, page_on(&t.key)));
        }
        out
    }

    /// How many rows a review card's account has (its key is `r:<type>:<account>`).
    fn review_rows(&self, t: &AttentionType, card_key: &str) -> u32 {
        let id = card_key.rsplit(':').next().unwrap_or_default();
        self.review
            .ready()
            .and_then(|r| r.accounts.iter().find(|a| a.account_id == id))
            .map(|a| {
                if body_of(t) == "uncategorized" {
                    a.uncategorized
                } else {
                    a.reconciliation_adjustments
                }
            })
            .unwrap_or(0)
    }
}

/// A selected tab whose type has emptied, kept while the person is on it.
fn nothing(type_key: &str) -> Card {
    let mut c = Card::new(
        format!("x:{type_key}"),
        type_key,
        CardKind::Message,
        "Nothing here now.",
    );
    c.anchor = AnchorOf::Item;
    c
}
