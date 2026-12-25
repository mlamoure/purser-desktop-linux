//! The page header (DESIGN.md §17.4 "Getting around", L80): every page's header has the same
//! parts in the same order — Back and Forward, where you are (a breadcrumb where there is a
//! parent), the page's facts, its menu, its one main action.
//!
//! ```ignore
//! use crate::kit::page_header::PageHeader;
//! PageHeader::new("Checking")
//!     .crumb("Accounts", Route::Accounts)
//!     .fact("Entered by hand")
//!     .fact_el(balance_element)
//!     .menu(account_options_button)
//!     .action(add_transaction_button)
//! ```
//!
//! A page that draws it says so in `Page::draws_header` (true), and the shell stops drawing its
//! own Back and Forward above that page. The buttons are the same on every desktop: on GNOME,
//! whose window has the app's header bar (§8), they stay in the page header rather than move to
//! the bar, so a person who changes desktops finds them in one place (L80).
//!
//! Back and Forward read the shell's history through [`NavState`] (the shell publishes it as a
//! global after every move) and send the `GoBack` and `GoForward` commands, so Alt+Left,
//! Alt+Right and the mouse's side buttons do exactly what the buttons do.

use crate::appearance::{hsla, tokens};
use crate::commands::{self, CommandId, GoBack, GoForward};
use crate::nav::Route;
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Global, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, rems,
};
use gpui_component::button::Button;
use gpui_component::{Disableable as _, Icon, Sizable as _};
use gpui_kit_assets::IconName;

/// Where Back and Forward go, as the shell last published it: the pages' titles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavState {
    pub back: Option<String>,
    pub forward: Option<String>,
}

impl Global for NavState {}

impl NavState {
    pub fn get(cx: &App) -> NavState {
        cx.try_global::<NavState>().cloned().unwrap_or_default()
    }
}

/// The Back and Forward buttons, switched off where there is nowhere to go. Their accessible
/// names say where they go ("Back to Spending"), with the key.
pub fn nav_buttons(cx: &App) -> impl IntoElement {
    let nav = NavState::get(cx);
    let button = |id: &str, icon: IconName, word: &str, to: Option<String>, command: CommandId| {
        let keys = commands::display_keys(commands::spec(command).keys);
        let name = match &to {
            Some(title) => format!("{word} to {title}"),
            None => word.to_string(),
        };
        // An enabled button gets an id of its own: assistive technology keeps the interfaces of
        // a button it first met switched off (§16).
        let id = if to.is_some() {
            id.to_string()
        } else {
            format!("{id}-off")
        };
        let b = Button::new(gpui::ElementId::Name(id.clone().into()))
            .icon(Icon::new(icon).small())
            .accessibility_id(SharedString::from(id.clone()))
            .accessibility_label(SharedString::from(format!("{name}, {keys}")))
            .tooltip(format!("{name} ({keys})"))
            .with_size(gpui_component::Size::Small)
            .disabled(to.is_none());
        // A toolbar's icon buttons: quiet, a fill on hover (§17.4).
        let b = crate::kit::controls::styled(b, crate::kit::controls::Kind::Quiet);
        let b = b.on_press(move |window, cx| {
            if command == CommandId::GoBack {
                window.dispatch_action(Box::new(GoBack), cx)
            } else {
                window.dispatch_action(Box::new(GoForward), cx)
            }
        });
        div()
            .flex_shrink_0()
            .debug_selector(move || id.clone())
            .child(b)
    };
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .child(button(
            "nav-back",
            IconName::ArrowLeft,
            "Back",
            nav.back,
            CommandId::GoBack,
        ))
        .child(button(
            "nav-forward",
            IconName::ArrowRight,
            "Forward",
            nav.forward,
            CommandId::GoForward,
        ))
}

/// A page's header. Build it in the page's `render` and add it as the first child.
#[derive(IntoElement)]
pub struct PageHeader {
    title: SharedString,
    crumbs: Vec<(SharedString, Route)>,
    icon: Option<AnyElement>,
    badges: Vec<AnyElement>,
    facts: Vec<AnyElement>,
    menu: Option<AnyElement>,
    action: Option<AnyElement>,
}

impl PageHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        PageHeader {
            title: title.into(),
            crumbs: Vec::new(),
            icon: None,
            badges: Vec::new(),
            facts: Vec::new(),
            menu: None,
            action: None,
        }
    }

    /// A parent of the page, outermost first: a link to it before the title ("Accounts ›").
    pub fn crumb(mut self, label: impl Into<SharedString>, route: Route) -> Self {
        self.crumbs.push((label.into(), route));
        self
    }

    /// An icon before the title (an account's type, which names itself on hover and focus).
    pub fn icon(mut self, el: impl IntoElement) -> Self {
        self.icon = Some(el.into_any_element());
        self
    }

    /// A badge or pill after the title ("hidden", "Brokerage").
    pub fn badge(mut self, el: impl IntoElement) -> Self {
        self.badges.push(el.into_any_element());
        self
    }

    /// A fact in words, in the line under the title.
    pub fn fact(mut self, words: impl Into<SharedString>) -> Self {
        let words: SharedString = words.into();
        self.facts.push(div().child(words).into_any_element());
        self
    }

    /// A fact that is an element of its own (one with a tooltip, a coloured figure).
    pub fn fact_el(mut self, el: impl IntoElement) -> Self {
        self.facts.push(el.into_any_element());
        self
    }

    /// The page's menu button (its "⋯" or "Account options").
    pub fn menu(mut self, el: impl IntoElement) -> Self {
        self.menu = Some(el.into_any_element());
        self
    }

    /// The page's one main action.
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.action = Some(el.into_any_element());
        self
    }
}

impl RenderOnce for PageHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let mut facts = Vec::new();
        for (i, f) in self.facts.into_iter().enumerate() {
            if i > 0 {
                facts.push(div().child("·").into_any_element());
            }
            facts.push(f);
        }
        let crumbs = self
            .crumbs
            .into_iter()
            .enumerate()
            .map(|(i, (label, route))| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(ui::on_press(
                        // A parent page: a link, it goes somewhere (§17.4).
                        crate::kit::controls::link(SharedString::from(format!("crumb-{i}")), label),
                        move |w, cx| crate::shell::navigate(route.clone(), w, cx),
                    ))
                    .child(div().text_color(hsla(t.text_secondary)).child("›"))
            });
        div()
            .id("page-header")
            .debug_selector(|| "page-header".into())
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            // Back and Forward with the title and its facts, never parted: together they take the
            // width they need on one line (up to the whole row) before the menu and the main
            // action, which wrap under them when both do not fit, so a long line of facts never
            // squeezes into the title's least width; past the row's width the facts wrap.
            .child(
                div()
                    .flex_grow(1.0)
                    .flex_shrink_0()
                    .max_w_full()
                    .min_w(rems(16.0))
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(div().flex_shrink_0().pt(rems(0.25)).child(nav_buttons(cx)))
                    .child(
                        // Its own width (basis auto), so the pair asks for the facts' line.
                        div()
                            .flex_grow(1.0)
                            .flex_shrink(1.0)
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .children(crumbs)
                                    .children(self.icon)
                                    .child(
                                        ui::heading("page-title", 1, self.title)
                                            .text_xl()
                                            .font_weight(gpui::FontWeight::BOLD),
                                    )
                                    .children(self.badges),
                            )
                            .when(!facts.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("page-facts")
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .text_sm()
                                        .text_color(hsla(t.text_secondary))
                                        .children(facts),
                                )
                            }),
                    ),
            )
            .children(self.menu)
            .children(self.action)
    }
}
