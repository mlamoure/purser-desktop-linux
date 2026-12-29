//! Your account, Users, API tokens and Signed-in devices (Settings; the web's
//! `pages/settings/YourAccount.tsx`, `Users.tsx`, `Tokens.tsx`, `SignedInDevices.tsx`).
//!
//! Each list is a `kit::table` with times in words and a row menu (its "⋯", a right-click, Enter,
//! the Menu key); every form is in the side sheet; what cannot be undone asks first. One-time
//! secrets (a new token, a one-time code) are shown once, on the page, and never enter the read
//! cache, the agent's context, the logs or the clipboard without the person's Copy.
mod qr;
pub(crate) mod rows;
mod words;

use crate::{
    appearance::{hsla, tokens},
    commands::{
        AddItem, CommandId, CopyRows, Dismiss, EditItem, OpenItem, OpenMenu, SelectFirst,
        SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
    },
    kit::{
        controls::{self, Kind, Tone},
        dialog::Confirm,
        field::{Choice, Field, Opt, segmented, tag},
        layout,
        menu::{Item, Menu},
        notice::{self, Notice},
        sheet::{Return, Sheet},
        table::{Column, Row, Table},
        values,
    },
    nav::Route,
    net::NetError,
    pages::{Page, ViewState},
    shell::{self, agent_panel::Anchor, state::AppState},
    ui::{self, PressExt as _},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, Render, Role, ScrollHandle,
    SharedString, Window, div, prelude::*, rems,
};
use gpui_component::{
    checkbox::Checkbox,
    input::{Input, InputState},
};
use reqwest::Method;
use serde_json::{Value, json};
use std::rc::Rc;
use words::{Issued, Why};

/// Which of the four sections this page shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    Account,
    Users,
    Tokens,
    Devices,
}

impl Section {
    fn of(section: &str) -> Self {
        match section {
            "security" => Section::Account,
            "users" => Section::Users,
            "agents/devices" => Section::Devices,
            _ => Section::Tokens,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Section::Account => "Your account",
            Section::Users => "Users",
            Section::Tokens => "API tokens",
            Section::Devices => "Signed-in devices",
        }
    }
}

/// A row menu's items.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    ChangePassword,
    Reset,
    Disable,
    Enable,
    Unlink,
    Replace,
    Revoke,
    Rename,
    SignOut,
    Copy,
}

/// The form in the side sheet.
enum Form {
    Password {
        current: Entity<InputState>,
        new: Entity<InputState>,
        again: Entity<InputState>,
    },
    User {
        email: Entity<InputState>,
        name: Entity<InputState>,
        admin: bool,
        sso: bool,
    },
    Token {
        name: Entity<InputState>,
        replaces: Choice,
        scopes: [bool; 3],
        expiry: &'static str,
    },
    Rename {
        id: String,
        name: Entity<InputState>,
    },
}

/// What happens after a confirmed action succeeds.
#[derive(Clone)]
enum Then {
    Reset(String),
    Disabled(String),
    Enabled(String),
    Done(&'static str),
    SignOutHere,
}

/// A question before an action that cannot be undone.
#[derive(Clone)]
struct Pending {
    words: String,
    action: &'static str,
    method: Method,
    path: String,
    then: Then,
}

/// A result or an error, said above the list.
struct Banner {
    kind: notice::Kind,
    words: String,
    details: String,
}

/// The view Back and Forward bring back.
struct AccessView {
    focused: usize,
    expired: bool,
}

pub struct AccessPage {
    state: Entity<AppState>,
    section: String,
    kind: Section,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    sheet_return: Return,
    confirm_cancel: FocusHandle,
    scroll: ScrollHandle,
    grant: std::sync::Weak<crate::grant::Grant>,
    me: Value,
    rows: Vec<Value>,
    mcp_url: Option<String>,
    link: Option<Value>,
    loading: bool,
    loaded: bool,
    busy: bool,
    generation: u64,
    expired: bool,
    focused: usize,
    anchors: rows::Anchors,
    menu: Option<(usize, Menu<Entry>)>,
    form: Option<Form>,
    form_error: Option<String>,
    confirm: Option<Pending>,
    banner: Option<Banner>,
    issued: Option<Issued>,
    minted: Option<String>,
    client: &'static str,
}

impl Focusable for AccessPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for AccessPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: self.section.clone(),
        }
    }

    fn draws_header(&self) -> bool {
        self.add_label().is_some()
    }

    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }

    fn commands(&self) -> &'static [CommandId] {
        if self.add_label().is_some() {
            &[CommandId::AddItem, CommandId::OpenMenu, CommandId::CopyRows]
        } else if self.kind == Section::Account {
            &[]
        } else {
            &[CommandId::OpenMenu, CommandId::CopyRows]
        }
    }

    fn add_label(&self) -> Option<&'static str> {
        match self.kind {
            Section::Users => Some("Add user"),
            Section::Tokens if self.admin() => Some("Create API token"),
            _ => None,
        }
    }

    fn run_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if id == CommandId::AddItem && self.add_label().is_some() {
            self.add(window, cx);
            return true;
        }
        false
    }

    fn hints(&self) -> &'static [CommandId] {
        match self.kind {
            Section::Account => &[],
            Section::Users => &[
                CommandId::SelectNext,
                CommandId::OpenItem,
                CommandId::AddItem,
            ],
            _ => &[CommandId::SelectNext, CommandId::OpenItem],
        }
    }

    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(AccessView {
            focused: self.focused,
            expired: self.expired,
        }))
    }

    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = view.take::<AccessView>() {
            self.focused = v.focused;
            if v.expired != self.expired {
                self.expired = v.expired;
                self.load(cx);
            }
            cx.notify();
        }
    }
}

