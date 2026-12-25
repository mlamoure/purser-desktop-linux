//! Transactions acts on its rows with the register's own row (finding T1): the row's menu
//! (Enter, ⋯, a right-click, the Menu key, Shift+F10), its sheets (edit, void, split, history,
//! Mark paid, Find transfer, Link transfer, accept), its questions and its writes all come from
//! a hosted account page (`AccountPage::hosted`) for the row's account, drawn over this list.
//! Changing a category is one pick in the row's category cell (finding T2); a recommendation's
//! decisions are buttons on the row. Nothing here opens the register to act.

use super::*;
use crate::kit::menu::At;
use crate::pages::account::{AccountPage, HostEvent};
use crate::register::rows::{Action, Decision};

impl SearchPage {
    /// The hosted account page for `t`'s account, made the first time it is needed.
    pub(super) fn host_for(
        &mut self,
        t: &Tx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<AccountPage>> {
        let (id, name, _) = self.account_of(t, cx)?;
        if let Some(h) = self.hosts.get(&id) {
            return Some(h.clone());
        }
        let host = self.make_host(id.clone(), name, window, cx);
        self.hosts.insert(id, host.clone());
        Some(host)
    }

    /// A hosted account page for account `id`, its events and its words wired to this list.
    fn make_host(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AccountPage> {
        let (state, focus) = (self.state.clone(), self.focus.clone());
        let host = cx.new(|cx| AccountPage::hosted(id.clone(), name, state, focus, window, cx));
        cx.subscribe_in(
            &host,
            window,
            |this, from, ev: &HostEvent, window, cx| match ev {
                HostEvent::Matched => {
                    for h in this.hosts.values().filter(|h| *h != from) {
                        h.update(cx, |h, cx| {
                            h.drop_offer();
                            cx.notify();
                        });
                    }
                }
                HostEvent::Changed(ids) => {
                    if let Some(c) = this.controls.as_mut() {
                        c.invalidate_review();
                    }
                    this.reread(ids, false, cx);
                }
                HostEvent::Added => {
                    let selected = this.selected;
                    this.run(this.query.clone(), cx);
                    this.resume = Some(selected);
                }
                HostEvent::PickCategory(id) => {
                    if let Some(ix) = this.paged.position(id) {
                        this.select(ix, cx);
                        this.open_picker(ix, window, cx);
                    }
                }
            },
        )
        .detach();
        // The host's result or error, said above the list.
        cx.observe(&host, |this, host, cx| {
            let (saved, error) = host.update(cx, |h, _| h.take_said());
            if let Some(e) = error {
                this.said = Some((true, e));
            } else if let Some(s) = saved {
                this.said = Some((false, s));
            }
            cx.notify();
        })
        .detach();
        host
    }

    /// The bank text a match made from this list offers its schedule.
    pub(super) fn offer_fields(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Entity<crate::pages::bank_text_offer::OfferField>> {
        self.hosts
            .values()
            .filter_map(|h| h.update(cx, |h, cx| h.offer_field(window, cx)))
            .collect()
    }

    /// Add transaction (`n`, the header's button): the register's form in the side sheet, with
    /// an Account field first; saving keeps this page, its filters and its scroll (finding T4).
    /// The account starts as the filter's account, else the first open one.
    pub(super) fn add_transaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const ADD: &str = "+add";
        let filtered = self
            .controls
            .as_ref()
            .map(|c| c.filters.get("account").to_string())
            .unwrap_or_default();
        let open: Vec<&Named> = self
            .accounts
            .iter()
            .filter(|a| !a.is_virtual && a.closed_at.is_none())
            .collect();
        let Some(account) = open
            .iter()
            .find(|a| !filtered.is_empty() && (a.id == filtered || a.path == filtered))
            .or_else(|| open.iter().find(|a| a.account_type == "checking"))
            .or_else(|| open.first())
            .map(|a| (a.id.clone(), a.name.clone()))
        else {
            self.said = Some((
                true,
                "There is no open account to add a transaction to.".into(),
            ));
            cx.notify();
            return;
        };
        let adder = match self.hosts.get(ADD) {
            Some(h) => h.clone(),
            None => {
                let h = self.make_host(account.0, account.1, window, cx);
                self.hosts.insert(ADD.into(), h.clone());
                h
            }
        };
        self.said = None;
        adder.update(cx, |h, cx| h.open_add_from_transactions(window, cx));
    }

    /// The accounts of the rows in view have their hosts ready, so a menu opens on an account
    /// already read.
    pub(super) fn ready_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls.is_none() {
            return;
        }
        let rows: Vec<Tx> = self
            .visible
            .clone()
            .filter_map(|ix| self.paged.get(ix).cloned())
            .collect();
        for t in rows {
            self.host_for(&t, window, cx);
        }
    }

    /// Where row `ix` was drawn last frame (window coordinates), from the list's scroll.
    fn row_bounds(&self, ix: usize) -> gpui::Bounds<gpui::Pixels> {
        let handle = self.scroll.0.borrow();
        let bounds = handle.base_handle.bounds();
        let offset = handle.base_handle.offset();
        let y = bounds.origin.y + offset.y + px(ROW_HEIGHT * ix as f32);
        gpui::Bounds::new(
            gpui::point(bounds.origin.x, y),
            gpui::size(bounds.size.width, px(ROW_HEIGHT)),
        )
    }

    /// The row's menu: under the row, or at the pointer (`at`).
    pub(super) fn open_menu(
        &mut self,
        ix: usize,
        at: Option<At>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.paged.get(ix).cloned() else {
            return;
        };
        self.select(ix, cx);
        self.said = None;
        let at = at.unwrap_or_else(|| At::Below(self.row_bounds(ix)));
        if let Some(host) = self.host_for(&t, window, cx) {
            host.update(cx, |h, cx| h.host_menu(t, at, window, cx));
        }
    }

    /// The host's view of row `ix` (its account read, the proposed matches): what it offers.
    pub(super) fn hosted_view(
        &self,
        ix: usize,
        cx: &App,
    ) -> Option<crate::register::rows::RowView> {
        let raw = self.paged.get(ix)?;
        let (id, _, _) = self.account_of(raw, cx)?;
        Some(self.hosts.get(&id)?.read(cx).row_view(raw))
    }

    /// `e`: Edit, where the row offers it.
    pub(super) fn edit_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((t, v)) = self.shown(self.selected, cx) else {
            return;
        };
        if !v.actions.contains(&Action::Edit) {
            return;
        }
        let Some(raw) = self.paged.get(self.selected).cloned() else {
            return;
        };
        let _ = t;
        if let Some(host) = self.host_for(&raw, window, cx) {
            host.update(cx, |h, cx| h.host_act(raw, Action::Edit, window, cx));
        }
    }

