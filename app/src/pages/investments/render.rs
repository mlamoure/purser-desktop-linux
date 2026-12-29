//! Investment page controls and cards. Only fields intended for the view are shown.
use super::*;
use crate::{
    pages::bills::widgets::note,
    ui::{self, PressExt as _},
};
use gpui::{Div, IntoElement, Render, Role, div, px};
use gpui_component::Disableable as _;
use gpui_component::Selectable as _;

pub(super) fn label(id: &str) -> String {
    match id {
        "us_stocks" => "US stocks".into(),
        "lot_count" => "Lots".into(),
        "lots_cost_basis" => "Lot basis".into(),
        "lots_value" => "Lot value".into(),
        "not_in_lot" => "Shares outside lots".into(),
        "market_value" => "Market value".into(),
        "gain_pct" => "Gain %".into(),
        "weight_pct" => "Weight %".into(),
        "vs_benchmark_points" => "vs. benchmark (points)".into(),
        "added" => "Money added".into(),
        "tax_treatment" => "Tax type".into(),
        "asset_class" => "Asset class".into(),
        _ => {
            let name = id.replace('_', " ");
            let mut chars = name.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        }
    }
}
pub(super) fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub(super) fn amount(v: &Value, currency: &str) -> String {
    let Some(s) = v.as_str() else {
        return "—".into();
    };
    if currency.is_empty() {
        // Do not round share counts or price quotes to cents. Trim only
        // decimal padding, leaving all significant digits intact.
        return if s.contains('.') && crate::money::Amount::parse(s).is_some() {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s.to_owned()
        };
    }
    crate::money::Amount::parse(s)
        .map(|v| v.display_in(currency))
        .unwrap_or_else(|| s.to_string())
}

pub(super) fn quote(v: &Value, currency: &str) -> String {
    let compact = amount(v, "");
    if compact
        .split_once('.')
        .is_some_and(|(_, fraction)| fraction.len() > 2)
    {
        return format!("{compact} {currency}").trim_end().to_owned();
    }
    amount(v, currency)
}

pub(super) fn rate(v: &Value) -> String {
    if let Some(s) = v["value"].as_str() {
        format!(
            "{s}%{}",
            if v["basis"] == "yearly" {
                " a year"
            } else {
                ""
            }
        )
    } else if let Some(reason) = v["reason"].as_str() {
        label(reason)
    } else {
        "Unavailable".into()
    }
}

