//! What changed on screen, and how long it glows (server decision 285, DESIGN.md §4).
//!
//! - **Merge.** The register subscribes to its head page (the newest rows). A new answer is
//!   merged into the rows the app holds by id: rows in the head are replaced or added, rows
//!   pushed below the head by new ones stay, and rows gone from the head are removed.
//! - **Glow.** A row whose displayed values changed glows for about four seconds and shows its
//!   previous values struck through; a new row glows; a row a `changed` notice names glows even
//!   when nothing it shows changed, and carries the agent's name when the write came from a
//!   claimed agent request. A bulk notice refreshes without glowing. A notice no update
//!   follows within a second glows its named rows on its own, as on the web.

use super::protocol::Changed;
use crate::data::{Cleared, Row};
use crate::money::Amount;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long a change glows.
pub const GLOW: Duration = Duration::from_secs(4);
/// A notice waits this long for the update it announces before it glows on its own.
pub const NOTICE_WAIT: Duration = Duration::from_secs(1);
/// A notice older than this no longer belongs to an update.
const NOTICE_MAX_AGE: Duration = Duration::from_secs(5);

/// A row's values before the change: only the ones that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Previous {
    pub date: Option<String>,
    pub payee: Option<String>,
    pub amount: Option<Amount>,
    pub cleared: Option<Cleared>,
}

impl Previous {
    pub fn between(old: &Row, new: &Row) -> Option<Self> {
        let p = Previous {
            date: (old.date != new.date).then(|| old.date.clone()),
            payee: (old.payee != new.payee).then(|| old.payee.clone()),
            amount: (old.amount != new.amount).then(|| old.amount.clone()),
            cleared: (old.cleared != new.cleared).then_some(old.cleared),
        };
        (p != Previous::default()).then_some(p)
    }

    pub fn is_empty(&self) -> bool {
        *self == Previous::default()
    }

    /// For screen readers: "was $12.00, was Contoso Coffee".
    pub fn spoken(&self) -> String {
        let mut parts = Vec::new();
        if let Some(a) = &self.amount {
            parts.push(format!("was {}", a.spoken()));
        }
        if let Some(p) = &self.payee {
            parts.push(format!("was {p}"));
        }
        if let Some(d) = &self.date {
            parts.push(format!(
                "was {}",
                crate::data::date_words(d, false).unwrap_or_else(|| d.clone())
            ));
        }
        if let Some(c) = &self.cleared {
            parts.push(format!("was {}", c.words()));
        }
        parts.join(", ")
    }
}

/// The register after a head update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merge {
    pub rows: Vec<Row>,
    /// How many of `rows` are the head page.
    pub head_len: usize,
    pub added: Vec<String>,
    pub changed: Vec<(String, Previous)>,
    pub removed: Vec<String>,
}

impl Merge {
    pub fn is_noop(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

/// Merge a new head page into the rows (newest first). `old_head_len` is how many of `old`
/// came from the previous head answer (for a full first load, the page size).
pub fn merge_head(old: &[Row], old_head_len: usize, new_head: Vec<Row>) -> Merge {
    let old_head_len = old_head_len.min(old.len());
    let by_id: HashMap<&str, &Row> = old.iter().map(|r| (r.id.as_str(), r)).collect();
    let new_ids: HashSet<String> = new_head.iter().map(|r| r.id.clone()).collect();
    let mut added = Vec::new();
    let mut changed = Vec::new();
    for r in &new_head {
        match by_id.get(r.id.as_str()) {
            None => added.push(r.id.clone()),
            Some(old) => {
                if let Some(p) = Previous::between(old, r) {
                    changed.push((r.id.clone(), p));
                }
            }
        }
    }
    let old_head = &old[..old_head_len];
    let missing: Vec<usize> = (0..old_head.len())
        .filter(|&i| !new_ids.contains(old_head[i].id.as_str()))
        .collect();
    // Rows pushed below the head by new rows are the old head's last ones: the trailing block
    // of missing rows, at most as many as were added. Any other missing row is gone.
    let trailing = missing
        .iter()
        .rev()
        .zip((0..old_head.len()).rev())
        .take_while(|(m, i)| *m == i)
        .count();
    let pushed: HashSet<usize> = missing[missing.len() - trailing..]
        .iter()
        .take(added.len())
        .copied()
        .collect();
    let removed: Vec<String> = missing
        .iter()
        .filter(|i| !pushed.contains(i))
        .map(|&i| old_head[i].id.clone())
        .collect();
    let head_len = new_head.len();
    let mut rows = new_head;
    let mut kept: Vec<usize> = pushed.into_iter().collect();
    kept.sort_unstable();
    rows.extend(kept.into_iter().map(|i| old_head[i].clone()));
    rows.extend(
        old[old_head_len..]
            .iter()
            .filter(|r| !new_ids.contains(r.id.as_str()))
            .cloned(),
    );
    Merge {
        rows,
        head_len,
        added,
        changed,
        removed,
    }
}

/// One row's glow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glow {
    pub started: Instant,
    pub previous: Previous,
    pub by_agent: bool,
}

#[derive(Clone, Debug)]
struct Notice {
    at: Instant,
    ids: Vec<String>,
    by_agent: bool,
    bulk: bool,
}

/// The glows of one view.
#[derive(Default)]
pub struct Glows {
    rows: HashMap<String, Glow>,
    notices: Vec<Notice>,
}

impl Glows {
    /// A `changed` notice arrived (before the update it announces).
    pub fn notice(&mut self, c: &Changed, now: Instant) {
        self.notices.push(Notice {
            at: now,
            ids: c.transaction_ids().map(String::from).collect(),
            by_agent: c.by_agent(),
            bulk: c.bulk,
        });
    }

