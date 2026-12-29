//! What the account page shows between its header and its register, and its Account options
//! (DESIGN.md §5, §17.3, §17.4; issue #81, L90–L92): the options menu anchored to its button,
//! the option's form in the side sheet (`options.rs`), a result said where the person looks,
//! and on a loan or a property its cards (`loan.rs`, `property.rs`), as the web's
//! `AccountRegister.tsx` draws `AssetPanel`, `LoanPayoffCard` and `EquityCard`.
//!
//! The account page keeps one [`Cards`] per account and calls three things (all in the
//! `impl AccountPage` block at the end of this file):
//! - [`AccountPage::account_options_button`]: the header's "Account options ▾" button, which
//!   opens the menu (also right-click on it, the Menu key and Shift+F10 while it has the focus);
//! - [`AccountPage::account_cards`]: the cards, between the header and the register;
//! - [`AccountPage::account_overlays`]: the open sheet and any question, at the page's root.

use super::options::{self, Finished, Options, Task};
use super::{AccountPage, Backend, send};
use crate::appearance::{hsla, tokens};
use crate::charts::equity::EquityPlot;
use crate::charts::payoff::{PayoffEvent, PayoffPlot};
use crate::commands::CommandId;
use crate::kit::controls::{self, Kind as ButtonKind};
use crate::kit::date_field::{DateField, DateFieldEvent};
use crate::kit::field::{Choice, Opt};
use crate::kit::menu::{At, Menu};
use crate::kit::notice::Notice;
use crate::live::LiveEvent;
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, ScrollHandle,
    Window, div, prelude::*, rems,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{Icon, Selectable as _};
use gpui_kit_assets::IconName;
use serde_json::Value;
use std::time::Duration;

/// The what-if asks once typing pauses this long (the web's 250 ms).
const WHAT_IF_DEBOUNCE: Duration = Duration::from_millis(250);

/// What the cards tell the account page.
pub enum CardsEvent {
    /// A write changed the account: read the register again.
    Changed,
    /// A past month on the payoff chart: open the register on it.
    OpenMonth(String, String),
}

/// A result or a failure, said where the person is looking.
pub(super) struct Said {
    pub error: bool,
    pub words: String,
}

/// The what-if's fields (the web's `WhatIfInputs`).
pub(super) struct WhatIf {
    pub extra: Entity<InputState>,
    pub once_amount: Entity<InputState>,
    pub once_on: Entity<DateField>,
    pub rate: Entity<InputState>,
    pub recast: bool,
}

pub struct Cards {
    pub(super) backend: Backend,
    pub(super) id: String,
    pub(super) today: String,
    /// The account as `GET /accounts/{id}` reads it.
    pub(super) detail: Value,
    pub(super) admin: bool,
    // ---- a loan
    /// The loan's terms: `None` until read, `Some(Null)` when it has none.
    pub(super) terms: Option<Value>,
    /// The payoff read, and the what-if's answer while one is asked.
    pub(super) payoff: Value,
    pub(super) scenario: Option<Value>,
    pub(super) updating: bool,
    pub(super) what_if_error: Option<String>,
    pub(super) what_if: Option<WhatIf>,
    what_if_timer: Option<gpui::Task<()>>,
    /// Bumped by each what-if; an older answer is dropped.
    what_if_ask: u64,
    pub(super) plot: Entity<PayoffPlot>,
    // ---- a property
    pub(super) equity: Value,
    pub(super) equity_plot: Entity<EquityPlot>,
    /// Every account, for the loans an asset secures.
    pub(super) accounts: Value,
    pub(super) link: Option<Choice>,
    pub(super) link_choice: String,
    // ---- shared
    /// The page is narrow (its register in the compact row): set each frame by the page.
    pub(super) compact: bool,
    pub(super) said: Option<Said>,
    menu: Option<Menu<Task>>,
    sheet: Option<Entity<Options>>,
    /// Reopen asks first, from the menu.
    asking: bool,
    ask_cancel: FocusHandle,
    pub(super) focus: FocusHandle,
    /// The Account options button's place, for the menu.
    button: ScrollHandle,
}

impl EventEmitter<CardsEvent> for Cards {}

impl Cards {
    pub fn new(backend: Backend, id: String, cx: &mut Context<Self>) -> Self {
        let plot = cx.new(PayoffPlot::new);
        cx.subscribe(&plot, |_, _, ev: &PayoffEvent, cx| match ev {
            PayoffEvent::OpenMonth(a, b) => cx.emit(CardsEvent::OpenMonth(a.clone(), b.clone())),
        })
        .detach();
        cx.subscribe(&crate::live::hub(cx), |this, _, ev: &LiveEvent, cx| {
            if matches!(ev, LiveEvent::Changed(_)) {
                this.read(cx);
            }
        })
        .detach();
        let mut this = Cards {
            backend,
            id,
            today: crate::bills::dates::today(),
            detail: Value::Null,
            admin: false,
            terms: None,
            payoff: Value::Null,
            scenario: None,
            updating: false,
            what_if_error: None,
            what_if: None,
            what_if_timer: None,
            what_if_ask: 0,
            plot,
            equity: Value::Null,
            equity_plot: cx.new(EquityPlot::new),
            accounts: Value::Null,
            link: None,
            link_choice: String::new(),
            compact: false,
            said: None,
            menu: None,
            sheet: None,
            asking: false,
            ask_cancel: cx.focus_handle(),
            focus: cx.focus_handle(),
            button: ScrollHandle::new(),
        };
        this.read(cx);
        this
    }