pub(super) fn summary(v: &Value, keys: &str, currency: &str, cx: &App) -> Div {
    let mut d = bar();
    for key in keys.split_whitespace() {
        let val = match key {
            "period_gain" => &v["performance"]["gain"],
            "added" | "paid_out" | "return" | "vs_benchmark_points"
                if v["performance"].is_object() =>
            {
                &v["performance"][key]
            }
            _ => &v[key],
        };
        let amount = match val {
            Value::String(s)
                if matches!(
                    key,
                    "total"
                        | "gain"
                        | "money_added"
                        | "joined"
                        | "market_gain"
                        | "income"
                        | "fees"
                        | "start_value"
                        | "end_value"
                        | "value"
                        | "drift_value"
                        | "lots_value"
                        | "lots_cost_basis"
                        | "proceeds"
                        | "remaining_basis"
                        | "dividends"
                        | "interest"
                        | "unknown_term_gain"
                        | "difference_value"
                        | "money_in"
                        | "money_out"
                        | "cash"
                        | "market_value"
                        | "added"
                        | "paid_out"
                        | "period_gain"
                        | "cost_basis"
                        | "unrealized_gain"
                        | "long_term_gain"
                        | "short_term_gain"
                        | "realized_gain"
                        | "wash_sale_adjustment"
                ) =>
            {
                crate::money::Amount::parse(s)
                    .map(|m| m.display_in(currency))
                    .unwrap_or_else(|| s.clone())
            }
            Value::String(s)
                if matches!(
                    key,
                    "gain_pct" | "weight_pct" | "share" | "target_share" | "share_of_class"
                ) =>
            {
                format!("{s}%")
            }
            Value::String(_) if key == "price" => quote(val, currency),
            Value::String(s) if matches!(key, "reason" | "key" | "source" | "tax_treatment") => {
                label(s)
            }
            Value::String(_)
                if matches!(
                    key,
                    "quantity" | "not_in_lot" | "units" | "weight" | "remaining" | "shares"
                ) =>
            {
                amount(val, "")
            }
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(true) => "Yes".into(),
            Value::Null
                if matches!(
                    key,
                    "price"
                        | "market_value"
                        | "gain"
                        | "cost_basis"
                        | "unrealized_gain"
                        | "short_term_gain"
                        | "long_term_gain"
                        | "period_gain"
                        | "vs_benchmark_points"
                ) =>
            {
                "Unavailable".into()
            }
            Value::Object(_) if val.get("value").is_some() => rate(val),
            _ => continue,
        };
        d = d.child(
            div()
                .flex()
                .flex_col()
                .min_w(px(92.))
                .child(note(label(key), cx))
                .child(amount),
        );
    }
    d
}
pub(super) fn bar() -> Div {
    div().flex().items_center().flex_wrap().gap_3()
}
pub(super) fn stack() -> Div {
    div().flex().flex_col().gap_2().flex_shrink_0()
}
pub(super) fn card(title: impl Into<String>, cx: &App) -> Div {
    ui::surface(cx).child(
        div()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(title.into()),
    )
}
pub(super) struct Actions<'a, 'b> {
    pub(super) n: usize,
    pub(super) cx: &'a Context<'b, InvestmentsPage>,
    pub(super) busy: bool,
}
impl Actions<'_, '_> {
    /// A push button: a screen reader hears it as a button (X17).
    pub(super) fn button(
        &mut self,
        name: impl Into<String>,
        f: impl Fn(&mut InvestmentsPage, &mut Window, &mut Context<InvestmentsPage>) + 'static,
    ) -> gpui_component::button::Button {
        self.n += 1;
        ui::button(format!("investment-action-{}", self.n), name.into())
            .disabled(self.busy)
            .on_press(ui::pressed(self.cx, move |this, window, cx| {
                if this.busy {
                    return;
                }
                f(this, window, cx);
                cx.notify();
            }))
    }
    /// One of a few choices, or a setting that is on or off: drawn chosen and heard as pressed.
    pub(super) fn toggle(
        &mut self,
        name: impl Into<String>,
        on: bool,
        f: impl Fn(&mut InvestmentsPage, &mut Window, &mut Context<InvestmentsPage>) + 'static,
    ) -> gpui_component::button::Button {
        self.button(name, f).selected(on).toggled(on)
    }
    pub(super) fn edit(
        &mut self,
        name: impl Into<String>,
        form: Form,
    ) -> gpui_component::button::Button {
        self.button(name, move |p, w, c| p.edit(form.clone(), w, c))
    }
}

impl InvestmentsPage {
    /// Realized gains' year (Tax, Performance and Allocation draw their own toolbars).
    fn header(&self, a: &mut Actions) -> Div {
        let mut header = stack().gap_1();
        if self.view.tab == Tab::Realized {
            header = header.child(bar().child(a.edit("Choose year…", Form::Year)));
        }
        if self.view.tab == Tab::Unsold {
            header =
                header.child(
                    bar().child(a.toggle("Show lots", self.view.lots, |p, _, cx| {
                        p.view.lots = !p.view.lots;
                        p.change(cx)
                    })),
                );
        }
        header
    }

    fn content(&self, d: &Value, a: &mut Actions) -> Div {
        let mut items = Vec::new();
        // The other views are drawn by the holdings view, the holding page and `analysis_body`.
        if self.view.tab == Tab::Realized {
            self.realized_items(d, a, &mut items);
        }
        if items.is_empty() {
            return stack().child(format!(
                "No {} for this selection.",
                self.view.tab.label().to_lowercase()
            ));
        }
        let mut nav = bar();
        const SIZE: usize = 40;
        let pages = items.len().div_ceil(SIZE);
        let page = self.page.min(pages - 1);
        if page > 0 {
            nav = nav.child(a.button("Previous", move |p, _, _| p.page = page - 1))
        } else if !self.view.cursor.is_empty() {
            nav = nav.child(a.button("Previous results", |p, _, cx| {
                p.view.cursor.pop();
                p.load(cx)
            }))
        }
        if pages > 1 {
            nav = nav.child(format!("Page {} of {pages}", page + 1))
        }
        if page + 1 < pages {
            nav = nav.child(a.button("Next", move |p, _, _| p.page = page + 1))
        } else if let Some(cursor) = d["next_cursor"].as_str() {
            let next = cursor.to_owned();
            nav = nav.child(a.button("Next results", move |p, _, cx| {
                p.view.cursor.push(next.clone());
                p.load(cx)
            }))
        }
        stack()
            .when(
                pages > 1 || !self.view.cursor.is_empty() || d["next_cursor"].is_string(),
                |d| d.child(nav),
            )
            .children(items.into_iter().skip(page * SIZE).take(SIZE))
    }
}

