//! Older history pages repeat the creation record. Preserve the first
//! page's header, and append only fresh changes in the server's order.
use super::*;

pub(crate) struct HistoryRead {
    pub lines: Vec<(words::HistoryLine, Option<String>)>,
    pub incomplete: Option<String>,
    pub cursor: Option<String>,
    pub loading: bool,
    audit: bool,
}
impl HistoryRead {
    pub(super) fn new(mut page: History) -> Self {
        let changes = std::mem::take(&mut page.changes);
        let mut history = Self {
            lines: words::history_lines(&page)
                .into_iter()
                .map(|line| (line, None))
                .collect(),
            incomplete: words::history_incomplete(&page),
            cursor: None,
            loading: false,
            audit: page.can_open_audit_log,
        };
        page.changes = changes;
        history.append(page);
        history
    }
    fn append(&mut self, page: History) {
        self.audit &= page.can_open_audit_log;
        if !self.audit {
            for (_, link) in &mut self.lines {
                *link = None;
            }
        }
        for change in page.changes {
            let line = words::change_line(&change);
            self.lines
                .push((line, if self.audit { change.request_id } else { None }));
        }
        self.cursor = page.next_cursor;
    }
}
impl AccountPage {
    pub(super) fn older_history(&mut self, cx: &mut Context<Self>) {
        let Some((
            id,
            Sheet::History {
                lines: Some(Ok(history)),
                ..
            },
        )) = &mut self.sheet
        else {
            return;
        };
        if history.loading {
            return;
        }
        let Some(cursor) = history.cursor.clone() else {
            return;
        };
        let id = id.clone();
        history.loading = true;
        self.sheet_error = None;
        let path = crate::bills::with_query(
            &format!("/transactions/{id}/history"),
            &[("cursor", &cursor)],
        );
        self.get(path, cx, move |this, r, cx| {
            let Some((
                shown,
                Sheet::History {
                    lines: Some(Ok(history)),
                    ..
                },
            )) = &mut this.sheet
            else {
                return;
            };
            if id != *shown || history.cursor.as_ref() != Some(&cursor) || !history.loading {
                return;
            }
            history.loading = false;
            match r {
                Ok(v) => match serde_json::from_value::<History>(v) {
                    Ok(page) if page.next_cursor.as_ref() != Some(&cursor) => history.append(page),
                    _ => this.sheet_error = Some("Could not read the next history page.".into()),
                },
                Err(e) => {
                    this.failed(&e, cx);
                    this.sheet_error = Some(super::sentence(&e));
                }
            }
            cx.notify();
        });
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn appends_changes_once_and_respects_audit_permission() {
        let page = |admin: bool, label: &str, cursor: Option<&str>| {
            serde_json::from_value::<History>(json!({
                "can_open_audit_log":admin,"next_cursor":cursor,
                "changes":[{"label":label,"request_id":"request"}]
            }))
            .unwrap()
        };
        let mut history = HistoryRead::new(page(true, "Newer", Some("next")));
        assert_eq!(history.lines[1].1.as_deref(), Some("request"));
        history.append(page(true, "Older", None));
        assert_eq!(history.lines.len(), 3);
        assert_eq!(history.lines[2].0.what, "Older");
        assert!(history.cursor.is_none());
        let restricted = HistoryRead::new(page(false, "Revised", None));
        assert!(restricted.lines[1].1.is_none());
    }
}
