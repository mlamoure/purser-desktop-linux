//! Merge and Keep both preview the exact selection before writing.
//! Only one entry and one bank row can form a recurring link rule.
use super::*;
use crate::attention::wire::LinkPreview;
use crate::model::sum_decimal;
use gpui_component::Disableable as _;

#[derive(Default)]
pub(super) struct Rule {
    preview: Option<LinkPreview>,
    auto: bool,
    earlier: bool,
}
impl Rule {
    fn counts(&self) -> (u32, u32) {
        let all = self.preview.as_ref().and_then(|p| p.earlier).unwrap_or(0);
        let later = self.preview.as_ref().and_then(|p| p.later).unwrap_or(0);
        (all, later)
    }
    fn flags(&self, body: &mut Value) {
        let on = self.auto
            && self
                .preview
                .as_ref()
                .is_some_and(|p| p.rule.is_some() && p.covered_by.is_none());
        let (all, later) = self.counts();
        let earlier = on && self.earlier && all > later;
        body["create_rule"] = json!(on);
        body["link_earlier"] = json!(earlier);
        body["confirm_links"] = json!(earlier.then_some(all));
    }
}
fn pair(body: &Value) -> Option<[&str; 2]> {
    let [entry] = body["entries"].as_array()?.as_slice() else {
        return None;
    };
    let [row] = body["row_ids"].as_array()?.as_slice() else {
        return None;
    };
    Some([entry["transaction_id"].as_str()?, row.as_str()?])
}
fn entry(value: &Value) -> Result<Value, String> {
    let id = value["transaction_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("This split entry has no transaction ID.")?;
    let line = value["line"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or("The split entry has no line number.")?;
    Ok(json!({"transaction_id":id,"line":line}))
}
pub(super) fn merge_body(
    data: &Value,
    entries: &BTreeSet<usize>,
    rows: &BTreeSet<usize>,
) -> Result<Value, String> {
    if entries.is_empty() || rows.is_empty() {
        return Err("Choose at least one split entry and one bank transaction.".into());
    }
    let chosen = entries
        .iter()
        .map(|i| entry(&data["entries"][*i]))
        .collect::<Result<Vec<_>, _>>()?;
    let ids = rows
        .iter()
        .map(|i| {
            data["rows"][*i]["transaction_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("This bank transaction has no transaction ID.")
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"entries":chosen,"row_ids":ids}))
}
fn keep(account: &str, entries: &Value, selected: &BTreeSet<usize>) -> Result<Request, String> {
    if selected.is_empty() {
        return Err("Select entries to keep.".into());
    }
    let entries = selected
        .iter()
        .map(|i| entry(&entries[*i]))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Request {
        method: "POST",
        path: "/merges/keep".into(),
        body: Some(json!({"account":account,"entries":entries,"dry_run":true})),
    })
}
fn total(items: &Value, indices: &BTreeSet<usize>) -> Option<String> {
    let amounts = indices
        .iter()
        .map(|i| items[*i]["amount"].as_str())
        .collect::<Option<Vec<_>>>()?;
    sum_decimal(amounts)
}
fn difference(rows: &str, entries: &str) -> Option<String> {
    let opposite = entries
        .strip_prefix('-')
        .map(String::from)
        .unwrap_or_else(|| format!("-{entries}"));
    sum_decimal([rows, &opposite])
}

impl Options {
    pub(super) fn merge_picker(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut body = div().flex().flex_col().gap_2().flex_shrink_0();
        if self.data["entries"].as_array().is_none_or(Vec::is_empty) {
            return body.child(note(
                "No split entry is waiting for a bank transaction on this account.",
                cx,
            ));
        }
        body=body.child(note("The bank transactions become the record on their bank dates. Choose Keep instead for entries that will never receive a bank transaction. You can undo either decision later.",cx));
        if self.data["entries"]
            .as_array()
            .is_some_and(|e| e.iter().any(|v| v["no_counterpart"] == true))
        {
            body=body.child(note("Account reconciliation · Older entries with no plausible bank transaction are marked below.",cx));
        }
        for (key, title, selection) in [
            ("entries", "Waiting split entries", &self.entries),
            ("rows", "Bank transactions", &self.bank),
        ] {
            body = body.child(ui::heading(format!("merge-{key}"), 2, title));
            if self.data[key].as_array().is_none_or(Vec::is_empty) {
                body = body.child(note("No bank transactions available.", cx));
            }
            for (i, row) in self.data[key].as_array().into_iter().flatten().enumerate() {
                let label = ["payee", "memo", "description"]
                    .into_iter()
                    .find_map(|key| row[key].as_str().filter(|s| !s.is_empty()))
                    .unwrap_or(if key == "entries" {
                        "Split"
                    } else {
                        "Bank transaction"
                    });
                let text = format!(
                    "{} · {label} · {}",
                    crate::kit::values::date_opt(row["date"].as_str()),
                    crate::kit::values::money(row["amount"].as_str(), &self.currency())
                );
                let detail = if key == "entries" {
                    format!(
                        "Line {} · waiting {}{}",
                        plain(&row["line"]),
                        crate::kit::values::plural(
                            row["waiting_days"].as_i64().unwrap_or(0),
                            "day",
                            "days"
                        ),
                        if row["no_counterpart"] == true {
                            " · no bank transaction fits"
                        } else {
                            ""
                        }
                    )
                } else {
                    crate::kit::values::humanize(row["status"].as_str().unwrap_or_default())
                };
                let id = format!("merge-{key}-{i}");
                let selected = selection.contains(&i);
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(tag(
                            id.clone(),
                            gpui_component::checkbox::Checkbox::new(gpui::SharedString::from(id))
                                .label(text.clone())
                                .accessibility_label(format!("{text}, {detail}"))
                                .checked(selected)
                                .disabled(!row["transaction_id"].is_string())
                                .on_press(ui::pressed(cx, move |this, _, cx| {
                                    let set = if key == "entries" {
                                        &mut this.entries
                                    } else {
                                        &mut this.bank
                                    };
                                    if !set.insert(i) {
                                        set.remove(&i);
                                    }
                                    this.problem = None;
                                    cx.notify();
                                })),
                        ))
                        .child(div().pl_6().child(note(detail, cx))),
                );
            }
        }
        if let (Some(e), Some(r)) = (
            total(&self.data["entries"], &self.entries),
            total(&self.data["rows"], &self.bank),
        ) && let Some(difference) = difference(&r, &e)
        {
            let currency = self.currency();
            let m = |x: &str| crate::kit::values::money(Some(x), &currency);
            body = body.child(note(
                format!(
                    "Split entries {} · Bank transactions {} · Difference {}",
                    m(&e),
                    m(&r),
                    m(&difference)
                ),
                cx,
            ));
            if difference == "0" && !self.entries.is_empty() && !self.bank.is_empty() {
                body = body.child(note("The totals agree.", cx));
            }
        }
        if !self.entries.is_empty() && self.bank.is_empty() {
            body = body.child(tag(
                "preview-keep",
                ui::button("preview-keep", "Preview Keep").on_press(ui::pressed(
                    cx,
                    |this, _, cx| match keep(&this.id, &this.data["entries"], &this.entries) {
                        Ok(r) => this.execute(r, None, cx),
                        Err(e) => {
                            this.problem = Some(e);
                            cx.notify();
                        }
                    },
                )),
            ));
        }
        body
    }

    pub(super) fn preview_rule(&mut self, counts: bool, cx: &mut Context<Self>) {
        let Some(ids) = self
            .preview
            .as_ref()
            .and_then(|r| r.body.as_ref())
            .and_then(pair)
        else {
            return;
        };
        let body = json!({"transaction_ids":ids,"counts":counts});
        self.waiting = true;
        send(
            self.backend.clone(),
            "POST",
            "/matching/link-preview".into(),
            Some(body),
            cx,
            move |this, answer, cx| {
                this.waiting = false;
                match answer.map_err(|e| e.words).and_then(|v| {
                    serde_json::from_value::<LinkPreview>(v).map_err(|e| e.to_string())
                }) {
                    Ok(p) => {
                        let auto =
                            (counts || p.repeats) && p.rule.is_some() && p.covered_by.is_none();
                        let need_counts = auto && !counts && p.earlier.is_none();
                        this.rule = Rule {
                            preview: Some(p),
                            auto,
                            earlier: false,
                        };
                        if need_counts {
                            this.preview_rule(true, cx);
                        }
                    }
                    Err(e) => {
                        this.rule = Rule::default();
                        this.problem = Some(format!(
                            "Automatic link preview unavailable. {e} You can still match without a rule."
                        ));
                    }
                }
                cx.notify();
            },
        );
    }
    pub(super) fn rule_view(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut d = div().flex().flex_col().gap_2().flex_shrink_0();
        let Some(p) = &self.rule.preview else {
            return d;
        };
        if let Some(existing) = &p.covered_by {
            return d.child(note(
                format!(
                    "A {} rule covers these transactions. {}",
                    existing.state,
                    existing.sentence.as_deref().unwrap_or_default()
                ),
                cx,
            ));
        }
        let Some(rule) = &p.rule else { return d };
        d = d.child(note(rule.sentence.clone(), cx)).child(tag(
            "merge-rule",
            gpui_component::checkbox::Checkbox::new("merge-rule")
                .label("Link these automatically from now on")
                .checked(self.rule.auto)
                .on_press(ui::pressed(cx, |this, _, cx| {
                    this.rule.auto = !this.rule.auto;
                    this.rule.earlier = false;
                    if this.rule.auto
                        && this
                            .rule
                            .preview
                            .as_ref()
                            .is_some_and(|p| p.earlier.is_none())
                    {
                        this.preview_rule(true, cx);
                    }
                    cx.notify();
                })),
        ));
        let (all, later) = self.rule.counts();
        if self.rule.auto && later > 0 {
            d = d.child(note(
                format!("This rule will also link {later} later pairs."),
                cx,
            ));
        }
        if self.rule.auto && all > later {
            d = d.child(tag(
                "merge-earlier",
                gpui_component::checkbox::Checkbox::new("merge-earlier")
                    .label(format!("Also link {} earlier pairs", all - later))
                    .checked(self.rule.earlier)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.rule.earlier = !this.rule.earlier;
                        cx.notify();
                    })),
            ));
        }
        d
    }
    pub(super) fn approve_merge(&self, body: &mut Value) {
        self.rule.flags(body);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_pair_only_can_offer_a_rule() {
        let mut b = json!({"entries":[{"transaction_id":"e","line":1}],"row_ids":["r"]});
        assert_eq!(pair(&b), Some(["e", "r"]));
        b["row_ids"] = json!(["r", "s"]);
        assert_eq!(pair(&b), None);
        let rule = Rule {
            auto: true,
            earlier: true,
            preview: Some(
                serde_json::from_value(json!({"rule":{"sentence":"Link"},"earlier":5,"later":2}))
                    .unwrap(),
            ),
        };
        let mut body = json!({});
        rule.flags(&mut body);
        assert_eq!(
            body,
            json!({"create_rule":true,"link_earlier":true,"confirm_links":5})
        );
    }
    #[test]
    fn keep_previews_only_the_selected_lines() {
        let entries = json!([{"transaction_id":"tx","line":1},{"transaction_id":"tx","line":2,"no_counterpart":true}]);
        let request = keep("account", &entries, &BTreeSet::from([1])).unwrap();
        assert_eq!(request.path, "/merges/keep");
        assert_eq!(
            request.body,
            Some(
                json!({"account":"account","entries":[{"transaction_id":"tx","line":2}],"dry_run":true})
            )
        );
        assert!(keep("account", &entries, &BTreeSet::from([2])).is_err());
    }
    #[test]
    fn totals_keep_four_places_and_correct_sign() {
        assert_eq!(
            difference("-50.2001", "-50.2000").as_deref(),
            Some("-0.0001")
        );
        assert_eq!(difference("20.32", "20.3200").as_deref(), Some("0"));
    }
}
