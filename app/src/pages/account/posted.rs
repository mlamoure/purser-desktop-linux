//! Posted edits stay in the register's side sheet through preview and approval.
use super::*;
use crate::pages::editor::CategoryPicker;
use crate::register::correction;

impl AccountPage {
    /// Open the editor after the requested register page has arrived.
    pub fn edit_transaction(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_edit = Some(id.into());
        self.open_transaction(id, window, cx);
        cx.notify();
    }
    pub(super) fn check_pending_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = &self.pending_edit else { return };
        if self.detail.is_none() || self.pending_reveal.is_some() || self.seek.is_some() {
            return;
        }
        let Some(t) = self.tx(id) else { return };
        self.pending_edit = None;
        if self.row_view(&t).actions.contains(&Action::Edit) {
            self.act(&t, Action::Edit, window, cx);
        } else if self.row_view(&t).actions.contains(&Action::Memo) {
            self.act(&t, Action::Memo, window, cx);
        } else {
            self.error = Some("This transaction has no editable fields.".into());
        }
    }
    pub(super) fn posted(
        &mut self,
        t: &Tx,
        category: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let d = EditDraft::of(t);
        let inputs = [d.date, d.payee, d.memo, d.amount].map(|v| {
            cx.new(|cx| {
                let mut input = InputState::new(w, cx);
                input.set_value(v, w, cx);
                input
            })
        });
        // Historical transfers may refer to accounts closed since the posting.
        let mut accounts = self.accounts.clone();
        for a in &mut accounts {
            a.closed_at = None;
        }
        let picker = CategoryPicker::new(
            &self.categories,
            &accounts,
            &self.account_path(),
            &category,
            crate::register::category::Offer {
                credit: t.credit(),
                transfers: true,
                securities_trade: false,
            },
            w,
            cx,
            |_, _, _, cx| cx.notify(),
        );
        let date = self.date_field(&t.date, w, cx);
        let payee = self.payee_field(&inputs[1], t, w, cx);
        self.open_sheet(
            t,
            Sheet::Posted {
                original: Box::new(t.clone()),
                inputs,
                payee,
                date,
                picker,
            },
            w,
            cx,
        );
    }
    pub(super) fn preview_posted(
        &mut self,
        id: String,
        body: Value,
        memo: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        if self.sheet_busy {
            return;
        }
        self.sheet_busy = true;
        self.sheet_error = None;
        send(
            b,
            "POST",
            format!("/transactions/{id}/edit-preview"),
            Some(body.clone()),
            cx,
            move |this, answer, cx| {
                this.sheet_busy = false;
                if this
                    .sheet
                    .as_ref()
                    .is_none_or(|(current, _)| current != &id)
                {
                    return;
                }
                match answer {
                    Err(f) => this.correction_error(f, cx),
                    Ok(v) => match correction::review(body, &v) {
                        Err(e) => this.sheet_error = Some(e),
                        Ok(review) => {
                            if let Some((id, previous)) = this.sheet.take() {
                                this.sheet = Some((
                                    id,
                                    Sheet::Review {
                                        review,
                                        memo,
                                        previous: Box::new(previous),
                                    },
                                ));
                            }
                        }
                    },
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn correction_error(&mut self, f: Failure, cx: &mut Context<Self>) {
        if matches!(f.net.as_deref(), Some(crate::net::NetError::Status(409, _))) {
            self.sheet = None;
            self.error = Some(format!(
                "{} The register has been reloaded.",
                super::sentence(&f)
            ));
            self.refresh(cx);
        } else {
            self.sheet_error = Some(super::sentence(&f));
            self.failed(&f, cx);
        }
    }
    pub(super) fn back_to_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_busy
            && matches!(&self.sheet, Some((_, Sheet::Review { .. })))
            && let Some((id, Sheet::Review { previous, .. })) = self.sheet.take()
        {
            self.sheet = Some((id, *previous));
            self.sheet_error = None;
            self.focus_sheet(w, cx);
            cx.notify();
        }
    }
    pub(super) fn apply_posted(
        &mut self,
        id: String,
        body: Value,
        memo: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        if self.sheet_busy {
            return;
        }
        self.sheet_busy = true;
        self.sheet_error = None;
        send(
            b.clone(),
            "POST",
            format!("/transactions/{id}/edit-apply"),
            Some(body),
            cx,
            move |this, answer, cx| {
                this.sheet_busy = false;
                match answer {
                    Err(f) => this.correction_error(f, cx),
                    Ok(receipt) => {
                        this.last_edit = receipt["edit_id"].as_str().map(String::from);
                        this.sheet = None;
                        this.refocus = true;
                        this.refresh(cx);
                        if let Some(body) = memo {
                            if let Some(id) = receipt["transaction_id"].as_str() {
                                send(
                                    b,
                                    "PUT",
                                    format!("/transactions/{id}/memo"),
                                    Some(body),
                                    cx,
                                    |this, r, cx| {
                                        if let Err(f) = r {
                                            this.error = Some(format!(
                                                "The edit was saved, but the memo was not. {}",
                                                super::sentence(&f)
                                            ));
                                            this.failed(&f, cx);
                                        }
                                        this.refresh(cx);
                                        cx.notify();
                                    },
                                );
                            } else {
                                this.error=Some("Edit saved without a memo. The server did not return the replacement transaction.".into());
                            }
                        }
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }
    pub(super) fn undo_posted(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        let Some(id) = self.last_edit.take() else {
            return;
        };
        send(
            b,
            "POST",
            format!("/transactions/edits/{id}/undo"),
            None,
            cx,
            move |this, r, cx| {
                if let Err(f) = r {
                    this.error = Some(super::sentence(&f));
                    this.failed(&f, cx);
                    this.last_edit.get_or_insert(id);
                }
                this.refresh(cx);
                cx.notify();
            },
        );
        cx.notify();
    }
}
