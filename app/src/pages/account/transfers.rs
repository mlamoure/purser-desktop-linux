//! Transfer partners can be outside the automatic match window. Keep the
//! person's chosen pair stable through rule preview and confirmation.
use super::*;
use crate::pages::bills::widgets::{note, tag};
use crate::ui::{self, PressExt as _};
use gpui::{div, prelude::*};
use gpui_component::Disableable as _;
use gpui_component::Selectable as _;
use serde_json::json;

#[derive(Default)]
pub(crate) struct Link {
    pub pair: TransferCandidate,
    preview: Value,
    auto: bool,
    earlier: bool,
    loading: bool,
    problem: Option<String>,
}
impl Link {
    fn counts(&self) -> (u64, u64) {
        (
            self.preview["earlier"].as_u64().unwrap_or(0),
            self.preview["later"].as_u64().unwrap_or(0),
        )
    }
    pub(super) fn body(&self) -> Option<Value> {
        if self.loading {
            return None;
        }
        let mut body =
            json!({"outgoing_id":self.pair.outgoing_id,"incoming_id":self.pair.incoming_id});
        if self.auto {
            body["create_rule"] = json!(true);
            let (all, later) = self.counts();
            if self.earlier && all > later {
                body["link_earlier"] = json!(true);
                body["confirm_links"] = json!(all);
            }
        }
        Some(body)
    }
}
fn partner(t: &Tx, target: &str, row: &Value) -> Option<TransferCandidate> {
    let other = row["id"].as_str()?.to_string();
    let (outgoing_id, incoming_id) = if t.credit() {
        (other, t.id.clone())
    } else {
        (t.id.clone(), other)
    };
    let mut pair = TransferCandidate {
        outgoing_id,
        incoming_id,
        date_gap_days: row["days_apart"].as_i64()?,
        amount: row["amount"].as_str()?.trim_start_matches('-').into(),
        ..Default::default()
    };
    let name = row["payee"]
        .as_str()
        .or_else(|| row["description"].as_str())
        .map(String::from);
    let date = row["date"].as_str().map(String::from);
    if t.credit() {
        pair.outgoing_description = name;
        pair.outgoing_date = date;
        pair.outgoing_account_name = Some(target.into());
    } else {
        pair.incoming_description = name;
        pair.incoming_date = date;
        pair.incoming_account_name = Some(target.into());
    }
    Some(pair)
}
impl AccountPage {
    pub(super) fn partners(
        &mut self,
        tx: &Tx,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picking = None;
        let target = target.to_owned();
        self.open_sheet(
            tx,
            Sheet::Partners {
                target: target.clone(),
                rows: None,
            },
            w,
            cx,
        );
        let id = tx.id.clone();
        let path = crate::bills::with_query(
            "/matching/transfer-partners",
            &[("transaction_id", &id), ("account", &target)],
        );
        self.get(path,cx,move|this,r,cx|{
            if !matches!(&this.sheet,Some((sid,Sheet::Partners{target:dest,..}))if sid==&id&&dest==&target){return}
            match r{
                Ok(v)if v["rows"].as_array().is_some_and(Vec::is_empty)=>{
                    this.sheet=None;this.choose_category(&id,format!("[{target}]"),cx);
                }
                Ok(v)=>if let Some((_,Sheet::Partners{rows,..}))=&mut this.sheet{
                    *rows=v["rows"].as_array().cloned();
                    if rows.is_none(){this.sheet_error=Some("Unexpected transfer partner response.".into());}
                }
                Err(f)=>{
                    this.failed(&f,cx);
                    this.sheet_error=Some(format!("Could not check for matching transactions. {}",super::sentence(&f)));
                }
            }
            cx.notify();
        });
    }
    pub(super) fn partners_view(
        &self,
        id: &str,
        target: &str,
        rows: Option<&[Value]>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut d = div().flex().flex_col().gap_2();
        if rows.is_none() && self.sheet_error.is_none() {
            return d.child(note("Looking for the opposite amount…", cx));
        }
        if let Some(tx) = self.tx(id) {
            if let Some(rows) = rows {
                d = d.child(note(format!("Link to a transaction on {target}?"), cx));
                for (i, row) in rows.iter().enumerate() {
                    let Some(pair) = partner(&tx, target, row) else {
                        continue;
                    };
                    let label = format!(
                        "{} · {} days apart",
                        rows::pair_words(id, &pair, &self.currency()),
                        pair.date_gap_days
                    );
                    let t = tx.clone();
                    d = d.child(note(label, cx)).child(
                        ui::button(format!("partner-{i}"), "Review link…")
                            .on_press(ui::pressed(cx, move |this, w, cx| {
                                this.start_link(&t, pair.clone(), w, cx)
                            })),
                    );
                }
            }
            let id = id.to_string();
            let value = format!("[{target}]");
            d = d.child(
                ui::button("transfer-alone", "None, record the transfer").on_press(ui::pressed(
                    cx,
                    move |this, w, cx| {
                        this.close_sheet(w, cx);
                        this.choose_category(&id, value.clone(), cx);
                    },
                )),
            );
        }
        d
    }
    pub(super) fn start_link(
        &mut self,
        t: &Tx,
        pair: TransferCandidate,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_sheet(
            t,
            Sheet::LinkTransfer(Box::new(Link {
                pair,
                ..Default::default()
            })),
            w,
            cx,
        );
        self.link_preview(false, cx);
    }
    fn link_preview(&mut self, counts: bool, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let Some((_, Sheet::LinkTransfer(link))) = &mut self.sheet else {
            return;
        };
        let pair = link.pair.clone();
        link.loading = true;
        let body = json!({"transaction_ids":[pair.outgoing_id,pair.incoming_id],"counts":counts});
        send(
            backend,
            "POST",
            "/matching/link-preview".into(),
            Some(body),
            cx,
            move |this, answer, cx| {
                if let Some((_, Sheet::LinkTransfer(link))) = &mut this.sheet
                    && link.pair == pair
                {
                    link.loading = false;
                    match answer {
                        Ok(preview) => {
                            link.auto = (counts || preview["repeats"] == true)
                                && preview["rule"].is_object()
                                && preview["covered_by"].is_null();
                            link.preview = preview;
                            if link.auto && !counts && link.preview["earlier"].is_null() {
                                this.link_preview(true, cx);
                            }
                        }
                        Err(f) => {
                            link.problem = Some(format!(
                                "Automatic rule preview unavailable. {}",
                                super::sentence(&f)
                            ));
                            link.auto = false;
                            this.failed(&f, cx);
                        }
                    }
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn link_view(&self, id: &str, link: &Link, cx: &mut Context<Self>) -> gpui::Div {
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(note(rows::pair_words(id, &link.pair, &self.currency()), cx));
        if link.loading {
            return d.child(note("Checking whether this repeats…", cx));
        }
        if let Some(problem) = &link.problem {
            return d.child(note(problem.clone(), cx));
        }
        if let Some(sentence) = link.preview["covered_by"]["sentence"].as_str() {
            return d
                .child(note(format!("A rule covers this transfer. {sentence}"), cx))
                .child(
                    ui::button("transfer-rules", "Open rules").on_press(ui::pressed(
                        cx,
                        |_, w, cx| {
                            crate::shell::navigate(
                                Route::Settings {
                                    section: "rules".into(),
                                },
                                w,
                                cx,
                            )
                        },
                    )),
                );
        }
        if link.preview["rule"].is_object() {
            if let Some(sentence) = link.preview["rule"]["sentence"].as_str() {
                d = d.child(note(sentence.to_string(), cx));
            }
            d = d.child(tag(
                "link-auto",
                ui::button("link-auto", "Link these automatically from now on")
                    .selected(link.auto)
                    .toggled(link.auto)
                    .disabled(self.sheet_busy)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        if let Some((_, Sheet::LinkTransfer(link))) = &mut this.sheet {
                            link.auto = !link.auto;
                            link.earlier = false;
                            if link.auto && link.preview["earlier"].is_null() {
                                this.link_preview(true, cx);
                            }
                            cx.notify();
                        }
                    })),
            ));
            let (all, later) = link.counts();
            if link.auto && later > 0 {
                d = d.child(note(
                    format!("This rule will also link {later} later pairs."),
                    cx,
                ));
            }
            if link.auto && all > later {
                d = d.child(
                    ui::button(
                        "link-earlier",
                        format!("Also link {} earlier pairs", all - later),
                    )
                    .selected(link.earlier)
                    .toggled(link.earlier)
                    .disabled(self.sheet_busy)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        if let Some((_, Sheet::LinkTransfer(link))) = &mut this.sheet {
                            link.earlier = !link.earlier;
                            cx.notify();
                        }
                    })),
                );
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirms_all_pairs_only_after_requesting_earlier_links() {
        let mut link = Link {
            auto: true,
            preview: json!({"earlier":5,"later":2}),
            ..Default::default()
        };
        assert!(link.body().unwrap().get("confirm_links").is_none());
        link.earlier = true;
        assert_eq!(link.body().unwrap()["confirm_links"], 5);
        link.auto = false;
        assert!(link.body().unwrap().get("link_earlier").is_none());
    }
    #[test]
    fn opposite_bank_row_is_outgoing_for_a_credit() {
        let t = Tx {
            id: "credit".into(),
            amount: Some("12.25".into()),
            ..Default::default()
        };
        let r = json!({"id":"debit","amount":"-12.25","days_apart":18});
        let c = partner(&t, "assets.bank", &r).unwrap();
        assert_eq!(
            (c.outgoing_id, c.incoming_id),
            ("debit".into(), "credit".into())
        );
    }
}