impl InvestmentsPage {
    /// The page header (§17.4 "Getting around") and, but on a holding, the page's tabs.
    fn page_header(&mut self, cx: &mut Context<Self>) -> Div {
        use crate::kit::controls::{self, Kind};
        // Inside a brokerage account's page: its header, chart and tabs say where this is.
        if self.embedded {
            return div();
        }
        use crate::kit::menu::Item;
        use crate::kit::page_header::PageHeader;
        use menus::Entry;
        let header = match self.route.clone() {
            Route::Holding { .. } => self.holding_header(cx),
            Route::AccountHoldings { account_id } => {
                let acct = self
                    .data
                    .as_ref()
                    .and_then(|d| {
                        rows(&d["accounts"])
                            .iter()
                            .find(|a| a["account_id"] == account_id.as_str())
                            .cloned()
                    })
                    .unwrap_or(Value::Null);
                let name = if acct.is_object() {
                    text(&acct, "name").to_string()
                } else {
                    self.account_name(cx)
                };
                let mut header = PageHeader::new(name).crumb("Investments", Route::Investments);
                if acct.is_object() {
                    header = header
                        .fact(words::kind(text(&acct, "investment_kind")))
                        .fact(words::tax(text(&acct, "tax_treatment")))
                        .fact(if acct["source"] == "manual" {
                            "Holdings entered in Purser".to_string()
                        } else {
                            acct["feed_provider"]
                                .as_str()
                                .map(|p| {
                                    format!("Holdings from {}", crate::accounts::provider_name(p))
                                })
                                .unwrap_or_default()
                        });
                }
                let items = self.page_menu().1;
                header.menu(
                    self.places.track(
                        "investment-more",
                        controls::button("investment-more", "⋯", Kind::Quiet)
                            .accessibility_label("More actions")
                            .on_press(ui::pressed(cx, move |p, w, cx| {
                                let at = p.below("investment-more", w);
                                p.open_menu(
                                    items.clone(),
                                    at,
                                    "page-menu",
                                    "More actions".into(),
                                    w,
                                    cx,
                                )
                            })),
                    ),
                )
            }
            _ => {
                // The scope: all accounts or one account group (the web's scope menu).
                let groups: Vec<String> = self
                    .data
                    .as_ref()
                    .map(|d| {
                        rows(&d["groups"])
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut items = vec![Item::new(Entry::Scope(""), "scope-all", "All accounts")];
                for (key, name) in [
                    ("brokerage", "Brokerage accounts"),
                    ("retirement", "Retirement accounts"),
                    ("other", "Other accounts"),
                ] {
                    if groups.is_empty() || groups.iter().any(|g| g == key) {
                        items.push(Item::new(Entry::Scope(key), format!("scope-{key}"), name));
                    }
                }
                let scope = if self.view.group.is_empty() {
                    "All accounts".to_string()
                } else {
                    format!("{} accounts", words::group(&self.view.group))
                };
                let more = self.page_menu().1;
                PageHeader::new("Investments").menu(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.places.track(
                                "investment-scope",
                                controls::button(
                                    "investment-scope",
                                    format!("{scope} ▾"),
                                    Kind::Standard,
                                )
                                .accessibility_label(format!("Scope: {scope}"))
                                .on_press(ui::pressed(
                                    cx,
                                    move |p, w, cx| {
                                        let at = p.below("investment-scope", w);
                                        p.open_menu(
                                            items.clone(),
                                            at,
                                            "scope-menu",
                                            "Scope".into(),
                                            w,
                                            cx,
                                        )
                                    },
                                )),
                            ),
                        )
                        .child(
                            self.places.track(
                                "investment-more",
                                controls::button("investment-more", "⋯", Kind::Quiet)
                                    .accessibility_label("More actions")
                                    .on_press(ui::pressed(cx, move |p, w, cx| {
                                        let at = p.below("investment-more", w);
                                        p.open_menu(
                                            more.clone(),
                                            at,
                                            "page-menu",
                                            "More actions".into(),
                                            w,
                                            cx,
                                        )
                                    })),
                            ),
                        ),
                )
            }
        };
        let mut out = div().flex().flex_col().gap_2().child(header);
        if !matches!(self.route, Route::Holding { .. }) {
            let mut options = vec![
                (Tab::Holdings, Tab::Holdings.label()),
                (Tab::Performance, Tab::Performance.label()),
                (Tab::Allocation, Tab::Allocation.label()),
                (Tab::Tax, Tab::Tax.label()),
            ];
            if account(&self.route).is_some() {
                options.extend([
                    (Tab::Positions, Tab::Positions.label()),
                    (Tab::Vesting, Tab::Vesting.label()),
                    (Tab::Realized, Tab::Realized.label()),
                ]);
            }
            let section = match self.view.tab {
                Tab::Sales | Tab::Unsold | Tab::Losses => Tab::Tax,
                Tab::History => Tab::Allocation,
                tab => tab,
            };
            out = out.child(crate::kit::controls::tabs(
                "investment-tabs",
                &options,
                section,
                crate::kit::controls::chosen(cx, |p: &mut Self, tab: Tab, _, cx| {
                    p.view.tab = tab;
                    p.change(cx)
                }),
            ));
        }
        out
    }

    /// `words` while the page's own read is awaited; nothing once it failed (its notice says so).
    pub(super) fn loading(&self, words: &'static str, cx: &App) -> Option<Div> {
        self.error
            .is_none()
            .then(|| crate::pages::bills::widgets::note(words, cx))
    }

    /// The result of the last action, or why it failed, where the person is looking.
    fn notices(&self) -> Vec<gpui::AnyElement> {
        use crate::kit::notice::Notice;
        let mut out = vec![];
        if let Some(message) = &self.error {
            out.push(Notice::error("investment-error", message.clone()).into_any_element());
        }
        if let Some(message) = &self.notice {
            out.push(Notice::success("investment-notice", message.clone()).into_any_element());
        }
        out
    }

    /// The holdings view, the holding page and the account's positions and vesting.
    fn render_mine(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::commands::{AddItem, OpenMenu, Search};
        self.sync_sheet(window, cx);
        self.sync_import(window, cx);
        let header = self.page_header(cx);
        let notices = self.notices();
        // The analysis views' forms not yet in the sheet, and the sale estimate.
        let legacy = {
            let mut a = Actions {
                n: 1000,
                cx,
                busy: self.busy,
            };
            let form = self
                .editor
                .as_ref()
                .filter(|e| {
                    !matches!(
                        e.form,
                        Form::Position(_) | Form::Price(_) | Form::Plan(_) | Form::Columns
                    )
                })
                .map(|e| self.form(e, &mut a));
            form.into_iter().collect::<Vec<_>>()
        };
        let body = match (&self.route, self.view.tab) {
            (Route::Holding { .. }, _) => self.holding_view(window, cx),
            (_, Tab::Positions) => self.account_positions(window, cx),
            (_, Tab::Vesting) => self.vesting_section("", window, cx),
            _ => self.holdings_view(window, cx),
        };
        let stale = self.stale;
        let scroll = div()
            .id("investment-scroll")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .p_4()
            .when(self.embedded, |d| d.p_0().pt_2())
            .child(header)
            .children(notices)
            .children(legacy)
            .child(body.when(stale, |d| d.opacity(0.6)));
        let mut root = div()
            .id("investment-page")
            .role(Role::Region)
            .aria_label(self.route.title())
            .track_focus(&self.focus)
            .key_context("Investments")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .min_h_0()
            .on_action(cx.listener(|p, _: &Search, w, cx| {
                if !matches!(p.route, Route::Holding { .. }) {
                    let f = p.find.focus_handle(cx);
                    w.focus(&f, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &AddItem, w, cx| {
                if p.entered_in_purser() {
                    p.choose(menus::Entry::AddPosition, w, cx)
                }
            }))
            .on_action(cx.listener(|p, _: &crate::commands::WhatIfSell, w, cx| {
                p.palette_command(crate::commands::CommandId::WhatIfSell, w, cx);
            }))
            // The page's own menu (its ⋯), when no row has the focus.
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| {
                let (key, items) = p.page_menu();
                let at = p.below(key, w);
                p.open_menu(items, at, "page-menu", "More actions".into(), w, cx)
            }))
            .child(scroll);
        if let Some(sheet) = self.sheet(window, cx) {
            root = root.child(sheet);
        }
        // What if I sell and Classify, opened from a row's menu (`sell.rs`, `allocation.rs`).
        if let Some(sheet) = self.analysis_sheet(window, cx) {
            root = root.child(sheet);
        }
        if let Some(sheet) = self.import_sheet(window, cx) {
            root = root.child(sheet);
        }
        if let Some(sheet) = self.lot_sheet(cx) {
            root = root.child(sheet);
        }
        if let Some(q) = &self.confirm {
            root = root.child(
                crate::kit::dialog::Confirm::new("investment-confirm", q.words.clone())
                    .action(q.action, q.destructive)
                    .cancel_focus(&self.confirm_focus)
                    .on_answer(cx, |p: &mut Self, yes, w, cx| p.answered(yes, w, cx))
                    .render(cx),
            );
        }
        if let Some(menu) = &self.menu {
            root = root.child(menu.render(
                window,
                cx,
                |p: &mut Self, entry, w, cx| p.choose(entry, w, cx),
                |p: &mut Self, w, cx| p.close_menu(w, cx),
                |p: &mut Self| p.menu.as_mut(),
            ));
        }
        root.into_any_element()
    }

    /// The account's Positions tab (the web's `PositionsPanel`).
    fn account_positions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use crate::kit::controls::{self, Kind};
        let list: Vec<Value> = self
            .reads
            .get(data::Read::Positions)
            .map(|v| rows(v).to_vec())
            .unwrap_or_default();
        let mut out = div().flex().flex_col().gap_3();
        if self.entered_in_purser() {
            out = out.child(div().flex().child(ui::tagged(
                "add-position",
                controls::button("add-position", "Add position…", Kind::Standard).on_press(
                    ui::pressed(cx, |p, w, cx| p.choose(menus::Entry::AddPosition, w, cx)),
                ),
            )));
        }
        if self.reads.get(data::Read::Positions).is_none() {
            return out.child(note(
                if self.reads.failed(data::Read::Positions).is_some() {
                    "Could not load the positions."
                } else {
                    "Loading the positions…"
                },
                cx,
            ));
        }
        out.child(self.positions_table(&list, "account-positions", window, cx)).child(note(
            "Each position is valued at the newest close for its symbol: a price you record, the daily provider fetch (Settings, Market data), or a price implied by a feed snapshot of the same symbol. A position with no price yet adds nothing to the balance, and neither does one whose value at its close is too large to store: check its share count.",
            cx,
        ).text_xs())
    }
}

impl InvestmentsPage {
    /// How wide the page's content was last drawn, in rem; before its first frame, the
    /// window's width less the sidebar's.
    pub(super) fn page_width(&self, window: &Window) -> f32 {
        let drawn = self.scroll.bounds().size.width / window.rem_size();
        if drawn > 0. {
            drawn
        } else {
            window.viewport_size().width / window.rem_size() - 20.
        }
    }

