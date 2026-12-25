//! The payee field (DESIGN.md §17.3, §17.4 "Forms"; server #1591, L125): every field a person
//! types a payee into. A text field with the ledger's payees under it, asked for once typing
//! pauses; any name can be typed, the list only saves typing.
//!
//! - Typing opens the list; a payee the form opened with never does. Down opens it again.
//! - Nothing is picked until Down moves to a payee, so Enter on typed text keeps its meaning in
//!   the form. Up from the first payee goes back to the typed text.
//! - Enter or a click takes the payee; Tab takes the one moved to and goes on; Esc closes the
//!   list and keeps the text; leaving the field closes it.
//! - The answer to older text is dropped. A failed read lists nothing: the field still works.
//! - For assistive technology the field is an editable combo box; the focus stays in it, so the
//!   payee the person moved to is announced as a status ("Contoso Coffee, 1 of 3").
//!
//! The list is `gpui-component`'s ([`Input::list`]). The form keeps the `InputState`, as for any
//! text field, and reads the payee from it.
//!
//! ```ignore
//! // In the form's constructor, over the payee's InputState:
//! let payee = PayeeField::new(&input, backend.into(), &account_id, window, cx);
//! // Add transaction only: what taking a payee from the list does.
//! payee.on_choose(window, cx, |this, chosen, w, cx| this.payee_chosen(chosen, w, cx));
//! // In render:
//! Field::new("add-payee-field", "Payee").child(self.payee.element("add-payee", "Payee", cx))
//! ```

use crate::commands::FocusNext;
use crate::kit::field::tag;
use crate::kit::values::plural;
use crate::payees::{self, Payee, Source};
use gpui::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, Role, SharedString, Task, Window,
    div, prelude::*, px,
};
use gpui_component::IndexPath;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::list::{ListDelegate, ListEvent, ListItem, ListState};
use std::time::Duration;

/// The payees are asked for once typing pauses this long (the web's).
pub const PAUSE: Duration = Duration::from_millis(150);

/// The list under the field.
struct Payees {
    input: Entity<InputState>,
    source: Source,
    account: String,
    items: Vec<Payee>,
    /// The payee Down and Up moved to.
    active: Option<usize>,
    /// The list is on screen (it keeps its payees while closed, for Down to open it again).
    shown: bool,
    /// The payee last taken from the list.
    chosen: Option<Payee>,
    /// The read for another account.
    again: Task<()>,
}

impl Payees {
    /// What a screen reader hears of the list: how many payees, then the one moved to.
    fn spoken(&self) -> String {
        if !self.shown {
            return String::new();
        }
        let n = self.items.len();
        match self.active.and_then(|ix| Some((ix, self.items.get(ix)?))) {
            Some((ix, p)) => format!("{}, {} of {n}", p.payee, ix + 1),
            None if n > 0 => plural(n as i64, "payee", "payees"),
            None => String::new(),
        }
    }
}

impl ListDelegate for Payees {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let q = query.trim().to_string();
        if q.is_empty() {
            self.items.clear();
            self.shown = false;
            return Task::ready(());
        }
        let source = self.source.clone();
        let path = payees::path(&q, &self.account);
        // The list drops this task when the text changes again, and with it the older answer.
        cx.spawn_in(window, async move |list, cx| {
            // A payee moved to in the older list is not what Enter takes now.
            list.update_in(cx, |list, window, cx| {
                list.set_selected_index(None, window, cx)
            })
            .ok();
            cx.background_executor().timer(PAUSE).await;
            let answer = source.read(path).recv().await.ok().flatten();
            list.update_in(cx, |list, window, cx| {
                let payees = list.delegate_mut();
                payees.items = answer.as_ref().map(payees::parse).unwrap_or_default();
                payees.shown = payees.input.focus_handle(cx).is_focused(window);
                list.set_selected_index(None, window, cx);
                cx.notify();
            })
            .ok();
        })
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.items.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let name = SharedString::from(self.items.get(ix.row)?.payee.clone());
        let row = ix.row;
        Some(
            ListItem::new(row).accessibility_label(name.clone()).child(
                div()
                    .debug_selector(move || format!("payee-option-{row}"))
                    .truncate()
                    .child(name),
            ),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.active = ix.map(|ix| ix.row);
        self.shown |= self.active.is_some();
    }