    /// A recommendation's decision on row `ix`.
    pub(super) fn decide(
        &mut self,
        ix: usize,
        d: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.paged.get(ix).cloned() else {
            return;
        };
        self.select(ix, cx);
        self.said = None;
        if let Some(host) = self.host_for(&t, window, cx) {
            host.update(cx, |h, cx| h.host_decide(t, d, window, cx));
        }
    }

    /// The category picker in row `ix`'s cell; a pick is written at once (finding T2).
    pub(super) fn open_picker(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.paged.get(ix).cloned() else {
            return;
        };
        let Some(host) = self.host_for(&t, window, cx) else {
            return;
        };
        let (offer, current, account) = {
            let h = host.read(cx);
            let current = crate::register::rows::category_value(&t);
            (h.picker_offer(&t), current, h.account_path())
        };
        let id = t.id.clone();
        let picker = crate::pages::editor::CategoryPicker::new(
            &self.categories,
            &self.accounts,
            &account,
            &current,
            offer,
            window,
            cx,
            move |this: &mut Self, value: String, window, cx| {
                this.picking = None;
                window.focus(&this.focus, cx);
                let Some(t) = this.paged.held().find(|t| t.id == id).cloned() else {
                    return;
                };
                if value.is_empty() || value == crate::register::rows::category_value(&t) {
                    cx.notify();
                    return;
                }
                if let Some(host) = this.host_for(&t, window, cx) {
                    host.update(cx, |h, cx| h.host_category(t, value, window, cx));
                }
                cx.notify();
            },
        );
        picker.focus(window, cx);
        self.said = None;
        self.picking = Some((t.id, picker));
        cx.notify();
    }

