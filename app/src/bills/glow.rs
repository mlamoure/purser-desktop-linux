//! What glows on the Bills & income page when a live update changes it (server decision 285,
//! DESIGN.md §4): a schedule row or an occurrence whose shown values changed glows for
//! [`GLOW`] with its previous values struck through; a new one glows; one a `changed` notice
//! names glows even when nothing it shows changed, and carries the agent's name when the write
//! came from a claimed agent request; a bulk notice refreshes without glowing; a notice no
//! update follows within [`NOTICE_WAIT`] glows on its own. The first answer only catches up.
//!
//! The register's [`crate::live::glow`] compares register rows; this compares named fields,
//! which is what a table of schedules shows.

pub use crate::live::glow::{GLOW, NOTICE_WAIT};
use crate::live::protocol::Changed;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const NOTICE_MAX_AGE: Duration = Duration::from_secs(5);

/// The values a row shows, by field name.
pub type Fields = Vec<(&'static str, String)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glow {
    pub started: Instant,
    /// The fields that changed, with their previous values.
    pub previous: Fields,
    pub by_agent: bool,
}

impl Glow {
    pub fn previous(&self, field: &str) -> Option<&str> {
        self.previous
            .iter()
            .find(|(k, _)| *k == field)
            .map(|(_, v)| v.as_str())
    }

    /// "just changed by Ada, was $12.00" for the accessible name.
    pub fn spoken(&self, agent: &str) -> String {
        let mut s = "just changed".to_string();
        if self.by_agent {
            s.push_str(&format!(" by {agent}"));
        }
        for (_, v) in &self.previous {
            s.push_str(&format!(", was {v}"));
        }
        s
    }
}

#[derive(Clone, Debug)]
struct Notice {
    at: Instant,
    ids: Vec<String>,
    by_agent: bool,
    bulk: bool,
}

#[derive(Default)]
pub struct FieldGlows {
    rows: HashMap<String, Glow>,
    notices: Vec<Notice>,
}

impl FieldGlows {
    /// A `changed` notice: keeps the ids of the entity kinds this view shows.
    pub fn notice(&mut self, c: &Changed, kinds: &[&str], now: Instant) {
        self.notices.push(Notice {
            at: now,
            ids: c
                .entities
                .iter()
                .filter(|e| kinds.contains(&e.kind.as_str()))
                .map(|e| e.id.clone())
                .collect(),
            by_agent: c.by_agent(),
            bulk: c.bulk,
        });
    }

    fn start(&mut self, id: &str, previous: Fields, by_agent: bool, now: Instant) {
        let g = self.rows.entry(id.to_string()).or_insert(Glow {
            started: now,
            previous: Vec::new(),
            by_agent: false,
        });
        g.started = now;
        if !previous.is_empty() {
            g.previous = previous;
        }
        g.by_agent |= by_agent;
    }

    /// An answer replaced `old` with `new` (id → shown fields): glow what changed, what was
    /// added and what the pending notices name. Returns the ids that now glow.
    pub fn update(
        &mut self,
        old: &HashMap<String, Fields>,
        new: &HashMap<String, Fields>,
        now: Instant,
    ) -> Vec<String> {
        let notices: Vec<Notice> = std::mem::take(&mut self.notices)
            .into_iter()
            .filter(|n| now.duration_since(n.at) <= NOTICE_MAX_AGE)
            .collect();
        // A bulk write refreshes without glowing; rows a notice names still glow, even when a bulk
        // notice came in the same window (the app's own write, then a change made elsewhere).
        let bulk = notices.iter().any(|n| n.bulk);
        let named = |id: &str| {
            notices
                .iter()
                .any(|n| !n.bulk && n.ids.iter().any(|x| x == id))
        };
        let agent = |id: &str| {
            notices
                .iter()
                .any(|n| n.by_agent && n.ids.iter().any(|x| x == id))
        };
        let mut lit = Vec::new();
        let mut ids: Vec<&String> = new.keys().collect();
        ids.sort();
        for id in ids {
            if bulk && !named(id) {
                continue;
            }
            let fields = &new[id];
            match old.get(id) {
                None => {
                    self.start(id, Vec::new(), agent(id), now);
                    lit.push(id.clone());
                }
                Some(before) => {
                    let changed: Fields = before
                        .iter()
                        .filter(|(k, v)| fields.iter().any(|(nk, nv)| nk == k && nv != v))
                        .cloned()
                        .collect();
                    if !changed.is_empty() {
                        self.start(id, changed, agent(id), now);
                        lit.push(id.clone());
                    }
                }
            }
        }
        for n in &notices {
            for id in &n.ids {
                if new.contains_key(id) && !lit.contains(id) {
                    self.start(id, Vec::new(), n.by_agent, now);
                    lit.push(id.clone());
                }
            }
        }
        lit
    }

