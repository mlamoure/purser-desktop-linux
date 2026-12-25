//! Back and Forward (DESIGN.md §17.4 "Getting around", L80): the pages a person has been on,
//! as a browser keeps them, without a window.
//!
//! Each entry is the page's [`Route`] and the view it was left in ([`ViewState`], from
//! `Page::save_view`). The nearest entry each way also keeps the page itself (`K`, the shell's
//! page handle), so one step back or forward shows the page exactly as it was, what it read and
//! drafts included (its live reads wait while it is out of sight and catch up when it is shown);
//! further entries hold only their route and view, so hidden pages do not keep
//! their reads alive. Going back to such an entry opens the page again and hands it the view
//! (`Page::restore_view`).
//!
//! A sign-in change clears it (L67): the previous person's pages are not reachable.

use crate::nav::Route;
use crate::pages::ViewState;

/// How many pages Back reaches.
pub const LIMIT: usize = 50;

/// One page in the history.
pub struct Entry<K> {
    pub route: Route,
    pub view: Option<ViewState>,
    /// The page itself, for the nearest entry each way.
    pub kept: Option<K>,
    /// The page was opened from the page before it as a drill-down (a report's filtered
    /// transactions, a holding, a settings section): Esc goes back from it as well.
    pub drill: bool,
}

impl<K> Entry<K> {
    pub fn new(route: Route, view: Option<ViewState>, kept: Option<K>) -> Self {
        Entry {
            route,
            view,
            kept,
            drill: false,
        }
    }
}

pub struct History<K> {
    back: Vec<Entry<K>>,
    forward: Vec<Entry<K>>,
}

impl<K> Default for History<K> {
    fn default() -> Self {
        History {
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
}

impl<K> History<K> {
    /// The person went somewhere new from `left`: it goes on the Back list and Forward empties.
    pub fn visit(&mut self, left: Entry<K>) {
        self.forward.clear();
        Self::push(&mut self.back, left);
    }

    /// Back from `current`: the entry to show, with `current` on the Forward list. `None` (and
    /// `current` dropped) when there is nothing before it.
    pub fn back(&mut self, current: Entry<K>) -> Option<Entry<K>> {
        let to = self.back.pop()?;
        Self::push(&mut self.forward, current);
        Some(to)
    }

    /// Forward from `current`, as [`History::back`] the other way.
    pub fn forward(&mut self, current: Entry<K>) -> Option<Entry<K>> {
        let to = self.forward.pop()?;
        Self::push(&mut self.back, current);
        Some(to)
    }

    /// Add `entry` as the nearest of `list`: the one before it lets go of its page, and the
    /// oldest goes past [`LIMIT`].
    fn push(list: &mut Vec<Entry<K>>, entry: Entry<K>) {
        if let Some(previous) = list.last_mut() {
            previous.kept = None;
        }
        list.push(entry);
        if list.len() > LIMIT {
            list.remove(0);
        }
    }

    /// Keep `page` with the nearest entry of the Forward list (`forward`) or the Back list: the
    /// page just left by Back or Forward, which [`History::back`] put there without it.
    pub fn keep(&mut self, forward: bool, page: K) {
        let list = if forward {
            &mut self.forward
        } else {
            &mut self.back
        };
        if let Some(e) = list.last_mut() {
            e.kept = Some(page);
        }
    }

    /// The page Back goes to.
    pub fn back_route(&self) -> Option<&Route> {
        self.back.last().map(|e| &e.route)
    }

    /// The page Forward goes to.
    pub fn forward_route(&self) -> Option<&Route> {
        self.forward.last().map(|e| &e.route)
    }

    pub fn back_len(&self) -> usize {
        self.back.len()
    }

    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }

    /// How many entries still keep their page (at most one each way).
    pub fn kept(&self) -> usize {
        self.back
            .iter()
            .chain(&self.forward)
            .filter(|e| e.kept.is_some())
            .count()
    }

    pub fn clear(&mut self) {
        self.back.clear();
        self.forward.clear();
    }
}