impl AccessPage {
    pub fn new(
        state: Entity<AppState>,
        section: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |this, state, cx| {
            let grant = state
                .read(cx)
                .api
                .as_ref()
                .map(std::sync::Arc::downgrade)
                .unwrap_or_default();
            if !this.grant.ptr_eq(&grant) {
                this.grant = grant;
                this.load(cx);
            }
        })
        .detach();
        let grant = state
            .read(cx)
            .api
            .as_ref()
            .map(std::sync::Arc::downgrade)
            .unwrap_or_default();
        let kind = Section::of(&section);
        let mut page = Self {
            state,
            section,
            kind,
            focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            sheet_return: Return::default(),
            confirm_cancel: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            grant,
            me: Value::Null,
            rows: Vec::new(),
            mcp_url: None,
            link: None,
            loading: false,
            loaded: false,
            busy: false,
            generation: 0,
            expired: false,
            focused: 0,
            anchors: rows::Anchors::default(),
            menu: None,
            form: None,
            form_error: None,
            confirm: None,
            banner: None,
            issued: None,
            minted: None,
            client: words::CLIENTS[0].0,
        };
        page.load(cx);
        page
    }

    fn admin(&self) -> bool {
        self.me["scopes"]
            .as_array()
            .is_some_and(|s| s.iter().any(|v| v == "admin"))
    }

    fn my_id(&self) -> &str {
        self.me["user"]["id"].as_str().unwrap_or_default()
    }

    /// Read the section: who I am, its list, and what the list needs beside it (the MCP address
    /// for a new token's setup, the link for Connect a device).
    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let Some(api) = self.state.read(cx).api.clone() else {
            self.loading = false;
            cx.notify();
            return;
        };
        self.loading = true;
        cx.notify();
        let kind = self.kind;
        let expired = self.expired;
        let rx = crate::net::spawn(async move {
            let me = api.get_json::<Value>("/auth/me").await?;
            let admin = me["scopes"]
                .as_array()
                .is_some_and(|s| s.iter().any(|v| v == "admin"));
            let list = match kind {
                Section::Account => Value::Null,
                Section::Users => api.get_json::<Value>("/users").await?,
                Section::Devices => api.get_json::<Value>("/oauth/grants").await?,
                Section::Tokens if expired => {
                    api.get_json::<Value>("/tokens?include_expired=true")
                        .await?
                }
                Section::Tokens => api.get_json::<Value>("/tokens").await?,
            };
            // Beside the list: a failure here leaves the list as it is.
            let extra = match kind {
                Section::Tokens if admin => api.get_json::<Value>("/config/network").await.ok(),
                Section::Devices => api.get_json::<Value>("/connect").await.ok(),
                _ => None,
            };
            Ok::<_, NetError>((me, list, extra))
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                if p.generation != generation {
                    return;
                }
                p.loading = false;
                match result {
                    Ok((me, list, extra)) => {
                        p.loaded = true;
                        p.me = me;
                        p.set_rows(list);
                        match p.kind {
                            Section::Tokens => {
                                p.mcp_url = extra
                                    .as_ref()
                                    .and_then(|n| n["mcp_url"].as_str())
                                    .map(String::from)
                            }
                            Section::Devices => p.link = extra,
                            _ => {}
                        }
                    }
                    Err(e) => {
                        let (words, details) = notice::error_sentence(&e);
                        p.banner = Some(Banner {
                            kind: notice::Kind::Error,
                            words,
                            details,
                        });
                        p.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_rows(&mut self, list: Value) {
        let all = list.as_array().cloned().unwrap_or_default();
        self.rows = match self.kind {
            // Browser and app sign-ins are Signed-in devices.
            Section::Tokens => all.into_iter().filter(|t| t["kind"] == "api").collect(),
            _ => all,
        };
        self.focused = self.focused.min(self.rows.len().saturating_sub(1));
    }

    /// Send a write; `password` marks one whose refusal must never show the server's text.
    fn send(
        &mut self,
        method: Method,
        path: String,
        body: Option<Value>,
        password: bool,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        if self.busy {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            self.form_error = Some("Sign in to manage access.".into());
            cx.notify();
            return;
        };
        self.busy = true;
        self.form_error = None;
        let generation = self.generation;
        let in_form = self.form.is_some();
        let rx =
            crate::net::spawn(async move { api.send_json(method, &path, body.as_ref()).await });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                p.busy = false;
                if p.generation != generation && !in_form {
                    return;
                }
                match result {
                    Ok(v) => done(p, v, cx),
                    Err(e) => {
                        let (words, details) = if password {
                            (words::access_problem(&e, true).to_string(), String::new())
                        } else {
                            notice::error_sentence(&e)
                        };
                        if p.form.is_some() {
                            p.form_error = Some(words);
                        } else {
                            p.banner = Some(Banner {
                                kind: notice::Kind::Error,
                                words,
                                details,
                            });
                        }
                        p.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ---- the sheet ------------------------------------------------------------------------------

    fn input(
        masked: bool,
        value: &str,
        placeholder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let value = value.to_string();
        let placeholder = placeholder.to_string();
        cx.new(|cx| {
            let mut i = InputState::new(w, cx)
                .masked(masked)
                .placeholder(placeholder);
            i.set_value(value, w, cx);
            i
        })
    }

    fn open_form(&mut self, form: Form, w: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(w, cx);
        self.sheet_return.remember(w, cx);
        let first = match &form {
            Form::Password { current, .. } => current.focus_handle(cx),
            Form::User { email, .. } => email.focus_handle(cx),
            Form::Token { name, .. } => name.focus_handle(cx),
            Form::Rename { name, .. } => name.focus_handle(cx),
        };
        self.form = Some(form);
        self.form_error = None;
        w.focus(&first, cx);
        cx.notify();
    }

    fn close_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.take().is_some() {
            self.form_error = None;
            self.sheet_return.restore(&self.focus, w, cx);
            cx.notify();
        }
    }

    /// The page's main action: Add user…, or Create API token….
    fn add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.kind {
            Section::Users => {
                let form = Form::User {
                    email: Self::input(false, "", "kim@example.com", w, cx),
                    name: Self::input(false, "", "Kim", w, cx),
                    admin: false,
                    sso: false,
                };
                self.open_form(form, w, cx);
            }
            Section::Tokens if self.admin() => self.token_form(None, w, cx),
            _ => {}
        }
    }

    fn token_form(&mut self, replaces: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let mut options = vec![Opt::new("", "New integration")];
        options.extend(self.rows.iter().map(|t| {
            Opt::new(
                text(t, "id"),
                format!("Replace credential for {}", text(t, "name")),
            )
        }));
        let replaces = Choice::new(
            options,
            replaces.as_deref().unwrap_or(""),
            false,
            w,
            cx,
            |_, _, _, cx| cx.notify(),
        );
        let form = Form::Token {
            name: Self::input(false, "", "my-agent", w, cx),
            replaces,
            scopes: [true, true, false],
            expiry: "never",
        };
        self.open_form(form, w, cx);
    }

    /// The sheet's Save.
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let value = |i: &Entity<InputState>| i.read(cx).value().to_string();
        match form {
            Form::Password {
                current,
                new,
                again,
            } => {
                let (c, n, a) = (value(current), value(new), value(again));
                if let Some(hint) = words::password_hint(&c, &n, &a) {
                    self.form_error = Some(hint.into());
                    cx.notify();
                    return;
                }
                let body = json!({"current_password": c, "new_password": n});
                self.send(
                    Method::POST,
                    "/auth/password".into(),
                    Some(body),
                    true,
                    cx,
                    |p, v, cx| {
                        // Every sign-in ends; this app signs in again (the server keeps no app session).
                        let ended = v["sessions_ended"].as_u64().unwrap_or(0);
                        log::info!("{}", words::password_changed(ended));
                        p.form = None;
                        p.state.update(cx, |s, cx| s.sign_out(cx));
                    },
                );
            }
            Form::User {
                email,
                name,
                admin,
                sso,
            } => {
                let address = value(email).trim().to_string();
                if address.is_empty() {
                    self.form_error = Some("Enter an email address.".into());
                    cx.notify();
                    return;
                }
                let display = value(name).trim().to_string();
                let body = json!({
                    "email": address,
                    "display_name": (!display.is_empty()).then_some(display),
                    "role": if *admin { "admin" } else { "member" },
                    "sso_only": sso,
                });
                self.send(
                    Method::POST,
                    "/users".into(),
                    Some(body),
                    false,
                    cx,
                    move |p, v, cx| {
                        p.form = None;
                        p.issued = Issued::from_answer(&v, &address, Why::Added);
                        if p.issued.is_none() {
                            p.success(format!("Added {address}. They sign in through SSO."));
                        }
                        p.load(cx);
                    },
                );
                let _ = w;
            }
            Form::Token {
                name,
                replaces,
                scopes,
                expiry,
            } => {
                let token_name = value(name).trim().to_string();
                let chosen: Vec<&str> = words::SCOPES
                    .iter()
                    .zip(scopes)
                    .filter_map(|((s, _), on)| on.then_some(*s))
                    .collect();
                if let Some(hint) = words::token_hint(&token_name, &chosen) {
                    self.form_error = Some(hint.into());
                    cx.notify();
                    return;
                }
                let mut body = json!({"name": token_name, "scopes": chosen});
                if let Some(at) = words::expires_at(expiry, crate::agent::time::now()) {
                    body["expires_at"] = json!(at);
                }
                if let Some(id) = replaces.value(cx).filter(|v| !v.is_empty()) {
                    body["replaces_token_id"] = json!(id);
                }
                self.send(
                    Method::POST,
                    "/tokens".into(),
                    Some(body),
                    false,
                    cx,
                    |p, v, cx| {
                        p.form = None;
                        p.minted = v["token"].as_str().map(String::from);
                        p.load(cx);
                    },
                );
            }
            Form::Rename { id, name } => {
                let device = value(name).trim().to_string();
                if device.is_empty() {
                    self.form_error = Some("Enter a name for the device.".into());
                    cx.notify();
                    return;
                }
                let path = format!("/oauth/grants/{}", encode(id));
                self.send(
                    Method::PATCH,
                    path,
                    Some(json!({"device_name": device})),
                    false,
                    cx,
                    |p, _, cx| {
                        p.form = None;
                        p.success("Renamed.".into());
                        p.load(cx);
                    },
                );
            }
        }
        if self.form.is_none() {
            self.sheet_return.restore(&self.focus, w, cx);
        }
    }

    fn success(&mut self, words: String) {
        self.banner = Some(Banner {
            kind: notice::Kind::Success,
            words,
            details: String::new(),
        });
    }

    // ---- rows, menus and confirmations -----------------------------------------------------------

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.focused = ix.min(self.rows.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.focused);
        cx.notify();
    }

    fn row_name(&self, v: &Value) -> String {
        match self.kind {
            Section::Users => text(v, "email").into(),
            Section::Tokens => text(v, "name").into(),
            _ => text(v, "device_name").into(),
        }
    }

    fn entries(&self, v: &Value) -> Vec<Item<Entry>> {
        let mut items = Vec::new();
        let copy = Item::new(Entry::Copy, "copy", "Copy").key(crate::commands::display_keys(
            crate::commands::spec(CommandId::CopyRows).keys,
        ));
        match self.kind {
            // A disabled user has nothing to reset or unlink until they are enabled.
            Section::Users if words::disabled(v) => {
                items.push(Item::new(Entry::Enable, "enable", "Enable…"));
                items.push(copy);
            }
            Section::Users => {
                let mine = text(v, "id") == self.my_id();
                if v["has_password"] == true && mine {
                    items.push(Item::new(
                        Entry::ChangePassword,
                        "change-password",
                        "Change password…",
                    ));
                } else if v["has_password"] == true {
                    items.push(Item::new(Entry::Reset, "reset", "Reset password…"));
                }
                items.push(copy);
                if v["has_oidc"] == true {
                    items.push(
                        Item::new(Entry::Unlink, "unlink", "Unlink SSO…")
                            .hint(
                                v["oidc_issuer"]
                                    .as_str()
                                    .map(|i| format!("Linked through {i}")),
                            )
                            .destructive(),
                    );
                }
                // Nobody can disable their own account.
                if words::can_disable(v) && !self.my_id().is_empty() && !mine {
                    items.push(Item::new(Entry::Disable, "disable", "Disable…").destructive());
                }
            }
            Section::Tokens => {
                if self.admin() {
                    items.push(Item::new(Entry::Replace, "replace", "Replace credential…"));
                }
                items.push(copy);
                items.push(Item::new(Entry::Revoke, "revoke", "Revoke…").destructive());
            }
            Section::Devices => {
                items.push(Item::new(Entry::Rename, "rename", "Rename…").key(
                    crate::commands::display_keys(crate::commands::spec(CommandId::EditItem).keys),
                ));
                items.push(copy);
                items.push(Item::new(Entry::SignOut, "sign-out", "Sign out…").destructive());
            }
            Section::Account => {}
        }
        items
    }

    fn open_menu(
        &mut self,
        ix: usize,
        at: Option<crate::kit::menu::At>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self.rows.get(ix).cloned() else {
            return;
        };
        self.focused = ix;
        let at = at.unwrap_or_else(|| self.anchors.below(ix, Default::default()));
        let menu = Menu::open(self.entries(&v), at, w, cx).named(
            "row-menu",
            format!("More actions for {}", self.row_name(&v)),
        );
        self.menu = Some((ix, menu));
        cx.notify();
    }

    fn close_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, m)) = self.menu.take() {
            m.close(&self.focus, w, cx);
            cx.notify();
        }
    }

    fn choose(&mut self, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.menu.as_ref().map(|(ix, _)| *ix) else {
            return;
        };
        self.close_menu(w, cx);
        self.act(ix, entry, w, cx);
    }

    fn act(&mut self, ix: usize, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.rows.get(ix).cloned() else {
            return;
        };
        let id = encode(text(&v, "id"));
        let ask = |words: String, action, method, path, then| Pending {
            words,
            action,
            method,
            path,
            then,
        };
        let pending = match entry {
            Entry::Copy => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.row_text(ix)));
                return;
            }
            Entry::ChangePassword => {
                shell::navigate(
                    Route::Settings {
                        section: "security".into(),
                    },
                    w,
                    cx,
                );
                return;
            }
            Entry::Replace => {
                self.token_form(Some(text(&v, "id").into()), w, cx);
                return;
            }
            Entry::Rename => {
                let form = Form::Rename {
                    id: text(&v, "id").into(),
                    name: Self::input(false, text(&v, "device_name"), "Laptop", w, cx),
                };
                self.open_form(form, w, cx);
                return;
            }
            Entry::Reset => ask(
                words::reset_prompt(text(&v, "email")),
                "Reset password",
                Method::POST,
                format!("/users/{id}/password-reset"),
                Then::Reset(text(&v, "email").into()),
            ),
            Entry::Disable => ask(
                words::disable_prompt(&v),
                "Disable",
                Method::POST,
                format!("/users/{id}/disable"),
                Then::Disabled(text(&v, "email").into()),
            ),
            Entry::Enable => ask(
                words::enable_prompt(&v),
                "Enable",
                Method::POST,
                format!("/users/{id}/enable"),
                Then::Enabled(text(&v, "email").into()),
            ),
            Entry::Unlink => ask(
                words::unlink_prompt(text(&v, "email")),
                "Unlink SSO",
                Method::DELETE,
                format!("/users/{id}/oidc"),
                Then::Done("SSO unlinked."),
            ),
            Entry::Revoke => ask(
                words::revoke_token_prompt(text(&v, "name")),
                "Revoke",
                Method::DELETE,
                format!("/tokens/{id}"),
                Then::Done("Token revoked."),
            ),
            Entry::SignOut => ask(
                words::sign_out_prompt(&v, self.admin()),
                "Sign out",
                Method::DELETE,
                format!("/oauth/grants/{id}"),
                if v["is_current"] == true {
                    Then::SignOutHere
                } else {
                    Then::Done("Signed out.")
                },
            ),
        };
        self.confirm = Some(pending);
        w.focus(&self.confirm_cancel, cx);
        cx.notify();
    }

    fn answered(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.confirm.take() else { return };
        w.focus(&self.focus, cx);
        cx.notify();
        if !yes {
            return;
        }
        let password = matches!(p.then, Then::Reset(_));
        let then = p.then.clone();
        self.send(p.method, p.path, None, password, cx, move |page, v, cx| {
            match then {
                Then::Reset(email) => page.issued = Issued::from_answer(&v, &email, Why::Reset),
                Then::Enabled(email) => page.issued = Issued::from_answer(&v, &email, Why::Enabled),
                // Disabling ends a code still on show.
                Then::Disabled(email) => {
                    page.issued = page.issued.take().filter(|i| i.email != email)
                }
                Then::Done(words) => page.success(words.into()),
                Then::SignOutHere => {
                    page.state.update(cx, |s, cx| s.sign_out(cx));
                    return;
                }
            }
            page.load(cx);
        });
    }

    /// Row `ix` as the table shows it, its cells separated by tabs (Ctrl+C, the menu's Copy).
    fn row_text(&self, ix: usize) -> String {
        let Some(v) = self.rows.get(ix) else {
            return String::new();
        };
        self.cells(v, crate::agent::time::now())
            .into_iter()
            .map(|c| c.replace(['\t', '\n'], " "))
            .collect::<Vec<_>>()
            .join("\t")
    }

    /// A row's cells in words, in the table's column order.
    fn cells(&self, v: &Value, now: i64) -> Vec<String> {
        match self.kind {
            Section::Users => vec![
                text(v, "email").into(),
                v["display_name"].as_str().unwrap_or(values::MISSING).into(),
                words::role(text(v, "role")).into(),
                words::sign_in(v, now).join(", "),
                date_of(text(v, "created_at")),
            ],
            Section::Tokens => vec![
                text(v, "name").into(),
                scopes_words(v),
                date_of(text(v, "created_at")),
                words::ago(v["last_used_at"].as_str(), now),
                v["expires_at"]
                    .as_str()
                    .map(date_of)
                    .unwrap_or_else(|| "Never".into()),
            ],
            Section::Devices => {
                let mut c = vec![
                    text(v, "device_name").to_string(),
                    text(v, "client_name").to_string(),
                ];
                if self.admin() {
                    c.push(text(v, "user_email").into());
                }
                c.push(date_of(text(v, "created_at")));
                c.push(words::ago(v["last_used_at"].as_str(), now));
                c
            }
            Section::Account => Vec::new(),
        }
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

/// A server timestamp on the clock in the desktop's time zone ("Today 9:42 PM"), or "Never":
/// the administration pages' one way to write a time.
pub(crate) fn words_clock(ts: Option<&str>, now: i64) -> String {
    words::clock(ts, now)
}

fn encode(id: &str) -> String {
    url::form_urlencoded::byte_serialize(id.as_bytes()).collect()
}

/// A server timestamp's day in words ("Dec 24, 2026").
fn date_of(ts: &str) -> String {
    values::date(ts.get(..10).unwrap_or(ts))
}

fn scopes_words(v: &Value) -> String {
    v["scopes"]
        .as_array()
        .map(|s| {
            s.iter()
                .filter_map(Value::as_str)
                .map(values::humanize)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

// ---- drawing ----------------------------------------------------------------------------------

impl AccessPage {
    /// The section's header from the Settings layout with this page's main action, and the
    /// section's tabs (L102); only a page with a main action draws it, else the layout does.
    fn header(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let label = self.add_label()?;
        let button = tag(
            "access-add",
            controls::command(
                "access-add",
                &format!("{label}…"),
                CommandId::AddItem,
                Kind::Main,
            )
            .on_press(ui::pressed(cx, |this, w, cx| this.add(w, cx))),
        );
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(crate::pages::settings::header(&self.section, window).action(button))
                .children(crate::pages::settings::tabs(&self.section, &[], cx)),
        )
    }

    /// Users in a section too narrow for its five columns: the name sits under the email and the sign-in under the role, so
    /// the pills stay whole and the email readable.
    fn stacked(&self, window: &Window) -> bool {
        self.kind == Section::Users && crate::pages::settings::section_rems(window) < 50.
    }

    fn columns(&self, stacked: bool) -> Vec<Column> {
        match self.kind {
            Section::Users if stacked => vec![
                Column::fill("email", "Email"),
                Column::whole("role", "Role", rems(9.)),
                Column::date("created", "Added"),
            ],
            Section::Users => vec![
                Column::fill("email", "Email"),
                Column::words("name", "Name", rems(10.)),
                // The pills are never cut: the email and the name give way first.
                Column::whole("role", "Role", rems(7.5)),
                Column::whole("sign-in", "Signs in with", rems(9.)),
                Column::date("created", "Added"),
            ],
            Section::Tokens => vec![
                Column::fill("name", "Name"),
                Column::words("scopes", "Scopes", rems(10.)),
                Column::date("created", "Created"),
                Column::words("used", "Last used", rems(9.)),
                Column::words("expires", "Expires", rems(11.)),
            ],
            _ => {
                let mut c = vec![
                    Column::fill("device", "Device"),
                    Column::words("app", "App", rems(9.)),
                ];
                if self.admin() {
                    c.push(Column::words("user", "User", rems(11.)));
                }
                c.push(Column::date("created", "Signed in"));
                c.push(Column::words("used", "Last used", rems(10.)));
                c
            }
        }
    }

    fn table(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = crate::agent::time::now();
        let t = tokens(cx);
        let focused_here = self.focus.contains_focused(window, cx);
        let stacked = self.stacked(window);
        let mut rows = Vec::with_capacity(self.rows.len());
        for (ix, v) in self.rows.iter().enumerate() {
            let cells = self.cells(v, now);
            let name = self.row_name(v);
            let mut row = Row::item(format!("r{ix}"), cells.join(", "));
            let mut drawn = Vec::with_capacity(cells.len());
            for (c, words) in cells.into_iter().enumerate() {
                let cell: AnyElement = match (self.kind, c) {
                    (Section::Users, 2) => controls::state_pill(
                        words,
                        if v["role"] == "admin" {
                            Tone::Positive
                        } else {
                            Tone::Neutral
                        },
                        cx,
                    )
                    .into_any_element(),
                    (Section::Users, 3) => {
                        let hint = words::sign_in_hint(v, now);
                        let pill = v["password_reset_expires_at"].is_string();
                        div()
                            .id(SharedString::from(format!("sign-in-{ix}")))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .overflow_hidden()
                            .children(words::sign_in(v, now).into_iter().map(|w| {
                                let tone = if words::disabled(v) {
                                    Tone::Negative
                                } else if pill && w.starts_with("Code") {
                                    Tone::Warning
                                } else {
                                    Tone::Neutral
                                };
                                controls::state_pill(w, tone, cx)
                            }))
                            .when_some(hint, |d, h| {
                                d.tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(h.clone()).build(w, cx)
                                })
                            })
                            .into_any_element()
                    }
                    (Section::Tokens, 4) if words::past(v["expires_at"].as_str(), now) => div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(words)
                        .child(controls::state_pill("Expired", Tone::Negative, cx))
                        .into_any_element(),
                    (Section::Devices, 0) if v["is_current"] == true => div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .child(
                            div()
                                .min_w(rems(4.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(words),
                        )
                        .child(controls::state_pill("This device", Tone::Positive, cx))
                        .into_any_element(),
                    _ => div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(words)
                        .into_any_element(),
                };
                drawn.push(cell);
            }
            let mut drawn = drawn.into_iter();
            while let Some(cell) = drawn.next() {
                // Stacked: the name under the email, the sign-in under the role.
                let under = if stacked { drawn.next() } else { None };
                row = match under {
                    Some(under) => row.cell(
                        div().min_w_0().flex().flex_col().gap_1().child(cell).child(
                            div()
                                .debug_selector(move || format!("row-{ix}-under"))
                                .text_sm()
                                .text_color(hsla(t.text_secondary))
                                .child(under),
                        ),
                    ),
                    None => row.cell(cell),
                };
            }
            let anchors = self.anchors.clone();
            row = row
                .end(anchors.more(
                    format!("row-{ix}-more"),
                    ix,
                    &name,
                    cx,
                    |this, ix, w, cx| this.open_menu(ix, None, w, cx),
                ))
                .on_press(Rc::new(ui::pressed(cx, move |this, w, cx| {
                    w.focus(&this.focus, cx);
                    this.select(ix, cx);
                })))
                .on_focus(Rc::new(ui::pressed(cx, move |this, w, cx| {
                    w.focus(&this.focus, cx);
                    this.select(ix, cx);
                })))
                .on_menu(Rc::new({
                    let this = cx.entity().downgrade();
                    move |at, w, cx| {
                        this.update(cx, |this, cx| {
                            w.focus(&this.focus, cx);
                            this.open_menu(ix, Some(crate::kit::menu::At::Pointer(at)), w, cx)
                        })
                        .ok();
                    }
                }));
            rows.push(row);
        }
        let empty = match (self.kind, self.loading, self.loaded) {
            (_, true, false) => "Loading…",
            (_, false, false) if self.state.read(cx).api.is_some() => {
                "This list could not be read."
            }
            (_, false, false) => "Sign in to manage access.",
            (Section::Users, ..) => words::NO_USERS,
            (Section::Tokens, ..) => words::NO_TOKENS,
            _ => words::NO_DEVICES,
        };
        Table::new("access-list", self.kind.title(), self.columns(stacked))
            .rows(rows)
            .focused((!self.rows.is_empty()).then_some(self.focused))
            .track_focus(&self.focus)
            .row_selector("access-row")
            .end_width(rems(2.5))
            .empty(empty)
            .render(window, cx)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.select(rows::moved(this.focused, 1, this.rows.len()), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select(rows::moved(this.focused, -1, this.rows.len()), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| {
                this.select(rows::moved(this.focused, 10, this.rows.len()), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
                this.select(rows::moved(this.focused, -10, this.rows.len()), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(
                cx.listener(|this, _: &OpenItem, w, cx| this.open_menu(this.focused, None, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenMenu, w, cx| this.open_menu(this.focused, None, w, cx)),
            )
            .on_action(cx.listener(|this, _: &CopyRows, _, cx| {
                if !this.rows.is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        this.row_text(this.focused),
                    ));
                }
            }))
            .on_action(cx.listener(|this, _: &EditItem, w, cx| {
                if this.kind == Section::Devices {
                    this.act(this.focused, Entry::Rename, w, cx)
                }
            }))
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(focused_here, cx))
            .bg(hsla(t.surface))
            .into_any_element()
    }

    /// The code to hand over, shown once (the web's `CodePanel`).
    fn issued_panel(&self, issued: &Issued, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let now = crate::agent::time::now();
        ui::surface(cx)
            .id("issued-code")
            .role(Role::Status)
            .aria_label(issued.title())
            .max_w(layout::READING_WIDTH)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(issued.title()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(rows::code("issued-code-text", issued.code.clone(), cx).text_base())
                    .child(rows::copy(
                        "copy-code",
                        "Copy code",
                        issued.code.clone(),
                        cx,
                        |_, _| {},
                    )),
            )
            .child(div().text_sm().child(issued.what_happened()))
            .child(rows::help(issued.how_long(now), cx))
            .child(div().flex().child(tag(
                "issued-done",
                controls::button("issued-done", "Done", Kind::Standard).on_press(ui::pressed(
                    cx,
                    |this, _, cx| {
                        this.issued = None;
                        cx.notify();
                    },
                )),
            )))
    }

    /// A token just created: copy it now, and the setup for each agent client.
    fn minted_panel(&self, token: &str, cx: &mut Context<Self>) -> Div {
        let mut panel = ui::surface(cx)
            .max_w(layout::READING_WIDTH)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Copy it now — shown exactly once:"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(rows::code("minted-token", token.to_string(), cx))
                    .child(rows::copy(
                        "copy-token",
                        "Copy token",
                        token.to_string(),
                        cx,
                        |_, _| {},
                    )),
            );
        match &self.mcp_url {
            Some(url) => {
                let options: Vec<(&'static str, &str)> = words::CLIENTS.to_vec();
                panel = panel
                    .child(
                        div()
                            .pt_2()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Connect an agent with it:"),
                    )
                    .child(controls::tabs(
                        "client",
                        &options,
                        self.client,
                        controls::chosen(cx, |this: &mut Self, c, _, cx| {
                            this.client = c;
                            cx.notify();
                        }),
                    ));
                let setup = words::setup(self.client, url, token);
                for (i, (what, snippet)) in setup.steps.into_iter().enumerate() {
                    panel = panel.child(div().text_sm().child(what));
                    if let Some((title, url)) = words::guide(self.client).filter(|_| i == 0) {
                        panel = panel.child(div().flex().child(ui::on_press(
                            controls::link("setup-guide", title),
                            move |_, cx| cx.open_url(url),
                        )));
                    }
                    if let Some(s) = snippet {
                        panel = panel
                            .child(rows::code(&format!("setup-{i}"), s.clone(), cx))
                            .child(div().flex().child(rows::copy(
                                format!("copy-setup-{i}"),
                                "Copy",
                                s,
                                cx,
                                |_, _| {},
                            )));
                    }
                }
                panel = panel.child(rows::help(setup.note, cx)).children(
                    words::address_note(self.client, url).map(|note| rows::help(note, cx)),
                );
            }
            None => {
                panel = panel.child(rows::help(
                    "The address agents connect to could not be read; Security shows it.",
                    cx,
                ))
            }
        }
        panel.child(div().flex().child(tag(
            "minted-done",
            controls::button("minted-done", "Done", Kind::Standard).on_press(ui::pressed(
                cx,
                |this, _, cx| {
                    this.minted = None;
                    cx.notify();
                },
            )),
        )))
    }

    fn tokens_intro(&self, cx: &mut Context<Self>) -> Div {
        let mut d = div().flex().flex_col().gap_2();
        if self.admin() {
            d = d.child(rows::help(words::TOKENS_ADVICE, cx));
            if let Some(url) = &self.mcp_url {
                d = d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child("MCP clients connect to")
                        .child(rows::code("mcp-url", url.clone(), cx))
                        .child("using the same Bearer tokens.")
                        .child(rows::copy(
                            "copy-mcp",
                            "Copy MCP address",
                            url.clone(),
                            cx,
                            |_, _| {},
                        )),
                );
            }
        } else if self.loaded {
            d = d.child(rows::help(words::TOKENS_MEMBER, cx));
        }
        d.child(rows::help(words::TOKENS_HELP, cx))
    }

    fn connect_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(rows::section("connect-title", "Connect a device"))
            .child(rows::help(words::CONNECT_HELP, cx));
        let Some(link) = &self.link else {
            return d.child(rows::help(
                if self.loading {
                    "Loading the connection link…"
                } else {
                    "The connection link could not be read. Reload to try again."
                },
                cx,
            ));
        };
        let address = text(link, "link").to_string();
        let mut words_col = div()
            .flex_1()
            .min_w(rems(16.))
            .flex()
            .flex_col()
            .gap_2()
            .child(rows::code("connect-link", address.clone(), cx))
            .child(div().flex().child(rows::copy(
                "copy-link",
                "Copy link",
                address.clone(),
                cx,
                |_, _| {},
            )));
        for (i, p) in words::connect_trust(link).into_iter().enumerate() {
            words_col =
                words_col.child(rows::help(p, cx).id(SharedString::from(format!("trust-{i}"))));
        }
        d = d.child(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_4()
                .children(qr::element(
                    &address,
                    "QR code of the connection link",
                    192.,
                ))
                .child(words_col),
        );
        d
    }

    fn account_body(&self, cx: &mut Context<Self>) -> Div {
        let user = &self.me["user"];
        let mut d = div().flex().flex_col().gap_3().max_w(layout::READING_WIDTH);
        if !self.loaded {
            return d.child(rows::help(
                if self.loading {
                    "Loading…"
                } else {
                    "Sign in to see your account."
                },
                cx,
            ));
        }
        if let Some(email) = user["email"].as_str() {
            d = d.child(div().text_sm().child(format!(
                "Signed in as {email} · {}",
                words::role(text(user, "role"))
            )));
        }
        d = d.child(rows::section("password-title", "Password"));
        if user["has_password"] == false {
            d = d.child(rows::help(words::SSO_ONLY, cx));
        } else {
            d = d
                .child(rows::help(words::PASSWORD_HELP, cx))
                .child(div().flex().child(tag(
                    "password",
                    controls::button("password", "Change password…", Kind::Standard).on_press(
                        ui::pressed(cx, |this, w, cx| {
                            let form = Form::Password {
                                current: Self::input(true, "", "", w, cx),
                                new: Self::input(true, "", "", w, cx),
                                again: Self::input(true, "", "", w, cx),
                            };
                            this.open_form(form, w, cx);
                        }),
                    ),
                )));
        }
        if self.admin() {
            d = d.child(div().flex().child(ui::on_press(
                controls::link("show-setup", "Setup and encryption key"),
                |w, cx| {
                    shell::navigate(
                        Route::Settings {
                            section: "setup".into(),
                        },
                        w,
                        cx,
                    )
                },
            )));
        }
        d
    }

    fn sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let field_input = |id: &str, label: &str, input: &Entity<InputState>| {
            tag(
                id.to_string(),
                Input::new(input).aria_label(label.to_string()),
            )
            .w_full()
        };
        let (title, save, can_save, fields): (&str, &str, bool, Vec<FocusHandle>) = match form {
            Form::Password {
                current,
                new,
                again,
            } => {
                let v = |i: &Entity<InputState>| i.read(cx).value().to_string();
                (
                    "Change password",
                    "Change password",
                    words::password_hint(&v(current), &v(new), &v(again)).is_none(),
                    vec![
                        current.focus_handle(cx),
                        new.focus_handle(cx),
                        again.focus_handle(cx),
                    ],
                )
            }
            Form::User { email, name, .. } => (
                "Add a user",
                "Add user",
                !email.read(cx).value().trim().is_empty(),
                vec![email.focus_handle(cx), name.focus_handle(cx)],
            ),
            Form::Token { name, scopes, .. } => (
                "Create an API token",
                "Create token",
                !name.read(cx).value().trim().is_empty() && scopes.iter().any(|s| *s),
                vec![name.focus_handle(cx)],
            ),
            Form::Rename { name, .. } => (
                "Rename device",
                "Save",
                !name.read(cx).value().trim().is_empty(),
                vec![name.focus_handle(cx)],
            ),
        };
        let mut sheet = Sheet::new("access-sheet", title)
            .focus(&self.sheet_focus)
            .error(self.form_error.clone())
            .save(save, can_save, self.busy)
            .next_on_enter(fields)
            .on_save(ui::pressed(cx, |this, w, cx| this.save(w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.close_form(w, cx)));
        match form {
            Form::Password {
                current,
                new,
                again,
            } => {
                let v = |i: &Entity<InputState>| i.read(cx).value().to_string();
                let hint = words::password_hint(&v(current), &v(new), &v(again));
                sheet = sheet
                    .child(
                        Field::new("pw-current", "Current password").child(field_input(
                            "pw-current-input",
                            "Current password",
                            current,
                        )),
                    )
                    .child(
                        Field::new("pw-new", "New password")
                            .help("At least 8 characters.")
                            .child(field_input("pw-new-input", "New password", new)),
                    )
                    .child(
                        Field::new("pw-again", "New password again").child(field_input(
                            "pw-again-input",
                            "New password again",
                            again,
                        )),
                    )
                    .note(rows::help(words::PASSWORD_HELP, cx))
                    .when_some(hint.filter(|_| self.form_error.is_none()), |s, h| {
                        s.note(rows::help(h, cx))
                    });
            }
            Form::User {
                email,
                name,
                admin,
                sso,
            } => {
                sheet = sheet
                    .child(Field::new("user-email", "Email").child(field_input(
                        "user-email-input",
                        "Email",
                        email,
                    )))
                    .child(
                        Field::new("user-name", "Display name")
                            .optional()
                            .child(field_input("user-name-input", "Display name", name)),
                    )
                    .child(Field::new("user-role", "Role").child(segmented(
                        "user-role-choice",
                        "Role",
                        &[("member", "Member"), ("admin", "Administrator")],
                        if *admin { "admin" } else { "member" },
                        cx,
                        |this: &mut Self, key, _, cx| {
                            if let Some(Form::User { admin, .. }) = &mut this.form {
                                *admin = key == "admin";
                            }
                            cx.notify();
                        },
                    )))
                    .child(
                        Field::new("user-sign-in", "Signs in with")
                            .help(if *sso {
                                words::SSO_USER_HELP
                            } else {
                                words::ADD_USER_HELP
                            })
                            .child(segmented(
                                "user-sso",
                                "Signs in with",
                                &[("code", "Their own password"), ("sso", "SSO only")],
                                if *sso { "sso" } else { "code" },
                                cx,
                                |this: &mut Self, key, _, cx| {
                                    if let Some(Form::User { sso, .. }) = &mut this.form {
                                        *sso = key == "sso";
                                    }
                                    cx.notify();
                                },
                            )),
                    );
            }
            Form::Token {
                name,
                replaces,
                scopes,
                expiry,
            } => {
                let replacing = replaces.value(cx).is_some_and(|v| !v.is_empty());
                let mut scope_list = div().flex().flex_col().gap_2();
                for (i, (scope, help)) in words::SCOPES.iter().enumerate() {
                    let on = scopes[i];
                    scope_list = scope_list.child(
                        div()
                            .flex()
                            .flex_col()
                            .child(tag(
                                format!("scope-{scope}"),
                                Checkbox::new(SharedString::from(format!("scope-{scope}")))
                                    .label(values::humanize(scope))
                                    .checked(on)
                                    .tab_stop(true)
                                    .on_press(ui::pressed(cx, move |this, _, cx| {
                                        if let Some(Form::Token { scopes, .. }) = &mut this.form {
                                            scopes[i] = !scopes[i];
                                        }
                                        cx.notify();
                                    })),
                            ))
                            .child(div().pl(rems(1.6)).child(rows::help(*help, cx))),
                    );
                }
                let expiry_options: Vec<(&'static str, &'static str)> = words::EXPIRY.to_vec();
                sheet = sheet
                    .subtitle(words::TOKENS_ADVICE)
                    .child(Field::new("token-name", "Token name").child(field_input(
                        "token-name-input",
                        "Token name",
                        name,
                    )))
                    .child(
                        Field::new("token-identity", "Integration identity")
                            .when(replacing, |f| f.help(words::REPLACE_HELP))
                            .child(replaces.element(
                                "token-identity-choice",
                                "Integration identity",
                                false,
                            )),
                    )
                    .child(Field::new("token-scopes", "Scopes").child(scope_list))
                    .child(Field::new("token-expiry", "Expires").child(segmented(
                        "token-expiry-choice",
                        "Expires",
                        &expiry_options,
                        expiry,
                        cx,
                        |this: &mut Self, key, _, cx| {
                            if let Some(Form::Token { expiry, .. }) = &mut this.form {
                                *expiry = key;
                            }
                            cx.notify();
                        },
                    )));
                if scopes[2] {
                    sheet = sheet.note(rows::help(
                        "Admin grants full administrative access, including token creation.",
                        cx,
                    ));
                }
            }
            Form::Rename { name, .. } => {
                sheet = sheet.child(Field::new("device-name", "Device name").child(field_input(
                    "device-name-input",
                    "Device name",
                    name,
                )));
            }
        }
        Some(sheet.over_page().render(cx).into_any_element())
    }
}

impl Render for AccessPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("access-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap_4()
            .pt_3();
        if let Some(b) = &self.banner {
            body = body.child(
                div().max_w(layout::READING_WIDTH).child(
                    Notice::new("access-notice", b.kind, b.words.clone())
                        .details(b.details.clone())
                        .dismissible({
                            let this = cx.entity().downgrade();
                            move |_, cx| {
                                this.update(cx, |p, cx| {
                                    p.banner = None;
                                    cx.notify();
                                })
                                .ok();
                            }
                        }),
                ),
            );
        }
        if let Some(issued) = self.issued.clone() {
            body = body.child(self.issued_panel(&issued, cx));
        }
        if let Some(token) = self.minted.clone() {
            body = body.child(self.minted_panel(&token, cx));
        }
        match self.kind {
            Section::Account => body = body.child(self.account_body(cx)),
            Section::Users => {
                body = body
                    .child(rows::help(words::ADD_USER_HELP, cx))
                    .child(self.table(window, cx))
            }
            Section::Tokens => {
                let expired = self.expired;
                body = body
                    .child(self.tokens_intro(cx))
                    .child(self.table(window, cx))
                    .child(
                        div().flex().text_sm().child(ui::tagged(
                            "show-expired",
                            Checkbox::new("show-expired")
                                .label("Show expired and revoked")
                                .checked(expired)
                                .tab_stop(true)
                                .on_press(ui::pressed(cx, |this, _, cx| {
                                    this.expired = !this.expired;
                                    this.load(cx);
                                })),
                        )),
                    );
            }
            Section::Devices => {
                let help = if self.admin() {
                    words::DEVICES_HELP_ADMIN
                } else {
                    words::DEVICES_HELP
                };
                body = body
                    .child(rows::help(help, cx))
                    .child(self.table(window, cx))
                    .child(self.connect_panel(cx));
            }
        }
        let menu = self.menu.as_ref().map(|(_, m)| {
            m.render(
                window,
                cx,
                |this: &mut Self, entry, w, cx| this.choose(entry, w, cx),
                |this, w, cx| this.close_menu(w, cx),
                |this| this.menu.as_mut().map(|(_, m)| m),
            )
        });
        let confirm = self.confirm.as_ref().map(|p| {
            Confirm::new("access-confirm", p.words.clone())
                // Enabling is the one question here that ends nothing.
                .action(p.action, !matches!(p.then, Then::Enabled(_)))
                .cancel_focus(&self.confirm_cancel)
                .on_answer(cx, |this, yes, w, cx| this.answered(yes, w, cx))
                .render(cx)
        });
        let sheet = self.sheet(cx);
        div()
            .id("access-page")
            .role(Role::Main)
            .aria_label(self.kind.title())
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .p_4()
            .on_action(cx.listener(|this, _: &AddItem, w, cx| this.add(w, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                if this.menu.is_some() {
                    this.close_menu(w, cx);
                } else if this.form.is_some() {
                    this.close_form(w, cx);
                } else {
                    cx.propagate();
                }
            }))
            .children(self.header(window, cx))
            .child(body)
            .children(sheet)
            .children(menu)
            .children(confirm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use gpui_component::Root;
    use std::cell::RefCell;

    fn click(view: &mut VisualTestContext, selector: &'static str) {
        let target = view
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing control {selector}"));
        view.simulate_click(target.center(), Modifiers::none());
        view.run_until_parked();
    }

    /// A section on its own, signed in as me@example.com (an administrator), with `rows`.
    fn page<'a>(
        cx: &'a mut TestAppContext,
        section: &str,
        rows: Value,
    ) -> (Entity<AccessPage>, &'a mut VisualTestContext) {
        cx.update(gpui_component::init);
        let slot: Rc<RefCell<Option<Entity<AccessPage>>>> = Rc::default();
        let capture = slot.clone();
        let section = section.to_string();
        let (_, view) = cx.add_window_view(move |w, cx| {
            let config = crate::config::Config {
                synthetic: true,
                synthetic_rows: 10,
                memory_secrets: true,
                watch_desktop: false,
                ..Default::default()
            };
            let shell = shell::build(config, w, cx);
            let state = shell.read(cx).state().clone();
            let page = cx.new(|cx| AccessPage::new(state, section.clone(), w, cx));
            page.update(cx, |p, _| {
                p.loaded = true;
                p.me = json!({"user":{"id":"me","email":"me@example.com","role":"admin","has_password":true},"scopes":["read","write","admin"]});
                p.set_rows(rows.clone());
            });
            *capture.borrow_mut() = Some(page.clone());
            Root::new(page, w, cx)
        });
        view.run_until_parked();
        let page = slot.borrow().clone().unwrap();
        (page, view)
    }

    fn users(cx: &mut TestAppContext) -> (Entity<AccessPage>, &mut VisualTestContext) {
        page(
            cx,
            "users",
            json!([
                {"id":"me","email":"me@example.com","role":"admin","has_password":true,"created_at":"2026-12-01T10:00:00Z"},
                {"id":"kim","email":"kim@example.com","role":"member","has_password":true,
                 "password_reset_expires_at":"2020-01-01T00:00:00Z","created_at":"2026-12-02T10:00:00Z"},
                {"id":"sso","email":"sso@example.com","role":"member","has_password":false,
                 "has_oidc":true,"oidc_issuer":"https://id.example.com","created_at":"2026-12-03T10:00:00Z"},
            ]),
        )
    }

    fn menu_names(page: &Entity<AccessPage>, view: &mut VisualTestContext) -> Vec<String> {
        page.read_with(view, |p, _| {
            p.menu.as_ref().map(|(_, m)| m.names()).unwrap_or_default()
        })
    }

    #[gpui::test]
    fn each_user_row_offers_what_the_web_offers(cx: &mut TestAppContext) {
        let (page, view) = users(cx);
        click(view, "row-0-more");
        assert_eq!(menu_names(&page, view), ["change-password", "copy"]);
        view.update(|w, cx| page.update(cx, |p, cx| p.close_menu(w, cx)));
        click(view, "row-1-more");
        assert_eq!(menu_names(&page, view), ["reset", "copy"]);
        view.update(|w, cx| page.update(cx, |p, cx| p.close_menu(w, cx)));
        click(view, "row-2-more");
        assert_eq!(menu_names(&page, view), ["copy", "unlink"]);
    }

    fn people(cx: &mut TestAppContext) -> (Entity<AccessPage>, &mut VisualTestContext) {
        page(
            cx,
            "users",
            json!([
                {"id":"me","email":"me@example.com","role":"admin","has_password":true,
                 "disabled_at":null,"api_tokens":[],"created_at":"2026-12-01T10:00:00Z"},
                {"id":"kim","email":"kim@example.com","role":"member","has_password":true,
                 "disabled_at":null,"api_tokens":[],"created_at":"2026-12-02T10:00:00Z"},
                {"id":"ann","email":"ann@example.com","role":"member","has_password":true,"has_oidc":true,
                 "disabled_at":"2026-12-24T12:00:00Z","api_tokens":[],"created_at":"2026-12-03T10:00:00Z"},
            ]),
        )
    }

    /// server #1711: everyone but yourself can be disabled; a disabled person can only be
    /// enabled. `each_user_row_offers_what_the_web_offers` is the previous release: neither.
    #[gpui::test]
    fn others_can_be_disabled_and_a_disabled_user_enabled(cx: &mut TestAppContext) {
        let (page, view) = people(cx);
        for (row, items) in [
            ("row-0-more", vec!["change-password", "copy"]),
            ("row-1-more", vec!["reset", "copy", "disable"]),
            ("row-2-more", vec!["enable", "copy"]),
        ] {
            click(view, row);
            assert_eq!(menu_names(&page, view), items);
            view.update(|w, cx| page.update(cx, |p, cx| p.close_menu(w, cx)));
        }
        assert!(
            page.read_with(view, |p, _| p.row_text(2))
                .contains("\tDisabled\t")
        );
        for (row, entry, action, path) in [
            (1, Entry::Disable, "Disable", "/users/kim/disable"),
            (2, Entry::Enable, "Enable", "/users/ann/enable"),
        ] {
            view.update(|w, cx| page.update(cx, |p, cx| p.act(row, entry, w, cx)));
            page.read_with(view, |p, _| {
                let pending = p.confirm.as_ref().expect("a confirmation");
                assert_eq!((pending.action, pending.path.as_str()), (action, path));
                assert_eq!(pending.method, Method::POST);
            });
            view.run_until_parked();
            click(view, "access-confirm-cancel");
        }
    }

    /// Without knowing who is signed in, nobody is offered Disable: it could be yourself.
    #[gpui::test]
    fn disable_waits_until_the_person_is_known(cx: &mut TestAppContext) {
        let (page, view) = people(cx);
        page.update(view, |p, _| p.me = json!({"scopes":["admin"]}));
        click(view, "row-1-more");
        assert_eq!(menu_names(&page, view), ["reset", "copy"]);
    }

    #[gpui::test]
    fn a_reset_asks_first_in_the_webs_words(cx: &mut TestAppContext) {
        let (page, view) = users(cx);
        view.update(|w, cx| page.update(cx, |p, cx| p.act(1, Entry::Reset, w, cx)));
        page.read_with(view, |p, _| {
            let pending = p.confirm.as_ref().expect("a confirmation");
            assert!(pending.words.contains("old password stops working"));
            assert!(pending.words.contains("signed out everywhere"));
            assert_eq!(pending.path, "/users/kim/password-reset");
            assert_eq!(pending.action, "Reset password");
        });
        click(view, "access-confirm-cancel");
        page.read_with(view, |p, _| assert!(p.confirm.is_none()));
    }

    #[gpui::test]
    fn adding_a_user_opens_the_sheet_and_never_asks_for_a_password(cx: &mut TestAppContext) {
        let (page, view) = users(cx);
        click(view, "access-add");
        assert!(view.debug_bounds("access-sheet").is_some());
        assert!(view.debug_bounds("user-email-input").is_some());
        assert!(view.debug_bounds("pw-new-input").is_none());
        click(view, "user-sso-sso");
        page.read_with(view, |p, _| {
            assert!(matches!(p.form, Some(Form::User { sso: true, .. })))
        });
        click(view, "access-sheet-cancel");
        page.read_with(view, |p, _| assert!(p.form.is_none()));
    }

    /// L111: a narrow section puts the name under the email and the sign-in under the role; a
    /// wide one has its five columns.
    #[gpui::test]
    fn a_narrow_section_stacks_the_users_columns(cx: &mut TestAppContext) {
        let (_, view) = users(cx);
        for (width, stacked) in [(2000., false), (900., true)] {
            view.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
            view.run_until_parked();
            assert_eq!(
                view.debug_bounds("row-0-under").is_some(),
                stacked,
                "at {width}"
            );
        }
    }

    #[gpui::test]
    fn the_rows_copy_as_the_table_shows_them(cx: &mut TestAppContext) {
        let (page, view) = users(cx);
        let text = page.read_with(view, |p, _| p.row_text(1));
        let cells: Vec<&str> = text.split('\t').collect();
        assert_eq!(cells[0], "kim@example.com");
        assert_eq!(cells[2], "Member");
        assert_eq!(cells[3], "Code expired");
        assert_eq!(cells[4], "Dec 2, 2026");
    }

    #[gpui::test]
    fn tokens_show_api_tokens_only_and_offer_expiry_as_a_choice(cx: &mut TestAppContext) {
        let (page, view) = page(
            cx,
            "agents",
            json!([
                {"id":"t1","name":"agent","kind":"api","scopes":["read","write"],"created_at":"2026-12-01T10:00:00Z","expires_at":null},
                {"id":"b1","name":"browser","kind":"session","scopes":["read"],"created_at":"2026-12-01T10:00:00Z"},
            ]),
        );
        page.read_with(view, |p, _| assert_eq!(p.rows.len(), 1));
        click(view, "row-0-more");
        assert_eq!(menu_names(&page, view), ["replace", "copy", "revoke"]);
        view.update(|w, cx| page.update(cx, |p, cx| p.close_menu(w, cx)));
        click(view, "access-add");
        click(view, "token-expiry-choice-90");
        page.read_with(view, |p, _| {
            assert!(matches!(p.form, Some(Form::Token { expiry: "90", .. })))
        });
        // Cancel drops the draft.
        click(view, "access-sheet-cancel");
        page.read_with(view, |p, _| assert!(p.form.is_none()));
        assert!(view.debug_bounds("token-name-input").is_none());
    }

    /// Muse's message goes into a chat: its Copy never puts the new token on the clipboard.
    #[gpui::test]
    fn copying_the_muse_message_leaves_the_token_out(cx: &mut TestAppContext) {
        let (page, view) = page(cx, "agents", json!([]));
        view.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(1200.)));
        page.update(view, |p, cx| {
            p.minted = Some("tok_synthetic".into());
            p.mcp_url = Some("https://purser.example.com/mcp".into());
            p.client = "muse";
            cx.notify();
        });
        view.run_until_parked();
        click(view, "copy-setup-1");
        let copied = view
            .update(|_, cx| cx.read_from_clipboard())
            .and_then(|c| c.text())
            .expect("the message on the clipboard");
        assert!(copied.starts_with("Connect to my Purser, "));
        assert!(copied.contains("https://purser.example.com/mcp"));
        assert!(!copied.contains("tok_synthetic"));
        click(view, "setup-guide");
        assert_eq!(
            view.opened_url().as_deref(),
            Some("https://mlamoure.github.io/purser/how-to/connect-muse/")
        );
    }

    #[gpui::test]
    fn the_current_device_is_marked_and_signing_it_out_says_so(cx: &mut TestAppContext) {
        let (page, view) = page(
            cx,
            "agents/devices",
            json!([
                {"id":"g1","device_name":"Laptop","client_name":"Purser for Linux","user_email":"me@example.com","is_current":true,"created_at":"2026-12-01T10:00:00Z"},
            ]),
        );
        click(view, "row-0-more");
        assert_eq!(menu_names(&page, view), ["rename", "copy", "sign-out"]);
        view.update(|w, cx| page.update(cx, |p, cx| p.close_menu(w, cx)));
        view.update(|w, cx| page.update(cx, |p, cx| p.act(0, Entry::SignOut, w, cx)));
        page.read_with(view, |p, _| {
            let pending = p.confirm.as_ref().unwrap();
            assert!(pending.words.starts_with("Sign out this device?"));
            assert!(matches!(pending.then, Then::SignOutHere));
        });
    }
}