    fn cancel(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) {
        self.active = None;
        self.shown = false;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(payee) = self
            .active
            .take()
            .and_then(|ix| self.items.get(ix).cloned())
        else {
            return;
        };
        self.items.clear();
        self.shown = false;
        self.input.update(cx, |input, cx| {
            input.replace_all(payee.payee.clone(), window, cx)
        });
        self.chosen = Some(payee);
    }
}

/// A payee's text field with its list. See the module's doc comment.
#[derive(Clone)]
pub struct PayeeField {
    input: Entity<InputState>,
    list: Entity<ListState<Payees>>,
}

impl PayeeField {
    /// `account` is the form's (its payees come first), by id or path; empty for none.
    pub fn new<T: 'static>(
        input: &Entity<InputState>,
        source: Source,
        account: &str,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let delegate = Payees {
            input: input.clone(),
            source,
            account: account.to_string(),
            items: Vec::new(),
            active: None,
            shown: false,
            chosen: None,
            again: Task::ready(()),
        };
        let list = cx.new(|cx| ListState::new(delegate, window, cx));
        // Leaving the field closes the list (the popup's own part), with nothing picked in it.
        let left = list.clone();
        cx.subscribe_in(input, window, move |_, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Blur) {
                left.update(cx, |list, cx| {
                    list.set_selected_index(None, window, cx);
                    list.delegate_mut().shown = false;
                    cx.notify();
                });
            }
        })
        .detach();
        PayeeField {
            input: input.clone(),
            list,
        }
    }

    /// The form's account changed: payees already listed are asked for again, since their order
    /// and categories are the account's.
    pub fn set_account(&self, account: &str, window: &mut Window, cx: &mut App) {
        let text = self.input.read(cx).value();
        self.list.update(cx, |list, cx| {
            let payees = list.delegate_mut();
            payees.account = account.to_string();
            if !payees.items.is_empty() {
                payees.again = payees.perform_search(&text, window, cx);
            }
        });
    }

    /// Run `f` when a payee is taken from the list, after its name is in the field.
    pub fn on_choose<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, &Payee, &mut Window, &mut Context<T>) + 'static,
    ) {
        cx.subscribe_in(&self.list, window, move |this, list, ev, window, cx| {
            if let ListEvent::Confirm(_) = ev
                && let Some(payee) = list.read(cx).delegate().chosen.clone()
            {
                f(this, &payee, window, cx);
            }
        })
        .detach();
    }

    /// The payees listed now (tests).
    pub fn listed(&self, cx: &App) -> Vec<String> {
        let items = &self.list.read(cx).delegate().items;
        items.iter().map(|p| p.payee.clone()).collect()
    }

    /// The field: `selector` its walkthrough name, `label` its accessible one.
    pub fn element(&self, selector: &str, label: &str, cx: &App) -> Div {
        let list = self.list.clone();
        tag(
            selector.to_string(),
            Input::new(&self.input)
                .list(&self.list)
                .role(Role::EditableComboBox)
                .aria_label(label.to_string()),
        )
        .w_full()
        .relative()
        // Tab takes the payee moved to, then moves on as it always does.
        .capture_action(move |_: &FocusNext, window, cx| {
            list.update(cx, |list, cx| {
                if let Some(ix) = list.selected_index() {
                    list.delegate_mut().confirm(false, window, cx);
                    cx.emit(ListEvent::Confirm(ix));
                }
            });
        })
        .child(
            div()
                .id(SharedString::from(format!("{selector}-list-status")))
                .role(Role::Status)
                .aria_label(self.list.read(cx).delegate().spoken())
                .absolute()
                .size(px(1.0)),
        )
    }

    /// What the field's status says (tests).
    pub fn spoken(&self, cx: &App) -> String {
        self.list.read(cx).delegate().spoken()
    }
}