    /// The page's ⋯ menu: where it is drawn, and its items.
    pub(super) fn page_menu(&self) -> (&'static str, Vec<crate::kit::menu::Item<menus::Entry>>) {
        use crate::kit::menu::Item;
        use menus::Entry;
        match &self.route {
            Route::Holding { .. } => ("holding-more", self.holding_menu_items()),
            Route::AccountHoldings { .. } => (
                "investment-more",
                vec![
                    Item::new(Entry::ImportLots, "import", "Import lots…"),
                    Item::new(Entry::Refresh, "refresh", "Refresh"),
                ],
            ),
            _ => (
                "investment-more",
                vec![Item::new(Entry::Refresh, "refresh", "Refresh")],
            ),
        }
    }

    /// The holding the agent is asked about on its page (`holdingAnchor`, with no columns).
    pub(super) fn holding_anchor(&self, sym: &str) -> Option<Anchor> {
        use crate::agent::api::ApiAnchor;
        let id = account(&self.route)?;
        let label = format!(
            "Holding · {sym} in {}",
            text(&self.holding_account(), "name")
        );
        let mut fields = serde_json::Map::new();
        fields.insert("symbol".into(), json!(sym));
        fields.insert("account_id".into(), json!(id));
        Some(Anchor {
            label: label.clone(),
            api: ApiAnchor::Holding {
                label: Some(label),
                fields,
            },
        })
    }