    fn start(&mut self, id: &str, previous: Previous, by_agent: bool, now: Instant) {
        let g = self.rows.entry(id.to_string()).or_insert(Glow {
            started: now,
            previous: Previous::default(),
            by_agent: false,
        });
        g.started = now;
        if !previous.is_empty() {
            g.previous = previous;
        }
        g.by_agent |= by_agent;
    }

    /// An update was merged: glow what changed and what the pending notices name. Returns the
    /// ids that now glow (none after a bulk notice).
    pub fn merged(
        &mut self,
        m: &Merge,
        present: &dyn Fn(&str) -> bool,
        now: Instant,
    ) -> Vec<String> {
        let notices: Vec<Notice> = std::mem::take(&mut self.notices)
            .into_iter()
            .filter(|n| now.duration_since(n.at) <= NOTICE_MAX_AGE)
            .collect();
        if notices.iter().any(|n| n.bulk) {
            return Vec::new();
        }
        let agent: HashSet<&str> = notices
            .iter()
            .filter(|n| n.by_agent)
            .flat_map(|n| n.ids.iter().map(String::as_str))
            .collect();
        let mut lit = Vec::new();
        for (id, prev) in &m.changed {
            self.start(id, prev.clone(), agent.contains(id.as_str()), now);
            lit.push(id.clone());
        }
        for id in &m.added {
            self.start(id, Previous::default(), agent.contains(id.as_str()), now);
            lit.push(id.clone());
        }
        for n in &notices {
            for id in &n.ids {
                if present(id) && !lit.contains(id) {
                    self.start(id, Previous::default(), n.by_agent, now);
                    lit.push(id.clone());
                }
            }
        }
        // A view that reads several pages hears one update per page: a notice naming rows this
        // update did not hold waits for the update that brings them (another page's answer),
        // or for `settle`.
        self.notices = notices
            .into_iter()
            .filter_map(|mut n| {
                n.ids.retain(|id| !lit.contains(id) && !present(id));
                (!n.ids.is_empty()).then_some(n)
            })
            .collect();
        lit
    }

    /// A row an agent's change request named, which the view read again (issue #8): it glows
    /// with the agent's name whatever notices are pending (a bulk notice holds back only the
    /// glows of an update). An empty `previous` keeps the old values a head update that arrived
    /// first recorded for the same change.
    pub fn agent_changed(&mut self, id: &str, previous: Previous, now: Instant) {
        self.start(id, previous, true, now);
    }

    /// Notices no update followed within a second glow their named rows on their own. A row the
    /// view does not hold yet (a new row whose update is late) keeps its notice, so the update
    /// that brings it still glows it with the agent's name, until the notice is too old (#55).
    pub fn settle(&mut self, present: &dyn Fn(&str) -> bool, now: Instant) -> Vec<String> {
        let mut lit = Vec::new();
        for mut n in std::mem::take(&mut self.notices) {
            let age = now.saturating_duration_since(n.at);
            if age < NOTICE_WAIT {
                self.notices.push(n);
                continue;
            }
            if n.bulk || age > NOTICE_MAX_AGE {
                continue;
            }
            let mut waiting = Vec::new();
            for id in std::mem::take(&mut n.ids) {
                if present(&id) {
                    self.start(&id, Previous::default(), n.by_agent, now);
                    lit.push(id);
                } else {
                    waiting.push(id);
                }
            }
            if !waiting.is_empty() {
                n.ids = waiting;
                self.notices.push(n);
            }
        }
        lit
    }

    /// The row's glow and its strength, 1.0 at the start fading to 0.0 at the end of [`GLOW`]
    /// (a drawing weight, not a value).
    pub fn get(&self, id: &str, now: Instant) -> Option<(&Glow, f32)> {
        let g = self.rows.get(id)?;
        let age = now.saturating_duration_since(g.started);
        (age < GLOW).then(|| (g, 1.0 - age.as_secs_f32() / GLOW.as_secs_f32()))
    }

    /// Drop finished glows; true while any glow or notice is still pending.
    pub fn prune(&mut self, now: Instant) -> bool {
        self.rows
            .retain(|_, g| now.saturating_duration_since(g.started) < GLOW);
        !self.rows.is_empty() || !self.notices.is_empty()
    }

    pub fn has_pending_notices(&self) -> bool {
        !self.notices.is_empty()
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.notices.clear();
    }
}