    /// A read whose answer `done` keeps; a failure is said in the card.
    fn get(
        &self,
        path: impl Into<String>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        send(
            self.backend.clone(),
            "GET",
            path.into(),
            None,
            cx,
            move |this, r, cx| {
                if let Ok(v) = r {
                    done(this, v, cx);
                }
                cx.notify();
            },
        );
    }

    /// Read the account and what its cards show.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.get(format!("/accounts/{id}"), cx, |this, d, cx| {
            let kind = d["type"].as_str().unwrap_or_default().to_string();
            this.detail = d;
            match kind.as_str() {
                "loan" if this.detail["is_virtual"] != true => this.read_loan(cx),
                "property" => this.read_property(cx),
                _ => {}
            }
        });
    }

    fn read_loan(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        send(
            self.backend.clone(),
            "GET",
            format!("/accounts/{id}/loan-terms"),
            None,
            cx,
            move |this, r, cx| {
                // No terms is an answer too (null, or 404 from an older server).
                this.terms = Some(r.unwrap_or(Value::Null));
                if this.terms.as_ref().is_some_and(|t| !t.is_null()) {
                    let id = this.id.clone();
                    this.get(format!("/accounts/{id}/payoff"), cx, |this, p, cx| {
                        this.payoff = p;
                        this.ensure_what_if(cx);
                        this.redraw(cx);
                        // A what-if in progress is asked again against the new baseline.
                        if this.scenario.is_some() {
                            this.ask_what_if(cx);
                        }
                    });
                }
                cx.notify();
            },
        );
    }

    fn read_property(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.get(format!("/accounts/{id}/equity"), cx, |this, e, cx| {
            this.equity_plot.update(cx, |p, cx| p.set(&e, cx));
            this.equity = e;
        });
        // With balances: the loans an asset secures show what they owe (the web's `useAccounts`).
        self.get("/accounts?include_balances=true", cx, |this, a, _| {
            this.accounts = a
        });
    }

    /// The payoff the cards show: the what-if's answer while one is asked, else the baseline.
    pub(super) fn shown_payoff(&self) -> &Value {
        self.scenario.as_ref().unwrap_or(&self.payoff)
    }

    fn redraw(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_payoff().clone();
        self.plot.update(cx, |p, cx| p.set(&shown, cx));
    }

    /// The what-if's fields, made once the loan has a payoff (they need a window: the first
    /// frame builds them, see [`Cards::build_what_if`]).
    fn ensure_what_if(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    pub(super) fn build_what_if(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.what_if.is_some() || self.payoff.is_null() {
            return;
        }
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            crate::kit::field::money_input("", placeholder, window, cx)
        };
        // No examples: the web's what-if fields are empty, and an example reads as a value.
        let extra = input("", window, cx);
        let once_amount = input("", window, cx);
        let rate = input("", window, cx);
        for i in [&extra, &once_amount, &rate] {
            cx.subscribe(i, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.what_if_changed(cx);
                }
            })
            .detach();
        }
        let today = self.today.clone();
        let once_on = cx.new(|cx| {
            let mut d = DateField::new("On", None, &today, window, cx);
            d.placeholder("", window, cx);
            d
        });
        cx.subscribe(&once_on, |this, _, _: &DateFieldEvent, cx| {
            this.what_if_changed(cx)
        })
        .detach();
        self.what_if = Some(WhatIf {
            extra,
            once_amount,
            once_on,
            rate,
            recast: false,
        });
    }

    /// The what-if's query (the web's `whatIfQuery`): nothing asked when every field is empty.
    pub(super) fn what_if_query(&self, cx: &gpui::App) -> Option<Vec<(&'static str, String)>> {
        let w = self.what_if.as_ref()?;
        let text = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        let extra = text(&w.extra);
        let once = text(&w.once_amount);
        let on = w.once_on.read(cx).value().unwrap_or_default().to_string();
        let adjustable = self.payoff["rate_type"] == "adjustable";
        let rate = if adjustable {
            text(&w.rate)
        } else {
            String::new()
        };
        super::loan::what_if_query(&extra, &once, &on, w.recast, &rate)
    }

    pub(super) fn what_if_changed(&mut self, cx: &mut Context<Self>) {
        self.what_if_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WHAT_IF_DEBOUNCE).await;
            this.update(cx, |this, cx| this.ask_what_if(cx)).ok();
        }));
        self.updating = true;
        cx.notify();
    }

    fn ask_what_if(&mut self, cx: &mut Context<Self>) {
        self.what_if_ask += 1;
        let ask = self.what_if_ask;
        let Some(query) = self.what_if_query(cx) else {
            self.scenario = None;
            self.updating = false;
            self.what_if_error = None;
            self.redraw(cx);
            return;
        };
        let pairs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = crate::bills::with_query(&format!("/accounts/{}/payoff", self.id), &pairs);
        self.updating = true;
        send(
            self.backend.clone(),
            "GET",
            path,
            None,
            cx,
            move |this, r, cx| {
                if ask != this.what_if_ask {
                    return;
                }
                this.updating = false;
                match r {
                    Ok(v) if !v.is_null() => {
                        this.scenario = Some(v);
                        this.what_if_error = None;
                    }
                    Ok(_) => this.scenario = None,
                    Err(e) => this.what_if_error = Some(e.words),
                }
                this.redraw(cx);
                cx.notify();
            },
        );
    }

    /// Clear the what-if (the web's Clear).
    pub(super) fn clear_what_if(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = &mut self.what_if {
            for i in [&w.extra, &w.once_amount, &w.rate] {
                i.update(cx, |s, cx| s.set_value("", window, cx));
            }
            w.once_on
                .update(cx, |d, cx| d.set_quietly(None, window, cx));
            w.recast = false;
        }
        self.what_if_ask += 1;
        self.scenario = None;
        self.updating = false;
        self.what_if_error = None;
        self.redraw(cx);
        cx.notify();
    }

    // ---- the menu and the sheet ----------------------------------------------------------------

    /// Open the Account options menu under its button (`at`: a right-click's point instead).
    pub fn open_menu(&mut self, at: Option<At>, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail.is_null() {
            return;
        }
        let items = options::menu(&self.detail, self.admin);
        let at = at.unwrap_or_else(|| At::Below(self.button.bounds()));
        let name = self.detail["name"].as_str().unwrap_or("this account");
        self.menu = Some(Menu::open(items, at, window, cx).named(
            "account-options-menu",
            format!("Account options for {name}"),
        ));
        crate::report::event(
            cx,
            "account_options_menu",
            serde_json::json!({"open": true, "items": self.menu.as_ref().map(|m| m.names())}),
        );
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.menu.take() {
            m.close(&self.focus, window, cx);
            cx.notify();
        }
    }

    fn choose(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        self.start(task, window, cx);
    }

    /// Start an option: Hide and Unhide at once, Reopen after its question, the rest in the
    /// sheet.
    pub fn start(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        crate::report::event(
            cx,
            "account_option",
            serde_json::json!({"task": format!("{task:?}")}),
        );
        self.said = None;
        match task {
            Task::Hide | Task::Show => {
                let hidden = task == Task::Hide;
                send(
                    self.backend.clone(),
                    "PATCH",
                    format!("/accounts/{}", self.id),
                    Some(serde_json::json!({ "hidden": hidden })),
                    cx,
                    move |this, r, cx| {
                        this.after(r.map(|_| None), cx);
                    },
                );
            }
            Task::Reopen => {
                self.asking = true;
                window.focus(&self.ask_cancel, cx);
                cx.notify();
            }
            _ => self.open_sheet(task, None, window, cx),
        }
    }

    /// Whether the account is one of the household's favorites (server #1580). `None` where that
    /// cannot be set: not read yet, a server without favorites, or not a real account.
    pub(super) fn favorite(&self) -> Option<bool> {
        let at = self.detail.get("favorite_at")?;
        (self.detail["is_virtual"] != true).then_some(!at.is_null())
    }

    /// Make the account a favorite, or stop (the star, `f`); false where there is no star.
    pub(super) fn toggle_favorite(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(on) = self.favorite() else {
            return false;
        };
        crate::report::event(cx, "account_favorite", serde_json::json!({"favorite": !on}));
        self.said = None;
        send(
            self.backend.clone(),
            "PATCH",
            format!("/accounts/{}", self.id),
            Some(serde_json::json!({ "favorite": !on })),
            cx,
            |this, r, cx| this.after(r.map(|_| None), cx),
        );
        true
    }

    /// The star after the account's name (server decision 428): outlined when off, filled in the
    /// accent when on. As tall as the name's line, so the header keeps its height.
    fn star(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.favorite()?;
        let t = tokens(cx);
        let (words, icon, colour) = if on {
            ("Remove from favorites", IconName::StarFill, t.accent)
        } else {
            ("Add to favorites", IconName::Star, t.text_secondary)
        };
        Some(
            controls::icon_command(
                "account-favorite",
                words,
                Icon::new(icon).size(rems(1.25)).text_color(hsla(colour)),
                CommandId::ToggleFavorite,
            )
            .size(rems(2.0))
            .selected(on)
            .toggled(on)
            .on_press(ui::pressed(cx, |this, _, cx| {
                this.toggle_favorite(cx);
            }))
            .into_any_element(),
        )
    }

    /// Open `task`'s form in the sheet (`rate`: the rate change to edit).
    pub fn open_sheet(
        &mut self,
        task: Task,
        rate: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (backend, id, detail, admin) = (
            self.backend.clone(),
            self.id.clone(),
            self.detail.clone(),
            self.admin,
        );
        let sheet =
            cx.new(|cx| Options::new(backend, id, task, detail, admin, window, cx).with_rate(rate));
        cx.subscribe_in(&sheet, window, |this, sheet, f: &Finished, w, cx| {
            let focus = this.focus.clone();
            sheet.update(cx, |s, cx| s.give_focus_back(&focus, w, cx));
            this.sheet = None;
            if let Some(words) = &f.said {
                this.said = Some(Said {
                    error: false,
                    words: words.clone(),
                });
            }
            this.read(cx);
            cx.emit(CardsEvent::Changed);
            cx.notify();
        })
        .detach();
        self.sheet = Some(sheet);
        cx.notify();
    }

    /// After a write from a card or the menu: the result said, the reads again.
    pub(super) fn after(
        &mut self,
        r: Result<Option<String>, super::Failure>,
        cx: &mut Context<Self>,
    ) {
        match r {
            Ok(words) => {
                self.said = words.map(|words| Said {
                    error: false,
                    words,
                });
                crate::reads::refresh("/accounts", cx);
                self.read(cx);
                cx.emit(CardsEvent::Changed);
            }
            Err(e) => {
                self.said = Some(Said {
                    error: true,
                    words: match e.net.as_deref() {
                        Some(n) => crate::kit::notice::error_sentence(n).0,
                        None => e.words,
                    },
                })
            }
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    #[cfg(test)]
    /// The menu's items, for tests and the event log.
    pub fn menu_names(&self) -> Vec<String> {
        self.menu.as_ref().map(|m| m.names()).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn sheet(&self) -> Option<&Entity<Options>> {
        self.sheet.as_ref()
    }

    /// Close the open sheet (Esc from the page).
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.is_some() {
            self.close_menu(window, cx);
            return true;
        }
        if let Some(s) = self.sheet.clone() {
            s.update(cx, |s, cx| s.cancel(window, cx));
            return true;
        }
        false
    }

    /// The Account options button: standard, with its chevron, opening the menu.
    fn button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu.is_some();
        let name = self.detail["name"].as_str().unwrap_or_default().to_string();
        div()
            .id("account-options-anchor")
            .track_scroll(&self.button)
            .debug_selector(|| "account-options".into())
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, w, cx| {
                    this.open_menu(Some(At::Pointer(ev.position)), w, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::commands::OpenMenu, w, cx| {
                    this.open_menu(None, w, cx)
                }),
            )
            .child(
                controls::button("account-options", "Account options ▾", ButtonKind::Standard)
                    .accessibility_label(format!("Account options for {name}"))
                    .selected(open)
                    .on_press(ui::pressed(cx, |this, w, cx| {
                        if this.menu.is_some() {
                            this.close_menu(w, cx);
                        } else {
                            this.open_menu(None, w, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    /// The result line, under the card that acted.
    pub(super) fn said_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.said.as_ref()?;
        let notice = if s.error {
            Notice::error("account-said", s.words.clone())
        } else {
            Notice::success("account-said", s.words.clone())
        };
        Some(
            notice
                .dismissible(ui::pressed(cx, |this: &mut Self, _, cx| {
                    this.said = None;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The sheet, the menu's question, at the page's root.
    fn overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if let Some(s) = &self.sheet {
            out.push(s.clone().into_any_element());
        }
        if self.asking {
            out.push(
                crate::kit::dialog::Confirm::new(
                    "account-reopen",
                    "Reopen this account? It will accept writes again.",
                )
                .action("Reopen", false)
                .cancel_focus(&self.ask_cancel)
                .on_answer(cx, |this, yes, w, cx| {
                    this.asking = false;
                    window_focus(this, w, cx);
                    if yes {
                        send(
                            this.backend.clone(),
                            "POST",
                            format!("/accounts/{}/reopen", this.id),
                            None,
                            cx,
                            |this, r, cx| this.after(r.map(|_| None), cx),
                        );
                    }
                    cx.notify();
                })
                .render(cx),
            );
        }
        out
    }

    /// The person's loans, for an asset's "Link a loan…".
    pub(super) fn sync_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let free: Vec<Opt> = self
            .accounts
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["type"] == "loan" && a["secured_by_id"].is_null())
            .map(|a| {
                Opt::new(
                    a["id"].as_str().unwrap_or_default(),
                    a["name"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        match &mut self.link {
            Some(c) => c.sync(free, &self.link_choice, window, cx),
            None => {
                self.link = Some(Choice::new(
                    free,
                    "",
                    false,
                    window,
                    cx,
                    |this: &mut Self, v, _, cx| {
                        this.link_choice = v;
                        cx.notify();
                    },
                ))
            }
        }
    }

    /// Link a loan to this asset, or unlink it (`asset` none): the loan's `secured_by_id`.
    pub(super) fn secure(&mut self, loan: String, asset: Option<String>, cx: &mut Context<Self>) {
        self.link_choice.clear();
        send(
            self.backend.clone(),
            "PATCH",
            format!("/accounts/{loan}"),
            Some(serde_json::json!({ "secured_by_id": asset })),
            cx,
            |this, r, cx| this.after(r.map(|_| None), cx),
        );
    }
}

fn window_focus(this: &Cards, window: &mut Window, cx: &mut Context<Cards>) {
    window.focus(&this.focus, cx);
}

impl Render for Cards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.detail["type"].as_str().unwrap_or_default().to_string();
        let mut root = div()
            .id("account-cards")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3();
        match kind.as_str() {
            "loan" if self.detail["is_virtual"] != true => {
                self.build_what_if(window, cx);
                root = root.children(self.loan_cards(window, cx));
            }
            "property" => {
                self.sync_link(window, cx);
                root = root.children(self.property_cards(window, cx));
            }
            _ => root = root.children(self.said_line(cx)),
        }
        root.children(self.menu.as_ref().map(|m| {
            m.render(
                window,
                cx,
                |this: &mut Self, task, w, cx| this.choose(task, w, cx),
                |this, w, cx| this.close_menu(w, cx),
                |this| this.menu.as_mut(),
            )
        }))
    }
}

impl Cards {
    /// The loan has terms: its payoff chart stands for the balance chart (the web's
    /// `AccountRegister.tsx` draws no `BalanceCard` then).
    pub fn has_loan_terms(&self) -> bool {
        self.terms.as_ref().is_some_and(|t| !t.is_null())
    }
}

/// A loan or an asset puts its own main action on the page (Record balance, Record value: the
/// web's filled button in its card, P2); the page's Add transaction is then a standard button.
pub fn takes_main_action(account_type: &str) -> bool {
    matches!(account_type, "loan" | "property")
}

// ---- The account page's three calls -------------------------------------------------------------

impl AccountPage {
    /// The page's cards entity for this account, made on first use.
    pub(crate) fn cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Cards>> {
        let id = self.account_id()?.to_string();
        let admin = self.state.read(cx).admin;
        if let Some(c) = self.options.clone()
            && c.read(cx).id == id
        {
            // The session's scopes can arrive after the page opened.
            if c.read(cx).admin != admin {
                c.update(cx, |c, _| c.admin = admin);
            }
            return Some(c);
        }
        let backend = self.backend.clone()?;
        // Who is signed in and the ledger's day come from the session and the page, so the
        // cards read neither again.
        let today = Some(self.today.clone()).filter(|t| !t.is_empty());
        let cards = cx.new(|cx| {
            let mut c = Cards::new(backend, id, cx);
            c.admin = admin;
            if let Some(t) = today {
                c.today = t;
            }
            c
        });
        cx.subscribe_in(
            &cards,
            window,
            |this, _, ev: &CardsEvent, window, cx| match ev {
                CardsEvent::Changed => {
                    this.refresh(cx);
                    cx.notify();
                }
                CardsEvent::OpenMonth(start, end) => this.open_month(start, end, window, cx),
            },
        )
        .detach();
        self.options = Some(cards.clone());
        Some(cards)
    }

    /// The header's Account options button (it opens the menu).
    pub(crate) fn account_options_button(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cards = self.cards(window, cx)?;
        Some(cards.update(cx, |c, cx| c.button(cx)))
    }

    /// The header's favorite star; none where the account cannot be a favorite.
    pub(crate) fn favorite_star(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cards = self.cards(window, cx)?;
        cards.update(cx, |c, cx| c.star(cx))
    }

    /// Whether the account can be made a favorite, or stopped (the palette lists the command).
    pub(crate) fn offers_favorite(&self, cx: &gpui::App) -> bool {
        self.options
            .as_ref()
            .is_some_and(|c| c.read(cx).favorite().is_some())
    }

    /// `f`, or the palette's command; false where there is no star.
    pub(crate) fn toggle_favorite(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.cards(window, cx)
            .is_some_and(|c| c.update(cx, |c, cx| c.toggle_favorite(cx)))
    }

    /// The cards between the header and the register (a loan's or an asset's; on every account
    /// the result of an option).
    pub(crate) fn account_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let compact = self.compact();
        let cards = self.cards(window, cx)?;
        cards.update(cx, |c, cx| {
            if c.compact != compact {
                c.compact = compact;
                cx.notify();
            }
        });
        Some(cards.into_any_element())
    }

    /// The open option's sheet and its questions, at the page's root.
    pub(crate) fn account_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match self.cards(window, cx) {
            Some(c) => c.update(cx, |c, cx| c.overlays(cx)),
            None => vec![],
        }
    }

    /// Account options from the palette (`task` none: the menu) or Reconcile, Bank feed
    /// settings from a link.
    pub(crate) fn account_options(
        &mut self,
        task: Option<Task>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cards) = self.cards(window, cx) else {
            return;
        };
        cards.update(cx, |c, cx| match task {
            None => c.open_menu(None, window, cx),
            Some(t) => c.start(t, window, cx),
        });
    }

    pub(crate) fn open_feed_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.account_options(Some(Task::Feed), window, cx);
    }

    /// Esc on the page: the menu or the sheet first.
    pub(crate) fn dismiss_options(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.options.clone() {
            Some(c) => c.update(cx, |c, cx| c.dismiss(window, cx)),
            None => false,
        }
    }

    /// A past month from the payoff chart: the register on that month (the web's
    /// `openLoanMonth`).
    fn open_month(&mut self, start: &str, end: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.filters.view = super::View::All;
        self.filters.start = start.to_string();
        self.filters.end = end.to_string();
        self.filters.q.clear();
        self.set_dates(start, end, window, cx);
        self.filters_changed(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    //! The account options menu, its sheets and a loan's and an asset's cards, through GPUI's
    //! test platform (synthetic reads set on the cards).
    use super::*;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use gpui_component::Root;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    /// The page's three calls, as the account page makes them.
    struct Host {
        cards: Entity<Cards>,
    }
    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let star = self.cards.update(cx, |c, cx| c.star(cx));
            let button = self.cards.update(cx, |c, cx| c.button(cx));
            let overlays = self.cards.update(cx, |c, cx| c.overlays(cx));
            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .children(star)
                .child(button)
                .child(self.cards.clone())
                .children(overlays)
        }
    }

    fn open(
        cx: &mut TestAppContext,
        set: impl FnOnce(&mut Cards) + 'static,
    ) -> (Entity<Cards>, &mut VisualTestContext) {
        open_account(cx, "acct", set)
    }

    /// The cards of account `id` (`acct` is not one the synthetic server has).
    fn open_account<'a>(
        cx: &'a mut TestAppContext,
        id: &'static str,
        set: impl FnOnce(&mut Cards) + 'static,
    ) -> (Entity<Cards>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::appearance::init(false, false, cx);
            crate::live::init(cx);
            let keys = crate::commands::key_bindings(cx);
            cx.bind_keys(keys);
        });
        let slot: Rc<RefCell<Option<Entity<Cards>>>> = Rc::default();
        let s = slot.clone();
        let (_root, vcx) = cx.add_window_view(move |w, cx| {
            let backend = Backend::Synthetic(Arc::new(Mutex::new(
                crate::register::synthetic::Synthetic::new(10),
            )));
            let cards = cx.new(|cx| Cards::new(backend, id.into(), cx));
            *s.borrow_mut() = Some(cards.clone());
            let host = cx.new(|_| Host { cards });
            Root::new(host, w, cx)
        });
        vcx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(1000.)));
        vcx.run_until_parked();
        let cards = slot.borrow().clone().unwrap();
        cards.update(vcx, |c, cx| {
            set(c);
            cx.notify();
        });
        vcx.run_until_parked();
        (cards, vcx)
    }

    fn click(vcx: &mut VisualTestContext, selector: &'static str) {
        let b = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is on screen"));
        vcx.simulate_click(b.center(), Modifiers::none());
        vcx.run_until_parked();
    }

    fn task(cards: &Entity<Cards>, vcx: &mut VisualTestContext) -> Option<Task> {
        cards.read_with(vcx, |c, cx| c.sheet().map(|s| s.read(cx).task))
    }

    #[gpui::test]
    fn account_options_is_a_menu_and_each_option_opens_in_the_sheet(cx: &mut TestAppContext) {
        let (cards, vcx) = open(cx, |c| {
            c.detail = json!({"id": "acct", "name": "Checking", "type": "checking",
                "currency": "USD", "balance": "12.00", "closed_at": null, "hidden_at": null,
                "connection_id": null, "min_balance": null});
        });
        click(vcx, "account-options");
        assert!(cards.read_with(vcx, |c, _| c.menu_open()));
        assert_eq!(
            cards.read_with(vcx, |c, _| c.menu_names()),
            [
                "rename",
                "type",
                "threshold",
                "reconcile",
                "merge",
                "hide",
                "close"
            ]
        );
        // Esc closes it; the sheet is untouched.
        vcx.dispatch_action(crate::commands::Dismiss);
        vcx.run_until_parked();
        assert!(!cards.read_with(vcx, |c, _| c.menu_open()));
        click(vcx, "account-options");
        click(vcx, "menu-rename");
        assert_eq!(task(&cards, vcx), Some(Task::Rename));
        // The path only behind "Change the path…".
        assert!(vcx.debug_bounds("account-field-name").is_some());
        assert!(vcx.debug_bounds("account-field-path").is_none());
        click(vcx, "rename-path");
        assert!(vcx.debug_bounds("account-field-path").is_some());
        click(vcx, "options-cancel");
        assert_eq!(task(&cards, vcx), None);
        // Close account names the balance and asks for a category.
        cards.update_in(vcx, |c, w, cx| c.start(Task::Close, w, cx));
        vcx.run_until_parked();
        assert_eq!(task(&cards, vcx), Some(Task::Close));
        assert!(
            vcx.debug_bounds("account-field-adjustment_category")
                .is_some()
        );
        assert!(vcx.debug_bounds("options-save").is_some());
    }

    /// The star (server #1580): one click adds the favorite, another removes it, and its state is
    /// what the server answers.
    #[gpui::test]
    fn the_star_adds_and_removes_the_favorite(cx: &mut TestAppContext) {
        let (cards, vcx) = open_account(cx, "syn-checking", |_| {});
        let state = |vcx: &mut VisualTestContext| cards.read_with(vcx, |c, _| c.favorite());
        assert_eq!(state(vcx), Some(false));
        let off = vcx.debug_bounds("account-favorite").unwrap();
        assert!(off.size.width >= gpui::px(32.) && off.size.height >= gpui::px(32.));
        click(vcx, "account-favorite");
        assert_eq!(state(vcx), Some(true));
        assert_eq!(vcx.debug_bounds("account-favorite").unwrap(), off);
        click(vcx, "account-favorite");
        assert_eq!(state(vcx), Some(false));
        let Backend::Synthetic(server) = cards.read_with(vcx, |c, _| c.backend.clone()) else {
            unreachable!()
        };
        let sent = server.lock().unwrap().requests.clone();
        let patches: Vec<_> = sent.iter().filter(|r| r.starts_with("PATCH")).collect();
        assert_eq!(patches, ["PATCH /accounts/syn-checking"; 2]);
    }

    /// A server without favorites, or an account that is not a real one: no star. A refusal is
    /// said where Hide's is, and the star stays as it was.
    #[gpui::test]
    fn no_star_without_the_field_and_a_refusal_is_said(cx: &mut TestAppContext) {
        let (cards, vcx) = open(cx, |c| {
            c.detail = json!({"id": "acct", "name": "Checking", "type": "checking"});
        });
        assert!(vcx.debug_bounds("account-favorite").is_none());
        assert!(!cards.update(vcx, |c, cx| c.toggle_favorite(cx)));
        let mut set = |detail: Value| {
            cards.update(vcx, |c, cx| {
                c.detail = detail;
                cx.notify();
            });
            vcx.run_until_parked();
            vcx.debug_bounds("account-favorite").is_some()
        };
        assert!(!set(
            json!({"id": "acct", "is_virtual": true, "favorite_at": null})
        ));
        assert!(set(
            json!({"id": "acct", "hidden_at": "2026-12-01T00:00:00Z",
            "favorite_at": "2026-12-24T09:00:00Z"})
        ));
        click(vcx, "account-favorite");
        cards.read_with(vcx, |c, _| {
            assert_eq!(c.favorite(), Some(true));
            assert!(c.said.as_ref().is_some_and(|s| s.error));
        });
        assert!(vcx.debug_bounds("account-said").is_some());
    }

    #[gpui::test]
    fn reopen_asks_first_and_starts_on_cancel(cx: &mut TestAppContext) {
        let (cards, vcx) = open(cx, |c| {
            c.detail = json!({"id": "acct", "name": "Old Savings", "type": "savings",
                "closed_at": "2026-01-01T00:00:00Z"});
        });
        click(vcx, "account-options");
        assert_eq!(cards.read_with(vcx, |c, _| c.menu_names()), ["reopen"]);
        click(vcx, "menu-reopen");
        assert!(vcx.debug_bounds("account-reopen").is_some());
        let focused = cards.read_with(vcx, |c, _| c.ask_cancel.clone());
        vcx.update(|w, _| assert!(focused.is_focused(w)));
        click(vcx, "account-reopen-cancel");
        assert!(vcx.debug_bounds("account-reopen").is_none());
    }

    fn payoff() -> Value {
        json!({
            "account_id": "acct", "currency": "USD", "as_of": "2026-12-24",
            "balance_owed": "284704.35", "current_annual_rate": "3.25", "rate_type": "fixed",
            "has_payment_schedule": false, "required_payment": "1479.70",
            "payment_frequency": "monthly", "next_due_on": "2027-01-01",
            "next_due_amount": "1479.70", "started_on": "2021-07-01", "term_months": 360,
            "interest_paid_to_date": "56065.71", "interest_paid_ytd": "9446.67", "year": 2026,
            "interest_still_to_pay": "136170.75", "projected_payoff_on": "2051-08-01",
            "secured_by": {"id": "home", "name": "Home"},
            "history": [
                {"date": "2026-11-01", "balance_owed": "285630.77", "cumulative_interest": "55290.00"},
                {"date": "2026-12-01", "balance_owed": "284704.35", "cumulative_interest": "56065.71"}
            ],
            "curves": {
                "required": {"projected_payoff_on": "2051-08-01", "points": [
                    {"date": "2026-12-24", "balance_owed": "284704.35", "cumulative_interest": "56065.71"},
                    {"date": "2051-08-01", "balance_owed": "0", "cumulative_interest": "192236.46"}
                ]},
                "scheduled": {"projected_payoff_on": null, "points": []},
                "original": {"projected_payoff_on": null, "points": []},
                "what_if": null
            },
            "comparison": [
                {"kind": "required", "paid_per_period": "1479.70", "projected_payoff_on": "2051-08-01",
                 "interest_still_to_pay": "136170.75", "balance_grows": false}
            ]
        })
    }

    #[gpui::test]
    fn a_loan_shows_its_terms_figures_payoff_and_what_if(cx: &mut TestAppContext) {
        let (cards, vcx) = open(cx, |c| {
            c.detail = json!({"id": "acct", "name": "Mortgage", "type": "loan",
                "currency": "USD", "balance": "-284704.35", "closed_at": null});
            c.terms = Some(json!({"kind": "mortgage", "annual_rate": "3.25", "rates": []}));
            c.payoff = payoff();
        });
        cards.update(vcx, |c, cx| c.redraw(cx));
        vcx.run_until_parked();
        for s in [
            "loan-record",
            "loan-change",
            "loan-terms",
            "loan-secured-by",
            "payoff-chart-plot",
            "what-if-extra-input",
            "payoff-comparison",
        ] {
            assert!(vcx.debug_bounds(s).is_some(), "{s}");
        }
        // L111: in a narrow page the interest and the difference go under the row's name.
        for compact in [true, false] {
            cards.update(vcx, |c, cx| {
                c.compact = compact;
                cx.notify();
            });
            vcx.run_until_parked();
            assert_eq!(vcx.debug_bounds("payoff-under-0").is_some(), compact);
        }
        // The what-if asks for what is filled.
        cards.update_in(vcx, |c, w, cx| {
            let extra = c.what_if.as_ref().unwrap().extra.clone();
            extra.update(cx, |i, cx| i.set_value("200.00", w, cx));
            assert_eq!(c.what_if_query(cx), Some(vec![("extra", "200.00".into())]));
        });
        // Record balance opens its form with today's date.
        click(vcx, "loan-record");
        assert_eq!(task(&cards, vcx), Some(Task::Record));
        let on = cards.read_with(vcx, |c, cx| {
            c.sheet()
                .unwrap()
                .read(cx)
                .date_value("as_of", cx)
                .unwrap_or_default()
        });
        assert_eq!(on, crate::register::synthetic::TODAY);
    }

    #[gpui::test]
    fn an_asset_shows_its_facts_loans_and_equity(cx: &mut TestAppContext) {
        let (cards, vcx) = open(cx, |c| {
            c.detail = json!({"id": "acct", "name": "Home", "type": "property",
                "currency": "USD", "balance": "462500.00", "closed_at": null,
                "equity": "177795.65", "secured_loan_ids": ["mortgage"],
                "asset": {"kind": "house", "acquired_on": "2021-07-01", "last_valued": "2026-08-26",
                    "revalue_after_days": 90, "stale": true,
                    "money_put_in": "425000.00", "gain": "37500.00"}});
            c.accounts = json!([
                {"id": "mortgage", "name": "Mortgage", "type": "loan", "secured_by_id": "acct",
                 "balance": "-284704.35", "currency": "USD"},
                {"id": "car", "name": "Car Loan", "type": "loan", "secured_by_id": null,
                 "balance": "-9000.00", "currency": "USD"}
            ]);
            c.equity = json!({"has_linked_loans": true, "currency": "USD", "as_of": "2026-12-24",
                "value": "462500.00", "owed": "284704.35", "equity": "177795.65",
                "owned_percent": "38", "loan_to_value_percent": "62",
                "loans": [{"account_id": "mortgage", "owed": "284704.35", "currency": "USD"}],
                "breakdown": null, "series": [
                    {"date": "2026-11-01", "value": "462500.00", "owed": "285630.77"},
                    {"date": "2026-12-24", "value": "462500.00", "owed": "284704.35"}]});
        });
        let equity = cards.read_with(vcx, |c, _| c.equity.clone());
        cards.update(vcx, |c, cx| {
            c.equity_plot.update(cx, |p, cx| p.set(&equity, cx))
        });
        vcx.run_until_parked();
        for s in [
            "asset-record",
            "asset-change",
            "asset-details",
            "asset-dispose",
            "asset-loan-0",
            "asset-unlink-0",
            "asset-link-choice",
            "equity-chart-plot",
        ] {
            assert!(vcx.debug_bounds(s).is_some(), "{s}");
        }
        click(vcx, "asset-dispose");
        assert_eq!(task(&cards, vcx), Some(Task::Dispose));
    }
}