    /// The selected rows (or the focused one) as text, one a line, tab-separated in the
    /// columns' order: date, payee, category, amount, account (§17.4).
    pub(super) fn rows_text(&self, cx: &App) -> String {
        let rows: Vec<&Tx> = if self.actions.all.is_some() {
            (0..self.paged.len())
                .filter_map(|ix| self.paged.get(ix))
                .filter(|t| self.actions.has(&t.id))
                .collect()
        } else if self.actions.marked.is_empty() {
            self.paged.get(self.selected).into_iter().collect()
        } else {
            let ids = self.actions.marked.iter().map(|(id, _)| id.as_str());
            self.paged.rows_in_order(ids)
        };
        rows.into_iter()
            .map(|t| self.shown_row(t, cx))
            .map(|(t, v)| {
                let category = match &v.cell {
                    crate::register::rows::Cell::Split { label, .. } => label.clone(),
                    crate::register::rows::Cell::Fixed(tag) => tag.label.clone(),
                    _ => v.category_words(&self.names),
                };
                let account = t
                    .account_path
                    .as_deref()
                    .map(|p| self.names.name(p))
                    .unwrap_or_default();
                [
                    crate::bills::dates::format_date(Some(&t.date)),
                    v.name.clone(),
                    category,
                    v.amount.clone(),
                    account,
                ]
                .map(|c| c.replace(['\t', '\n'], " "))
                .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Ctrl+C: the rows' text on the clipboard.
    pub(super) fn copy_rows(&mut self, cx: &mut Context<Self>) {
        if self.paged.get(self.selected).is_none() {
            return;
        }
        if self.actions.all.is_some() && self.paged.held().count() < self.paged.len() {
            self.said = Some((true, crate::totals::NOT_COPIED.into()));
            cx.notify();
            return;
        }
        let text = self.rows_text(cx);
        let n = text.lines().count();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        report::event(cx, "rows_copied", serde_json::json!({"count": n}));
    }

    /// Shift+J / Shift+K and Shift-click: the selection grows from the focused row.
    pub(super) fn extend(&mut self, to: usize, cx: &mut Context<Self>) {
        let to = to.min(self.paged.len().saturating_sub(1));
        let (lo, hi) = (self.selected.min(to), self.selected.max(to));
        for ix in lo..=hi {
            self.mark(ix, true, cx);
        }
        self.selection_changed(cx);
        self.select(to, cx);
    }

    /// Put row `ix` in the selection (`on`) or take it out.
    pub(super) fn mark(&mut self, ix: usize, on: bool, cx: &App) {
        let Some((tx, view)) = self.shown(ix, cx) else {
            return;
        };
        if let Some(out) = &mut self.actions.all {
            out.retain(|id| *id != tx.id);
            if !on {
                out.push(tx.id);
            }
            return;
        }
        let at = self.actions.marked.iter().position(|(id, _)| *id == tx.id);
        match (at, on) {
            (None, true) => self.actions.marked.push((
                tx.id,
                format!(
                    "{} · {} · {}",
                    crate::kit::values::date(&tx.date),
                    view.name,
                    view.amount
                ),
            )),
            (Some(i), false) => {
                self.actions.marked.remove(i);
            }
            _ => {}
        }
    }

    /// The hosts' layers: what they open over the list.
    pub(super) fn host_layers(&self) -> Vec<AnyElement> {
        self.hosts
            .values()
            .map(|h| h.clone().into_any_element())
            .collect()
    }
}

impl SearchPage {
    /// Transactions' category cell, the register's (finding T1, T2): the picker while it is
    /// open; else the category as a quiet button that opens it (Uncategorized bordered), a
    /// split's main line with its card, or a fixed label explaining itself; under it, a
    /// recommendation's words and its decisions as buttons.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn category_cell(
        &self,
        ix: usize,
        tx: &Tx,
        v: &RowView,
        compact: bool,
        probe: crate::pages::register_row::Probe,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::kit::controls::{self, Kind};
        use crate::register::rows::Cell;
        let t = tokens(cx);
        let picking = self.picking.as_ref().filter(|(id, _)| *id == tx.id);
        let hosted = self.hosted_view(ix, cx);
        let offers = hosted.as_ref().unwrap_or(v);
        let first: AnyElement = match (&v.cell, picking) {
            (_, Some((_, picker))) => tag(
                format!("result-{ix}-category-picker"),
                picker.element(
                    format!("result-{ix}-category-picker"),
                    &format!("Category for {}", v.name),
                ),
            )
            .w_full()
            .into_any_element(),
            (Cell::Picker { uncategorized, .. }, None) => {
                let words = v.category_words(&self.names);
                let tip = SharedString::from(words.clone());
                let name = format!("result-{ix}-category");
                div()
                    .id(("result-category-button", ix))
                    .debug_selector(move || name.clone())
                    .min_w_0()
                    .max_w_full()
                    .overflow_hidden()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .child(
                        controls::button(
                            format!("result-{ix}-category"),
                            words.clone(),
                            if *uncategorized {
                                Kind::Standard
                            } else {
                                Kind::Quiet
                            },
                        )
                        .accessibility_label(format!("Category for {}: {words}", v.name))
                        .max_w_full()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.select(ix, cx);
                            this.open_picker(ix, w, cx);
                        })),
                    )
                    .into_any_element()
            }
            (Cell::Split { label, card, .. }, None) => {
                let base = div()
                    .id(("result-split", ix))
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(label.clone());
                match card {
                    Some(card) => {
                        let get: fn(&mut Self) -> &mut SplitCards = |p| &mut p.splits;
                        let keyboard = self.keyboard_split(window, cx);
                        let overlay = self.splits.overlay(
                            &tx.id,
                            keyboard.as_deref(),
                            card,
                            &self.currency_of(tx, cx),
                            get,
                            cx,
                        );
                        let track = ix == self.selected || self.splits.hovering(&tx.id);
                        self.splits
                            .trigger(&tx.id, base, track, get, cx)
                            .children(overlay)
                            .into_any_element()
                    }
                    None => base.into_any_element(),
                }
            }
            (Cell::Fixed(tag_), None) => crate::pages::register_row::explained(
                format!("result-{ix}-fixed"),
                tag_,
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(tag_.label.clone()),
                None,
                window,
                cx,
            ),
        };
        // A recommendation's words and its decisions (purser#1486), as the register's row.
        let second = (!offers.decisions.is_empty() || !offers.recommended.is_empty()).then(|| {
            let mut d = div().w_full().flex().items_center().gap_1().min_w_0();
            for r in &offers.recommended {
                // Its preview on hover and while the row holds the keyboard focus, as in the
                // register.
                let key = format!("{}#{}", tx.id, r.kind.key());
                let get: fn(&mut Self) -> &mut SplitCards = |p| &mut p.splits;
                let overlay = self.splits.preview_overlay(
                    &key,
                    self.keyboard_split(window, cx).as_deref(),
                    &r.preview,
                    &self.currency_of(tx, cx),
                    get,
                    cx,
                );
                let track = ix == self.selected || self.splits.hovering(&key);
                d = d.child(
                    self.splits
                        .trigger(
                            &key,
                            div()
                                .id(SharedString::from(format!(
                                    "result-{ix}-rec-{}",
                                    r.kind.key()
                                )))
                                .role(Role::Label)
                                .aria_label(format!("{}. {}", r.kind.label(), r.words))
                                .min_w_0()
                                .flex_shrink(crate::pages::register_row::CHIP_SHRINK)
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(hsla(t.accent))
                                .child(div().truncate().underline().child(r.kind.label())),
                            track,
                            get,
                            cx,
                        )
                        .children(overlay),
                );
            }
            let least = if compact {
                super::CATEGORY_MIN
            } else {
                crate::pages::register_row::category_width(false)
            };
            let glyphs = crate::pages::register_row::decisions_as_glyphs(
                &offers.decisions,
                least,
                window,
                cx,
            );
            for dec in offers.decisions.clone() {
                let bid = format!("result-{ix}-{}", dec.key());
                d = d.child(
                    crate::pages::register_row::decision_button(bid, dec, glyphs).on_click(
                        cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.decide(ix, dec, w, cx)
                        }),
                    ),
                );
            }
            d
        });
        div()
            .id(("result-category", ix))
            .debug_selector(move || format!("result-{ix}-category-cell"))
            .w(px(crate::pages::register_row::category_width(compact)))
            .min_w(px(super::CATEGORY_MIN))
            .flex_shrink(1.0)
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .items_start()
            .min_w_0()
            .overflow_hidden()
            .child(first)
            .children(second)
            .children(crate::pages::register_row::probe_el(
                probe, "category", None,
            ))
            .into_any_element()
    }
}