    /// Notices no update followed within a second glow their named rows on their own.
    pub fn settle(&mut self, present: &dyn Fn(&str) -> bool, now: Instant) -> Vec<String> {
        let (due, keep): (Vec<Notice>, Vec<Notice>) = std::mem::take(&mut self.notices)
            .into_iter()
            .partition(|n| now.duration_since(n.at) >= NOTICE_WAIT);
        self.notices = keep;
        let mut lit = Vec::new();
        for n in due.into_iter().filter(|n| !n.bulk) {
            for id in n.ids {
                if present(&id) {
                    self.start(&id, Vec::new(), n.by_agent, now);
                    lit.push(id);
                }
            }
        }
        lit
    }

    /// The glow and its strength, 1.0 fading to 0.0 over [`GLOW`].
    pub fn get(&self, id: &str, now: Instant) -> Option<(&Glow, f32)> {
        let g = self.rows.get(id)?;
        let age = now.saturating_duration_since(g.started);
        (age < GLOW).then(|| (g, 1.0 - age.as_secs_f32() / GLOW.as_secs_f32()))
    }

    /// Drop finished glows; true while any glow or notice is pending.
    pub fn prune(&mut self, now: Instant) -> bool {
        self.rows
            .retain(|_, g| now.saturating_duration_since(g.started) < GLOW);
        !self.rows.is_empty() || !self.notices.is_empty()
    }

    pub fn has_notices(&self) -> bool {
        !self.notices.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::protocol::Entity;

    fn fields(amount: &str) -> Fields {
        vec![("who", "Rent".into()), ("amount", amount.into())]
    }

    #[test]
    fn a_changed_field_glows_with_its_old_value_and_the_agent() {
        let now = Instant::now();
        let mut g = FieldGlows::default();
        let old = HashMap::from([("s1".to_string(), fields("-$1.00"))]);
        let new = HashMap::from([
            ("s1".to_string(), fields("-$2.00")),
            ("s2".to_string(), fields("-$3.00")),
        ]);
        g.notice(
            &Changed {
                entities: vec![Entity {
                    kind: "schedule".into(),
                    id: "s1".into(),
                }],
                request_ids: vec!["r".into()],
                ..Changed::default()
            },
            &["schedule"],
            now,
        );
        assert_eq!(g.update(&old, &new, now), vec!["s1", "s2"]);
        let (s1, _) = g.get("s1", now).unwrap();
        assert_eq!(s1.previous("amount"), Some("-$1.00"));
        assert!(s1.by_agent);
        assert_eq!(s1.spoken("Ada"), "just changed by Ada, was -$1.00");
        assert!(!g.get("s2", now).unwrap().0.by_agent);
        assert!(g.get("s1", now + GLOW).is_none());

        let mut g = FieldGlows::default();
        g.notice(
            &Changed {
                bulk: true,
                ..Changed::default()
            },
            &["schedule"],
            now,
        );
        assert!(
            g.update(&old, &new, now).is_empty(),
            "bulk refreshes quietly"
        );

        // The app's own write (bulk) and a change made elsewhere in the same window: only the
        // row the second notice names glows.
        let mut g = FieldGlows::default();
        g.notice(
            &Changed {
                bulk: true,
                ..Changed::default()
            },
            &["schedule"],
            now,
        );
        g.notice(
            &Changed {
                entities: vec![Entity {
                    kind: "schedule".into(),
                    id: "s1".into(),
                }],
                request_ids: vec!["r".into()],
                ..Changed::default()
            },
            &["schedule"],
            now,
        );
        assert_eq!(g.update(&old, &new, now), vec!["s1"]);
        let (s1, _) = g.get("s1", now).unwrap();
        assert!(s1.by_agent);
        assert_eq!(s1.previous("amount"), Some("-$1.00"));
    }
}