    /// A row of the holdings table as the agent's anchor: a holding with what the table shows
    /// (its scope, columns, period and benchmark, as of), a lot, an account.
    pub(super) fn line_anchor(&self, line: &holdings::Line) -> Option<Anchor> {
        use crate::agent::api::ApiAnchor;
        use holdings::LineKind;
        let mut fields = serde_json::Map::new();
        let label = match line.kind {
            LineKind::Holding | LineKind::Part => {
                fields.insert("symbol".into(), json!(line.symbol));
                let label = if line.account.is_object() {
                    fields.insert("account_id".into(), json!(line.account_id()));
                    format!(
                        "Holding · {} in {}",
                        line.symbol,
                        text(&line.account, "name")
                    )
                } else {
                    if !self.view.group.is_empty() {
                        fields.insert("group".into(), json!(self.view.group));
                    } else if !line.section.is_empty() {
                        fields.insert("tax_treatment".into(), json!(line.section));
                    }
                    let n = rows(&line.row["account_ids"]).len() as i64;
                    format!(
                        "Holding · {} across {}",
                        line.symbol,
                        crate::kit::values::plural(n, "account", "accounts")
                    )
                };
                if !self.view.group.is_empty() && line.account.is_object() {
                    fields.insert("group".into(), json!(self.view.group));
                }
                let columns = match self.active_columns.as_str() {
                    "Simple" => "simple",
                    "Performance" => "performance",
                    "Tax" => "tax",
                    _ => "custom",
                };
                fields.insert("columns".into(), json!(columns));
                if self.columns().iter().any(|k| model::period_column(k)) {
                    fields.insert("period".into(), json!(self.view.period));
                    if let Some(b) = self
                        .view
                        .benchmark
                        .split(',')
                        .next()
                        .map(str::trim)
                        .filter(|b| !b.is_empty())
                    {
                        fields.insert("benchmark".into(), json!([b]));
                    }
                }
                if !self.view.end.is_empty() {
                    fields.insert("as_of".into(), json!(self.view.end));
                }
                label
            }
            LineKind::Lot | LineKind::NotInLot => {
                fields.insert("account_id".into(), json!(line.account_id()));
                fields.insert("symbol".into(), json!(line.symbol));
                let label = if line.kind == LineKind::Lot {
                    fields.insert("lot_id".into(), json!(text(&line.row, "id")));
                    format!(
                        "Lot · {} · {}",
                        line.symbol,
                        crate::kit::values::date(text(&line.row, "acquired_on"))
                    )
                } else {
                    format!("{} not in a lot", line.symbol)
                };
                return Some(Anchor {
                    label: label.clone(),
                    api: ApiAnchor::Lot {
                        label: Some(label),
                        fields,
                    },
                });
            }
            LineKind::Account => {
                let label = format!("Account · {}", text(&line.row, "name"));
                return Some(Anchor {
                    label: label.clone(),
                    api: ApiAnchor::Account {
                        account_id: line.account_id().to_string(),
                        field: None,
                        label: Some(label),
                    },
                });
            }
            _ => return None,
        };
        Some(Anchor {
            label: label.clone(),
            api: ApiAnchor::Holding {
                label: Some(label),
                fields,
            },
        })
    }

