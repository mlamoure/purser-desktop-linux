//! Review one recommended split in its register. Fetch the full draft so
//! memo and backing information absent from the row preview survive edits.
use super::*;
use crate::pages::bills::widgets::{note, tag};
use crate::ui::{self, PressExt as _};
use gpui::{div, prelude::*};
use gpui_component::Disableable as _;
use serde_json::json;

pub(super) fn edited(id: &str, body: &Value) -> Write {
    let lines=body["lines"].as_array().into_iter().flatten().map(|line|
        json!({"target":line["category"],"amount":line["amount"],"memo":line["memo"],"backing_ids":line["backing_ids"]})
    ).collect::<Vec<_>>();
    Write::post(
        format!("/suggestions/{id}/decide"),
        Some(json!({"decision":"edit_then_accept","reject_scope":"exact","edits":{"lines":lines}})),
    )
}

impl AccountPage {
    pub(super) fn open_recommendation(&mut self, t: &Tx, w: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = t
            .split_card
            .as_ref()
            .map(|s| s.id.clone())
            .or_else(|| t.split_card_id.clone())
        else {
            return;
        };
        let tx = t.id.clone();
        self.open_sheet(
            t,
            Sheet::Suggested {
                card: card.clone(),
                detail: None,
                rejecting: false,
            },
            w,
            cx,
        );
        self.get(
            format!("/suggestions/{card}"),
            cx,
            move |this, result, cx| {
                if let Some((
                    current,
                    Sheet::Suggested {
                        card: shown,
                        detail,
                        ..
                    },
                )) = &mut this.sheet
                    && *current == tx
                    && card == *shown
                {
                    match result {
                        Ok(v)
                            if v["draft"]["transaction_id"] == tx
                                && v["draft"]["lines"]
                                    .as_array()
                                    .is_some_and(|ls| ls.len() >= 2) =>
                        {
                            *detail = Some(v["draft"].clone())
                        }
                        Ok(_) => {
                            this.sheet_error =
                                Some("The recommendation changed. Reload the register.".into())
                        }
                        Err(f) => {
                            this.failed(&f, cx);
                            this.sheet_error = Some(super::sentence(&f));
                        }
                    }
                    cx.notify();
                }
            },
        );
    }
    pub(super) fn recommended_view(
        &self,
        id: &str,
        card: &str,
        detail: Option<&Value>,
        rejecting: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut body = div().flex().flex_col().gap_2();
        let Some(draft) = detail else {
            if self.sheet_error.is_none() {
                body = body.child(note("Loading split…", cx));
            }
            return body;
        };
        for l in draft["lines"].as_array().into_iter().flatten() {
            body = body.child(note(
                format!(
                    "{} · {}  {}",
                    l["target"].as_str().unwrap_or_default(),
                    l["amount"].as_str().unwrap_or_default(),
                    l["memo"].as_str().unwrap_or_default()
                ),
                cx,
            ));
        }
        let actions = if rejecting {
            body = body.child(note(
                "Never for this payee suppresses future suggestions on this account.",
                cx,
            ));
            vec![
                ("Reject this one", "reject", "exact"),
                ("Never for this payee", "reject", "counterparty"),
                ("Cancel rejection", "toggle", ""),
            ]
        } else {
            vec![
                ("Split like this", "accept", "exact"),
                ("Edit…", "edit", ""),
                ("Snooze 30d", "snooze", "exact"),
                ("Reject", "toggle", ""),
            ]
        };
        for (label, decision, scope) in actions {
            let card = card.to_string();
            let tx = id.to_string();
            let key = format!("recommend-{decision}-{scope}");
            body=body.child(tag(key.clone(),ui::button(key,label).disabled(self.sheet_busy).on_press(ui::pressed(cx,move|this,w,cx|{
                if this.sheet_busy{return;}
                match decision{
                    "toggle"=>if let Some((_,Sheet::Suggested{rejecting,..}))=&mut this.sheet{*rejecting = !*rejecting;cx.notify();},
                    "edit"=>if let Some(t)=this.tx(&tx)&&let Some((_,Sheet::Suggested{detail:Some(draft),..}))=&this.sheet{
                        let data=json!({"amount":draft["amount"],"split":{"account_path":draft["account"],"lines":draft["lines"]}});
                        this.open_split(&t,SplitDraft::from_detail(&t,&data),Some((card.clone(),data)),w,cx);
                    }
                    _=>this.sheet_write(Write::post(format!("/suggestions/{card}/decide"),Some(json!({"decision":decision,"reject_scope":scope}))),tx.clone(),w,cx),
                }
            }))));
        }
        body
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recommended_split_writes_a_single_decision_preserving_backing_rows() {
        let w = edited(
            "rec",
            &json!({"lines":[{"category":"[savings]","amount":"-1.2345","backing_ids":["b"]}]}),
        );
        assert_eq!(w.path, "/suggestions/rec/decide");
        let v = w.body.unwrap();
        assert_eq!(v["decision"], "edit_then_accept");
        assert_eq!(
            v["edits"]["lines"][0],
            json!({"target":"[savings]","amount":"-1.2345","backing_ids":["b"],"memo":null})
        );
    }
}
