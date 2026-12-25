//! The forms in the side sheet (DESIGN.md §17.4 "Forms"): the position forms as the web's
//! (`pages/Positions.tsx`), Record price, a plan's name and a column set; the positions table;
//! and, for the analysis views' forms not yet in the sheet, their card.
use super::render::*;
use super::*;
use crate::kit::date_field::DateField;
use crate::kit::field::{Choice, Field as FieldBox, Opt, tag};
use crate::kit::sheet::Sheet;
use crate::kit::table::{Column, Row, Table};
use crate::kit::values as v;
use crate::pages::bills::widgets::{field, note, text_input};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px, rems,
};
use gpui_component::checkbox::Checkbox;
use positions::{Action, Change, Kind};
use std::collections::BTreeMap;

/// The forms the sheet draws.
fn in_sheet(form: &Form) -> bool {
    matches!(
        form,
        Form::Position(_) | Form::Price(_) | Form::Plan(_) | Form::Columns
    )
}

impl InvestmentsPage {
    /// Open a sheet form with its fields; false for a form drawn elsewhere.
    pub(super) fn open_form(
        &mut self,
        form: Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(form, Form::Import) {
            self.open_import(window, cx);
            return true;
        }
        if !in_sheet(&form) {
            return false;
        }
        let today = self.today.clone();
        let mut fields = BTreeMap::new();
        let mut dates = BTreeMap::new();
        let mut choices = BTreeMap::new();
        let mut checks = std::collections::BTreeSet::new();
        let text = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(value, window, cx);
                input
            })
        };
        let date =
            |value: String, label: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                let today = today.clone();
                let field = cx.new(|cx| {
                    // An optional date left empty says so, rather than show an example that
                    // reads as a value.
                    let empty = value.is_empty();
                    let mut d = DateField::new(label, Some(value), &today, window, cx);
                    if empty {
                        d.placeholder("Not set", window, cx);
                    }
                    if !today.is_empty() {
                        d.bounds(None, Some(today.clone()), window, cx);
                    }
                    d
                });
                // A buy's trade date decides which captured lots it can be.
                cx.subscribe(
                    &field,
                    |_, _, _: &crate::kit::date_field::DateFieldEvent, cx| cx.notify(),
                )
                .detach();
                field
            };
        match &form {
            Form::Position(change) => {
                for f in change.fields() {
                    let value = change.default(f.key, &today);
                    match f.kind {
                        Kind::Text | Kind::Number => {
                            let input = text(value, window, cx);
                            cx.subscribe(
                                &input,
                                |_, _, _: &gpui_component::input::InputEvent, cx| cx.notify(),
                            )
                            .detach();
                            fields.insert(f.key, input);
                        }
                        Kind::Date => {
                            dates.insert(f.key, date(value, f.label, window, cx));
                        }
                        Kind::Choice(options) => {
                            choices.insert(
                                f.key,
                                Choice::new(
                                    Opt::list(options),
                                    &value,
                                    false,
                                    window,
                                    cx,
                                    |_, _, _, cx| cx.notify(),
                                ),
                            );
                        }
                        // Off until the person ticks it, as the web's "Paid with cash in this
                        // account"; a sale's proceeds start ticked.
                        Kind::Check => {
                            if value == "yes" {
                                checks.insert(f.key);
                            }
                        }
                    }
                }
                if change.action == Action::Buy && change.tracked {
                    self.buy_candidates(&change.id, cx);
                }
            }
            Form::Price(_) => {
                fields.insert("close", text(String::new(), window, cx));
                dates.insert("date", date(today.clone(), "Date", window, cx));
            }
            Form::Plan(path) => {
                let read = if path.starts_with("/awards/") {
                    self.reads.get(data::Read::Awards).and_then(|v| {
                        v["awards"].as_array()?.iter().find(|a| {
                            a["id"]
                                .as_str()
                                .is_some_and(|id| path.ends_with(&segment(id)))
                        })
                    })
                } else {
                    self.reads.get(data::Read::Lot)
                };
                let plan = read
                    .and_then(|v| v["plan"].as_str())
                    .unwrap_or_default()
                    .to_string();
                fields.insert("plan", text(plan, window, cx));
            }
            Form::Columns => {
                let name = if model::PRESETS.contains(&self.active_columns.as_str()) {
                    String::new()
                } else {
                    self.active_columns.clone()
                };
                fields.insert("name", text(name, window, cx));
            }
            _ => {}
        }
        // Focus starts in the first field without a default (§17.4 "Forms").
        let first = match &form {
            Form::Position(change) => change
                .fields()
                .iter()
                .find(|f| {
                    matches!(f.kind, Kind::Text | Kind::Number)
                        && (change.default(f.key, &today).is_empty()
                            || change.action == positions::Action::Rename)
                })
                .map(|f| f.key),
            Form::Price(_) => Some("close"),
            Form::Plan(_) => Some("plan"),
            Form::Columns => Some("name"),
            _ => None,
        };
        match first.and_then(|k| fields.get(k)) {
            Some(input) => window.focus(&input.focus_handle(cx), cx),
            None => window.focus(&self.sheet_focus, cx),
        }
        self.editor = Some(Editor {
            candidates: Value::Null,
            form,
            inputs: vec![],
            columns: self.column_sets[&self.active_columns].clone(),
            fields,
            dates,
            choices,
            checks,
            link_lot: None,
            lot_choice: None,
            error: None,
        });
        cx.notify();
        true
    }

    /// The values typed into the sheet, by key (a date as `YYYY-MM-DD`, a check as "yes").
    fn sheet_values(
        &self,
        editor: &Editor,
        cx: &App,
    ) -> Result<BTreeMap<&'static str, String>, String> {
        let mut values = BTreeMap::new();
        for (k, input) in &editor.fields {
            values.insert(*k, input.read(cx).value().trim().to_string());
        }
        for (k, d) in &editor.dates {
            values.insert(*k, d.read(cx).current(cx)?.unwrap_or_default());
        }
        for (k, c) in &editor.choices {
            values.insert(*k, c.value(cx).unwrap_or_default());
        }
        for k in &editor.checks {
            values.insert(*k, "yes".into());
        }
        if let Some(lot) = &editor.link_lot {
            values.insert("link_lot", lot.clone());
        }
        Ok(values)
    }

    /// The captured lots a buy on `day` can be (the web's `linkable`).
    fn buy_lots<'a>(&self, editor: &'a Editor, day: &str) -> Vec<&'a Value> {
        rows(&editor.candidates["lots"])
            .iter()
            .filter(|l| positions::linkable(l, day))
            .collect()
    }

    /// Save a sheet form; `None` for a form that is not the sheet's.
    pub(super) fn submit_form(&mut self, cx: &mut Context<Self>) -> Option<Result<(), String>> {
        let editor = self.editor.as_ref()?;
        if !in_sheet(&editor.form) {
            return None;
        }
        let values = match self.sheet_values(editor, cx) {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let get = |k: &str| values.get(k).cloned().unwrap_or_default();
        let request = match &editor.form {
            Form::Position(change) => {
                if change.action == Action::Buy && change.tracked && editor.link_lot.is_none() {
                    let lots = self.buy_lots(editor, &get("occurred_on"));
                    if lots.len() > 1 {
                        return Some(Err(
                            "Choose which lot this purchase is, or A new lot.".into()
                        ));
                    }
                }
                let mut values = values.clone();
                if change.action == Action::Buy && editor.link_lot.is_none() {
                    // One captured lot of that day is the purchase (the web preselects it).
                    if let [lot] = self.buy_lots(editor, &get("occurred_on"))[..] {
                        values.insert("link_lot", text(lot, "id").to_string());
                    }
                }
                change.request(&values)
            }
            Form::Price(s) => {
                if get("close").is_empty() || get("date").is_empty() {
                    Err("Type the price per share and choose its date.".to_string())
                } else {
                    Ok((
                        Method::POST,
                        "/prices".to_string(),
                        json!({"symbol": s, "close": get("close"), "date": get("date")}),
                    ))
                }
            }
            Form::Plan(path) => Ok((
                Method::PATCH,
                path.clone(),
                json!({"plan": (!get("plan").is_empty()).then(|| get("plan"))}),
            )),
            Form::Columns => {
                let name = get("name");
                if name.is_empty()
                    || model::PRESETS.contains(&name.as_str())
                    || !model::SET_SIZE.contains(&editor.columns.len())
                {
                    return Some(Err("Name the set and choose two to eight columns.".into()));
                }
                let columns = editor.columns.clone();
                self.column_sets.insert(name.clone(), columns);
                self.active_columns = name;
                self.editor = None;
                let saved = self.persist_columns(cx);
                self.remember(cx);
                self.change(cx);
                return Some(saved);
            }
            _ => return None,
        };
        Some(request.map(|(method, path, body)| self.send(method, path, body, cx)))
    }

    /// Before drawing: the buy's lot choice follows the trade date (the web's `chosen`).
    pub(super) fn sync_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let Form::Position(change) = &editor.form else {
            return;
        };
        if change.action != Action::Buy || !change.tracked {
            return;
        }
        let day = editor
            .dates
            .get("occurred_on")
            .and_then(|d| d.read(cx).value().map(str::to_owned))
            .unwrap_or_default();
        let mut options: Vec<Opt> = self
            .buy_lots(editor, &day)
            .into_iter()
            .map(|lot| Opt::new(text(lot, "id"), lot_label(lot)))
            .collect();
        let chosen = editor.link_lot.clone();
        if options.is_empty() {
            if let Some(e) = &mut self.editor {
                e.lot_choice = None;
            }
            return;
        }
        options.push(Opt::new("", "A new lot"));
        let value = chosen
            .filter(|c| options.iter().any(|o| &o.value == c))
            .or_else(|| (options.len() == 2).then(|| options[0].value.clone()))
            .unwrap_or_default();
        let editor = self.editor.as_mut().expect("the editor");
        match &mut editor.lot_choice {
            Some(choice) => choice.sync(options, &value, window, cx),
            None => {
                editor.lot_choice = Some(Choice::new(
                    options,
                    &value,
                    false,
                    window,
                    cx,
                    |p, lot, _, cx| {
                        if let Some(e) = &mut p.editor {
                            e.link_lot = Some(lot);
                        }
                        cx.notify();
                    },
                ))
            }
        }
    }

    /// The sheet of a form it draws.
    pub(super) fn sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _ = window;
        let editor = self.editor.as_ref()?;
        if !in_sheet(&editor.form) {
            return None;
        }
        let account_name = self.account_name(cx);
        let mut sheet = Sheet::new("investment-sheet", editor.form.title())
            .focus(&self.sheet_focus)
            .scroll(&self.sheet_scroll)
            .next_on_enter(
                editor
                    .fields
                    .values()
                    .map(|i| i.focus_handle(cx))
                    .collect::<Vec<_>>(),
            );
        let values = self.sheet_values(editor, cx).unwrap_or_default();
        let input = |key: &'static str, label: &str| -> AnyElement {
            match editor.fields.get(key) {
                Some(i) => text_input(format!("investment-{key}"), label, i).into_any_element(),
                None => div().into_any_element(),
            }
        };
        match &editor.form {
            Form::Position(change) => {
                let subject = if change.action == Action::Create {
                    account_name.clone()
                } else {
                    change.symbol.clone()
                };
                sheet = sheet.context(subject);
                for f in change.fields() {
                    if !change.shows(f.key, &values) {
                        continue;
                    }
                    let id = format!("investment-field-{}", f.key);
                    let el: AnyElement = match f.kind {
                        Kind::Text | Kind::Number => input(f.key, f.label),
                        Kind::Date => editor.dates[f.key].clone().into_any_element(),
                        Kind::Choice(_) => editor.choices[f.key]
                            .element(format!("investment-choice-{}", f.key), f.label, false)
                            .into_any_element(),
                        Kind::Check => {
                            let key = f.key;
                            let on = editor.checks.contains(key);
                            let words = f.help.unwrap_or_default();
                            let check =
                                tag(
                                    format!("investment-check-{key}"),
                                    Checkbox::new(SharedString::from(format!(
                                        "investment-check-{key}"
                                    )))
                                    .label(f.label)
                                    .checked(on)
                                    .tab_stop(true)
                                    .on_press(ui::pressed(cx, move |p, _, cx| {
                                        if let Some(e) = &mut p.editor
                                            && !e.checks.remove(key)
                                        {
                                            e.checks.insert(key);
                                        }
                                        cx.notify();
                                    })),
                                );
                            sheet = sheet.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(check)
                                    .child(note(words, cx).text_xs()),
                            );
                            continue;
                        }
                    };
                    let mut boxed = FieldBox::new(id, f.label).child(el);
                    if f.optional {
                        boxed = boxed.optional();
                    }
                    if let Some(h) = f.help {
                        boxed = boxed.help(h);
                    }
                    if f.key == "cost_basis" && change.action == Action::Count {
                        boxed = boxed.help(match &change.cost_basis {
                            Some(b) => format!(
                                "Now {}. The total cost basis of the shares after this count. Left empty, a re-count of the same number of shares keeps the basis, a new count makes it unknown, and 0 shares have none.",
                                v::money(Some(b), &self.currency(cx))
                            ),
                            None => "Now unknown. The total cost basis of the shares after this count. Left empty, a re-count of the same number of shares keeps the basis, a new count makes it unknown, and 0 shares have none.".into(),
                        });
                    }
                    sheet = sheet.child(boxed);
                }
                if let Some(choice) = &editor.lot_choice {
                    sheet = sheet.child(
                        FieldBox::new("investment-field-link-lot", "This purchase is lot…").child(
                            choice.element(
                                "investment-choice-link-lot",
                                "This purchase is lot…",
                                false,
                            ),
                        ),
                    );
                }
                sheet = sheet.note(note(change.help(), cx).text_xs());
            }
            Form::Price(s) => {
                sheet = sheet
                    .context(s.clone())
                    .child(
                        FieldBox::new("investment-field-close", "Price per share")
                            .child(input("close", "Price per share")),
                    )
                    .child(
                        FieldBox::new("investment-field-date", "Date")
                            .child(editor.dates["date"].clone()),
                    )
                    .note(
                        note("This close applies to every holding of this symbol.", cx).text_xs(),
                    );
            }
            Form::Plan(_) => {
                sheet = sheet.child(
                    FieldBox::new("investment-field-plan", "Name")
                        .optional()
                        .help("Leave it empty to remove the name.")
                        .child(input("plan", "Name")),
                );
            }
            Form::Columns => {
                sheet = sheet.child(
                    FieldBox::new("investment-field-name", "Name").child(input("name", "Name")),
                );
                let mut chips = div().flex().flex_wrap().gap_2();
                for (key, title) in model::COLUMNS {
                    let on = editor.columns.iter().any(|k| k == key);
                    chips = chips.child(
                        crate::kit::controls::toggle_chip(
                            format!("investment-column-{key}"),
                            title,
                            on,
                        )
                        .on_press(ui::pressed(cx, move |p, _, cx| {
                            if let Some(e) = &mut p.editor {
                                if let Some(i) = e.columns.iter().position(|c| c == key) {
                                    e.columns.remove(i);
                                } else if e.columns.len() < *model::SET_SIZE.end() {
                                    e.columns.push(key.into())
                                }
                            }
                            cx.notify();
                        })),
                    );
                }
                sheet = sheet
                    .child(
                        FieldBox::new("investment-field-columns", "Columns")
                            .help("Two to eight, in the order chosen.")
                            .child(chips),
                    )
                    .note(
                        note(
                            format!(
                                "In this order: {}",
                                editor
                                    .columns
                                    .iter()
                                    .map(|k| model::column_title(k))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            cx,
                        )
                        .text_xs(),
                    );
            }
            _ => {}
        }
        let save = match &editor.form {
            Form::Position(change) => change.title(),
            Form::Price(_) => "Record price",
            _ => "Save",
        };
        Some(
            sheet
                .error(editor.error.clone())
                .save(save, true, self.busy)
                .on_save(ui::pressed(cx, |p, _, cx| p.save_sheet(cx)))
                .on_cancel(ui::pressed(cx, |p, w, cx| p.close_sheet(w, cx)))
                .over_page()
                .render(cx)
                .into_any_element(),
        )
    }

    /// Save; a refusal stays in the sheet, beside the form.
    pub(super) fn save_sheet(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Err(e) = self.submit(false, cx) {
            match &mut self.editor {
                Some(editor) => editor.error = Some(e),
                None => self.error = Some(e),
            }
        }
        cx.notify();
    }

    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.close_import();
        self.sheet_return.restore(&self.focus, window, cx);
        cx.notify();
    }

    /// The account's name, for a sheet's title.
    pub(super) fn account_name(&self, cx: &App) -> String {
        account(&self.route)
            .and_then(|id| self.state.read(cx).session.account(id))
            .map(|a| a.name.clone())
            .unwrap_or_default()
    }

    /// The position actions the web offers on a position (its ⋯ menu, decision 418).
    pub(super) fn position_entries(
        &self,
        pos: &Value,
    ) -> Vec<crate::kit::menu::Item<menus::Entry>> {
        use crate::kit::menu::Item;
        let mut items = vec![
            Item::new(
                menus::Entry::Position(Change::new(Action::Count, pos)),
                "set-quantity",
                "Set quantity…",
            )
            .hint(Some("Record the share count on a date")),
        ];
        if pos["closed_at"].is_null() {
            items.push(
                Item::new(menus::Entry::Position(Change::new(Action::Buy, pos)), "record-buy", "Record buy…")
                    .hint(Some("Record a purchase: the shares, and the cash it used when it came from this account")),
            );
            items.push(
                Item::new(menus::Entry::Position(Change::new(Action::Split, pos)), "record-split", "Record split…")
                    .hint(Some("Record a stock split: every share becomes a ratio of shares on its effective date")),
            );
            // The Linux app's own forms, kept under L66 (the server takes them; the web has none).
            for (action, name, label, hint) in [
                (
                    Action::Sell,
                    "record-sale",
                    "Record sale…",
                    "Record a sale: the shares, its price and where the proceeds went",
                ),
                (
                    Action::Vest,
                    "record-vest",
                    "Record vest…",
                    "Record shares that vested: received, withheld for tax, the price at vest",
                ),
                (
                    Action::Transfer,
                    "transfer-out",
                    "Transfer shares out…",
                    "Record shares that left the account without a sale",
                ),
                (
                    Action::Rename,
                    "rename",
                    "Rename…",
                    "Change the name shown beside the symbol",
                ),
            ] {
                let item = Item::new(
                    menus::Entry::Position(Change::new(action, pos)),
                    name,
                    label,
                )
                .hint(Some(hint));
                items.push(if action == Action::Sell {
                    item.group()
                } else {
                    item
                });
            }
            if positions::zero(text(pos, "quantity")) {
                items.push(
                    Item::new(
                        menus::Entry::Position(Change::new(Action::Close, pos)),
                        "close",
                        "Close…",
                    )
                    .hint(Some(
                        "This position holds nothing: close it, keeping its history read-only",
                    ))
                    .destructive(),
                );
            }
        } else {
            items.push(
                Item::new(
                    menus::Entry::Position(Change::new(Action::Reopen, pos)),
                    "reopen",
                    "Reopen…",
                )
                .hint(Some("Reopen this position to correct its history")),
            );
        }
        items
    }

    /// The positions table (the web's `PositionsPanel`): symbol, quantity, price, value, gain,
    /// each row's actions in its ⋯.
    pub(super) fn positions_table(
        &self,
        positions: &[Value],
        id: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let currency = self.currency(cx);
        let columns = vec![
            Column::fill("symbol", "Symbol"),
            Column::number("quantity", "Quantity", rems(7.)),
            Column::amount("price", "Price"),
            Column::balance("value", "Value"),
            Column::amount("gain", "Gain"),
        ];
        let entered = self.entered_in_purser();
        let mut list = Vec::new();
        for (ix, pos) in positions.iter().enumerate() {
            let sym = text(pos, "symbol").to_string();
            let mut name = div().flex().gap_2().items_center().child(
                div()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(sym.clone()),
            );
            if pos["kind"] == "crypto" {
                name = name.child(crate::kit::controls::state_pill(
                    "crypto",
                    crate::kit::controls::Tone::Neutral,
                    cx,
                ));
            }
            if let Some(n) = pos["name"].as_str() {
                name = name.child(words::muted(n, cx));
            }
            if !pos["closed_at"].is_null() {
                name = name.child(words::muted(
                    format!(
                        "closed {}",
                        v::date(text(pos, "closed_at").get(..10).unwrap_or_default())
                    ),
                    cx,
                ));
            }
            let value: AnyElement = if pos["market_value"].is_string() {
                div()
                    .child(words::money(&pos["market_value"], &currency))
                    .into_any_element()
            } else if pos["value_out_of_range"] == true {
                crate::kit::controls::state_pill(
                    "check the share count",
                    crate::kit::controls::Tone::Warning,
                    cx,
                )
                .into_any_element()
            } else {
                crate::kit::controls::state_pill(
                    "no price",
                    crate::kit::controls::Tone::Warning,
                    cx,
                )
                .into_any_element()
            };
            let mut row = Row::item(
                format!("pos-{ix}"),
                format!(
                    "{sym}, {} shares, {}",
                    words::shares(&pos["quantity"]),
                    words::money(&pos["market_value"], &currency)
                ),
            )
            .cell(name)
            .cell(words::shares(&pos["quantity"]))
            .cell(words::price(
                &pos["price"],
                &currency,
                pos["kind"] == "crypto",
            ))
            .cell(value)
            .cell(words::muted(
                words::money(&pos["unrealized_gain"], &currency),
                cx,
            ));
            if entered {
                let items = self.position_entries(pos);
                let label = format!("More actions for {sym}");
                let key = format!("{id}-more-{ix}");
                let place = key.clone();
                row = row.end(
                    self.places.track(
                        key.clone(),
                        crate::kit::controls::button(key, "⋯", crate::kit::controls::Kind::Quiet)
                            .accessibility_label(label.clone())
                            .on_press(ui::pressed(cx, move |p, w, cx| {
                                let at = p.below(&place, w);
                                p.open_menu(items.clone(), at, "row-menu", label.clone(), w, cx)
                            })),
                    ),
                );
            }
            list.push(row);
        }
        Table::new(id, "Positions", columns)
            .rows(list)
            .end_width(rems(3.))
            .empty("No positions yet. Add one with Add position.")
            .render(window, cx)
    }

    /// The account's holdings are entered in Purser and it is open: positions can be changed
    /// here (the server refuses them on a feed or a closed account).
    pub(super) fn entered_in_purser(&self) -> bool {
        let Some(id) = account(&self.route) else {
            return false;
        };
        self.data
            .as_ref()
            .and_then(|d| rows(&d["accounts"]).iter().find(|a| a["account_id"] == id))
            .is_some_and(|a| a["source"] == "manual" && a["closed"] != true)
    }

    // ---- the analysis views' forms, until they move into the sheet ----------------------------

    pub(super) fn form(&self, editor: &Editor, a: &mut Actions) -> Div {
        let mut panel = card(editor.form.title(), a.cx);
        let mut controls = bar();
        let help = match &editor.form {
            Form::Range => {
                "Dates use YYYY-MM-DD. Performance accepts up to two symbols separated by a comma, mix:target for your target, or none."
            }
            Form::Year => "Enter four digits or leave blank for the current year.",
            Form::Classify(s) => {
                panel = panel.child(s.clone());
                "Enter percentages totaling 100 for this symbol across accounts."
            }
            Form::Target => "Enter percentages totaling 100 for the selected scope.",
            Form::Estimate(_) => {
                "Estimate only. Choose FIFO, LIFO or HIFO, or leave blank for the account default. For specific lots enter lot ID=quantity, separated by commas."
            }
            _ => "",
        };
        panel = panel.child(note(help, a.cx));
        for (i, (name, input)) in editor.form.fields().iter().zip(&editor.inputs).enumerate() {
            controls = controls.child(
                field(
                    &label(name),
                    text_input(format!("investment-input-{i}"), &label(name), input),
                    None,
                    a.cx,
                )
                .w(px(if *name == "Specific lots" { 360. } else { 170. })),
            );
        }
        let submit = match &editor.form {
            Form::Estimate(_) => "Estimate",
            Form::Year | Form::Range => "Apply",
            _ => "Save",
        };
        controls = controls.child(a.button(submit, |p, _, cx| {
            if let Err(e) = p.submit(false, cx) {
                p.error = Some(e)
            }
        }));
        if matches!(editor.form, Form::Classify(_) | Form::Target) {
            controls = controls.child(a.button("Clear saved mix", |p, _, cx| {
                if let Err(e) = p.submit(true, cx) {
                    p.error = Some(e)
                }
            }))
        }
        panel.child(controls.child(a.button("Cancel", |p, w, cx| {
            p.reset();
            w.focus(&p.focus, cx)
        })))
    }
}

/// A captured lot in the buy's choice (the web's `lotLabel`).
fn lot_label(lot: &Value) -> String {
    let mut parts = vec![format!("{} shares", words::shares(&lot["remaining"]))];
    for k in ["plan", "external_ref"] {
        if let Some(p) = lot[k].as_str().filter(|p| !p.is_empty()) {
            parts.push(p.to_string());
        }
    }
    format!(
        "Lot acquired {} ({})",
        v::date(text(lot, "acquired_on")),
        parts.join(", ")
    )
}