    /// The focused item, the anchor for Ask and Have it change (§6): the focused row of a
    /// table, else on a holding page the holding.
    pub(super) fn focused_anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if self.table_focus.contains_focused(window, cx) {
            let lines = self.lines(cx);
            return lines
                .get(self.table.focused)
                .and_then(|l| self.line_anchor(l));
        }
        if let Some(lot) = &self.holding.lot_open
            && self.sheet_focus.contains_focused(window, cx)
        {
            let row = self
                .reads
                .get(data::Read::Lot)
                .cloned()
                .unwrap_or_else(|| json!({"id": lot}));
            return self.lot_anchor(
                Some(&row),
                format!("Lot · {}", symbol(&self.route).unwrap_or_default()),
            );
        }
        if self.lots_focus.contains_focused(window, cx) {
            let lots = self
                .reads
                .get(data::Read::Lots)
                .map(|p| rows(&p["lots"]).to_vec())
                .unwrap_or_default();
            if let Some(lot) = lots.get(self.holding.lot_row) {
                let label = format!(
                    "Lot · {} · {}",
                    symbol(&self.route).unwrap_or_default(),
                    crate::kit::values::date(text(lot, "acquired_on"))
                );
                return self.lot_anchor(Some(lot), label);
            }
        }
        symbol(&self.route).and_then(|s| self.holding_anchor(s))
    }

    /// The focused row as text (Ctrl+C, Copy).
    pub(super) fn focused_text(&self, window: &Window, cx: &App) -> Option<String> {
        if self.lots_focus.contains_focused(window, cx) {
            let lots = self
                .reads
                .get(data::Read::Lots)
                .map(|p| rows(&p["lots"]).to_vec())
                .unwrap_or_default();
            return lots.get(self.holding.lot_row).map(|l| self.lot_text(l, cx));
        }
        let lines = self.lines(cx);
        lines.get(self.table.focused).map(|l| self.line_text(l, cx))
    }
}

impl Render for InvestmentsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let signed_out = {
            let state = self.state.read(cx);
            state.api.is_none() && !state.config.synthetic
        };
        if signed_out {
            return div()
                .id("investment-page")
                .track_focus(&self.focus)
                .p_4()
                .child(note("Sign in to view investments.", cx))
                .into_any_element();
        }
        if matches!(self.route, Route::Holding { .. })
            || matches!(self.view.tab, Tab::Holdings | Tab::Positions | Tab::Vesting)
        {
            return self.render_mine(window, cx);
        }
        // The analysis views (Performance, Allocation, Tax, Realized gains). Tax, Performance and
        // Allocation build their body here: their tables need the window.
        let header = self.page_header(cx);
        let analysis = self.analysis_body(window, cx);
        let sheet = self.analysis_sheet(window, cx);
        let short = window.viewport_size().height < px(760.);
        let notices = self.notices();
        let mut a = Actions {
            n: 0,
            cx,
            busy: self.busy,
        };
        let mut page = div()
            .id("investment-page")
            .role(Role::Region)
            .aria_label("Investments")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .flex_1()
            // A definite height, so the page scrolls rather than grows.
            .size_full()
            .min_h_0()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p_4()
            .gap_3()
            .when(short, |d| d.py_2().gap_1())
            .when(self.embedded, |d| d.p_0().pt_2())
            .on_action(a.cx.listener(|p, _: &crate::commands::WhatIfSell, w, cx| {
                p.palette_command(crate::commands::CommandId::WhatIfSell, w, cx);
            }))
            .on_action(a.cx.listener(|p, _: &crate::commands::SetTarget, w, cx| {
                // Elsewhere the shell says where it works.
                if !p.palette_command(crate::commands::CommandId::SetTarget, w, cx) {
                    cx.propagate();
                }
            }))
            .on_action(a.cx.listener(|p, _: &crate::commands::ExportSales, w, cx| {
                if !p.palette_command(crate::commands::CommandId::ExportSales, w, cx) {
                    cx.propagate();
                }
            }))
            .child(header)
            .child(self.header(&mut a))
            .children(notices);
        if self.busy {
            page = page.child(note("Working…", a.cx));
        }
        if let Some(editor) = &self.editor {
            page = page.child(self.form(editor, &mut a))
        }
        if analysis.is_none() {
            page = page.children(self.plot.clone());
        }
        if let Some(body) = analysis {
            page = page.child(body)
        } else if let Some(d) = &self.data {
            page = page.child(self.content(d, &mut a))
        } else if self.error.is_none() {
            page = page.child(note("Loading investments…", a.cx));
        }
        if let Some(sheet) = sheet {
            // The sheet lies over the page's right side; the page keeps its width (L97).
            return div()
                .relative()
                .flex()
                .size_full()
                .min_h_0()
                .child(page.min_w_0())
                .child(sheet)
                .into_any_element();
        }
        page.into_any_element()
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn reports_keep_unknown_and_annual_rates_distinct_from_zero() {
        assert_eq!(amount(&Value::Null, "USD"), "—");
        assert_eq!(amount(&json!("40.00000000"), ""), "40");
        assert_eq!(quote(&json!("232.000000"), "USD"), "$232.00");
        assert_eq!(quote(&json!("0.00001230"), "CAD"), "0.0000123 CAD");
        assert_eq!(amount(&json!("0.00010000"), ""), "0.0001");
        assert_eq!(amount(&json!("0.0000"), "USD"), "$0.00");
        assert_eq!(rate(&json!({"value":"0","basis":"whole_period"})), "0%");
        assert_eq!(
            rate(&json!({"value":"2.47","basis":"yearly"})),
            "2.47% a year"
        );
        assert_eq!(
            rate(&json!({"value":null,"reason":"no_provider"})),
            "No provider"
        );
        assert_eq!(rate(&Value::Null), "Unavailable");
    }
}
