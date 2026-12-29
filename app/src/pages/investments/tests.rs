use super::*;
fn account_route() -> Route {
    Route::AccountHoldings {
        account_id: "acct-1".into(),
    }
}
#[test]
fn account_scope_excludes_group_and_encodes_both_benchmarks() {
    let mut view = InvestmentsPage::initial();
    view.group = "other".into();
    view.tab = Tab::Performance;
    view.benchmark = "ABC, mix:target".into();
    let (path, pairs) = view.query(&account_route());
    assert_eq!(path, "/investments/performance");
    assert!(pairs.contains(&("account".into(), "acct-1".into())));
    assert!(!pairs.iter().any(|(k, _)| k == "group"));
    assert_eq!(
        pairs
            .iter()
            .filter(|(k, _)| k == "benchmark")
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>(),
        ["ABC", "mix:target"]
    );
}
#[test]
fn mixes_must_sum_to_one_hundred_and_keep_their_scope() {
    let values = ["60.0025".into(), "39.9975".into()];
    assert_eq!(
        model::mix_payload(&account_route(), "other", None, &values, false).unwrap(),
        json!({"account_id":"acct-1","mix":{"us_stocks":"60.0025","international_stocks":"39.9975"}})
    );
    assert!(model::mix_payload(&Route::Investments, "", None, &values[..1], false).is_err());
    assert_eq!(
        model::mix_payload(&account_route(), "", Some("ABC"), &values, true).unwrap(),
        json!({"symbol":"ABC","mix":null})
    );
}
#[test]
fn the_paid_out_column_is_titled_as_the_webs() {
    assert_eq!(model::column_title("paid_out"), "Dividends paid");
}
#[test]
fn sale_inputs_keep_quantities_as_strings_and_never_mix_methods() {
    let mut v = ["3.4567890123".into(), "fifo".into(), "".into()];
    assert_eq!(
        model::estimate(&v).unwrap(),
        json!({"quantity":"3.4567890123","method":"fifo"})
    );
    v[2] = "example=3.4567890123".into();
    assert!(model::estimate(&v).is_err());
    v[1].clear();
    assert_eq!(model::estimate(&v).unwrap()["lots"][0]["lot_id"], "example");
}
#[test]
fn a_sold_out_position_can_still_open_its_brokers_closed_lots() {
    let route = Route::Holding {
        account_id: "a".into(),
        symbol: "Example & Co".into(),
    };
    let view = View {
        tab: Tab::Positions,
        ..View::default()
    };
    let (path, params) = view.query(&route);
    assert_eq!(path, "/accounts/a/positions");
    assert!(params.contains(&("include_closed".into(), "true".into())));
    assert!(params.contains(&("symbol".into(), "Example & Co".into())));
}

#[test]
fn built_in_sets_include_period_and_tax_data() {
    let sets = model::preset_columns();
    assert_eq!(
        sets["Performance"],
        [
            "market_value",
            "added",
            "period_gain",
            "return",
            "vs_benchmark_points"
        ]
    );
    assert_eq!(
        sets["Tax"],
        [
            "quantity",
            "cost_basis",
            "market_value",
            "short_term_gain",
            "long_term_gain"
        ]
    );
    assert!(
        sets.values()
            .flatten()
            .all(|k| !model::column_title(k).is_empty())
    );
}

#[test]
fn grouped_performance_uses_scaled_line_only_for_split_holdings() {
    let account = json!({"lines":[{"symbol":"AAA"},{"symbol":"BBB","performance":{"gain":"12"}}]});
    let mut part = json!({"line":1});
    assert_eq!(
        model::part_line(&account, &part).unwrap()["performance"]["gain"],
        "12"
    );
    part["scaled"] = json!({"symbol":"BBB","performance":{"gain":"4"}});
    assert_eq!(
        model::part_line(&account, &part).unwrap()["performance"]["gain"],
        "4"
    );
    assert!(model::part_line(&account, &json!({"line":5})).is_none());
}

// Simulate a signed-in page kept alive by Back. Its grant has gone away before
// a response arrives; no connection or credential exchange is needed.
#[gpui::test]
fn sign_out_drops_sensitive_views_and_invalidates_in_flight_work(cx: &mut gpui::TestAppContext) {
    use crate::{
        auth::ConnectLink, config::Config, grant::Grant, net::Server, secrets::MemoryStore,
    };
    use std::sync::Arc;
    let state = cx.update(|cx| {
        gpui_component::init(cx);
        crate::appearance::init(false, false, cx);
        live::init(cx);
        cx.new(|_| {
            AppState::new(Config {
                synthetic: true,
                memory_secrets: true,
                ..Config::default()
            })
        })
    });
    let source = state.clone();
    let (page, vcx) =
        cx.add_window_view(move |w, cx| InvestmentsPage::new(source, account_route(), w, cx));
    let generation = page.update(vcx, |p, _| {
        let server = Server::with_roots(
            &ConnectLink::parse_input("https://example.invalid").unwrap(),
            None,
        )
        .unwrap();
        let metadata = serde_json::from_value(json!({
          "issuer":"https://example.invalid",
          "authorization_endpoint":"https://example.invalid/authorize",
          "token_endpoint":"https://example.invalid/token"
        }))
        .unwrap();
        let old = Grant::resume(server, metadata, MemoryStore::new(), String::new());
        p.grant = Arc::downgrade(&old);
        p.data = Some(json!({"accounts":[{"name":"Example brokerage"}]}));
        p.estimate = Some(json!({"quantity":"1.00"}));
        p.tax.unsold = json!({"holdings":[{"symbol":"EXAMPLE"}]});
        p.lot_destination = Some(LotDestination {
            account_id: "target/id".into(),
            account_name: "Example".into(),
            symbol: "EXAMPLE".into(),
        });
        p.busy = true;
        p.view.position = "position".into();
        p.generation
    });
    state.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    page.update(vcx, |p, _| {
        assert!(p.data.is_none() && p.estimate.is_none() && p.import.is_none());
        assert!(p.plot.is_none() && p.hero.is_none() && p.subscription.is_none());
        assert!(p.tax.unsold.is_null() && p.lot_destination.is_none());
        assert!(!p.busy);
        assert!(p.view.position.is_empty());
        assert!(p.generation > generation);
    });
}

/// Issue #173: each tab that reads once over REST reads again when the server is back.
#[gpui::test]
fn a_tab_that_lost_the_server_reads_again_when_it_is_back(cx: &mut gpui::TestAppContext) {
    use crate::{config::Config, live::driver::State, net::NetError};
    let state = cx.update(|cx| {
        gpui_component::init(cx);
        crate::appearance::init(false, false, cx);
        live::init(cx);
        cx.new(|_| AppState::new(Config::default()))
    });
    let (page, vcx) =
        cx.add_window_view(move |w, cx| InvestmentsPage::new(state, Route::Investments, w, cx));
    let lost = || NetError::Unreachable("gone".into());
    for tab in [Tab::Performance, Tab::Allocation, Tab::Tax, Tab::Realized] {
        vcx.update(|_, cx| drop(live::stand_in(State::Open, cx)));
        let asked = page.update(vcx, |p, cx| {
            p.view.tab = tab;
            p.load(cx);
            p.generation
        });
        vcx.update(|_, cx| drop(live::stand_in(State::Reconnecting("lost".into()), cx)));
        page.update(vcx, |p, cx| {
            p.perf.read_again();
            p.tab_landed(Err(lost()), cx)
        });
        vcx.run_until_parked();
        page.read_with(vcx, |p, _| {
            assert_eq!(p.generation, asked, "{tab:?}");
            assert!(p.error.is_some());
        });
        vcx.update(|_, cx| drop(live::stand_in(State::Open, cx)));
        vcx.run_until_parked();
        page.update(vcx, |p, cx| {
            assert_eq!(p.generation, asked + 1, "{tab:?} read again");
            assert!(p.error.is_some(), "the words stay until the answer");
            p.tab_landed(Ok((json!({}), String::new(), "/x".into(), vec![])), cx);
            assert!(p.error.is_none() && p.data.is_some(), "{tab:?}");
        });
    }
    // Not over a write under way, whose answer the new read would drop.
    let asked = page.update(vcx, |p, cx| {
        p.busy = true;
        p.tab_landed(Err(lost()), cx);
        p.generation
    });
    vcx.executor().advance_clock(live::protocol::POLL_INTERVAL);
    vcx.run_until_parked();
    page.update(vcx, |p, _| {
        assert_eq!(p.generation, asked);
        p.busy = false;
    });
    vcx.executor().advance_clock(live::protocol::POLL_INTERVAL);
    vcx.run_until_parked();
    page.read_with(vcx, |p, _| assert_eq!(p.generation, asked + 1));
}

mod position_edits {
    use super::*;
    use positions::{Action, Action::*, Change};
    use std::collections::BTreeMap;
    fn request(action: Action, fields: &[(&str, &str)]) -> Result<(Method, String, Value), String> {
        let change = Change::new(
            action,
            &json!({"id":"p/x","quantity":"1.1000000000","symbol":"XYZ","tracks_lots":true,"cost_basis":"14.99"}),
        );
        let mut values: BTreeMap<&str, String> = change
            .fields()
            .iter()
            .map(|f| (f.key, change.default(f.key, "2026-01-03")))
            .filter(|(_, v)| !v.is_empty())
            .collect();
        for &(key, v) in fields {
            values.insert(key, v.into());
        }
        change.request(&values)
    }
    /// I8: each form has its fields in words and no internal name (the web's forms, and the
    /// Linux app's own kept under L66).
    #[test]
    fn the_forms_have_fields_in_words() {
        let labels = |action| {
            Change::new(action, &json!({"id":"p"}))
                .fields()
                .iter()
                .map(|f| f.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(Buy),
            [
                "Shares",
                "Price per share",
                "Fees",
                "Trade date",
                "Paid with cash in this account"
            ]
        );
        assert_eq!(labels(Count), ["Quantity", "As of", "Cost basis (total)"]);
        assert_eq!(
            labels(Create),
            ["Symbol", "Type", "Quantity", "As of", "Cost basis (total)"]
        );
        assert_eq!(
            labels(Split),
            [
                "New shares",
                "Old shares",
                "Effective date",
                "Cash in lieu",
                "Lots the fractional share comes from"
            ]
        );
        assert_eq!(
            labels(Sell),
            [
                "Shares",
                "Price per share",
                "Fees",
                "Trade date",
                "Settlement date",
                "Which shares",
                "Proceeds to this account's cash"
            ]
        );
        assert_eq!(
            labels(Vest),
            [
                "Shares received",
                "Units vested",
                "Withheld for tax",
                "Price at vest (fair market value)",
                "Vest date",
                "Plan",
                "Broker's lot reference"
            ]
        );
        assert_eq!(labels(Transfer), ["Shares", "Date", "Which shares"]);
        assert_eq!(labels(Rename), ["Name"]);
        assert!(labels(Reopen).is_empty());
        for action in [Buy, Count, Create, Split, Sell, Vest, Transfer, Rename] {
            for label in labels(action) {
                // No internal names: no "(POST)", "ID", "none/cash" or a typed allocation.
                assert!(
                    !label.contains("POST") && !label.contains("ID") && !label.contains('/'),
                    "{label}"
                );
                assert!(!label.contains('_'), "{label}");
            }
        }
    }
    #[test]
    fn additions_recounts_and_closure_never_copy_old_cost_basis() {
        assert_eq!(
            request(Create, &[("kind", "crypto"), ("quantity", "2.1")]).unwrap(),
            (
                Method::POST,
                "/accounts/p%2Fx/positions".into(),
                json!({"kind":"crypto","symbol":"XYZ","quantity":"2.1","as_of":"2026-01-03"})
            )
        );
        assert_eq!(
            request(Create, &[("quantity", "2")]).unwrap().2,
            json!({"symbol":"XYZ","quantity":"2","as_of":"2026-01-03"})
        );
        assert_eq!(
            request(Count, &[("quantity", "0")]).unwrap(),
            (
                Method::POST,
                "/positions/p%2Fx/events".into(),
                json!({"kind":"set_quantity","occurred_on":"2026-01-03","quantity":"0"})
            )
        );
        assert!(request(Count, &[("quantity", "0"), ("cost_basis", "10")]).is_err());
        assert_eq!(
            request(Close, &[]).unwrap(),
            (
                Method::PATCH,
                "/positions/p%2Fx".into(),
                json!({"closed":true})
            )
        );
    }
    #[test]
    fn buy_preserves_precision_and_pays_with_cash_only_when_ticked() {
        let fields = [
            ("quantity", "2.1234567890"),
            ("price", "123.0000000001"),
            ("link_lot", "capture"),
            ("fees", "2.3400"),
        ];
        assert_eq!(
            request(Buy, &fields).unwrap().2,
            json!({"kind":"buy","occurred_on":"2026-01-03","quantity":"2.1234567890","price":"123.0000000001","fees":"2.3400","funded_from":"none","link_lot":"capture"})
        );
        assert_eq!(
            request(
                Buy,
                &[("quantity", "1"), ("price", "5"), ("funded_from", "yes")]
            )
            .unwrap()
            .2["funded_from"],
            "cash"
        );
        assert!(request(Buy, &[("quantity", "1.12345678901"), ("price", "1")]).is_err());
        assert!(request(Buy, &[("quantity", "1")]).is_err());
        assert!(
            request(
                Buy,
                &[("quantity", "1"), ("price", "1"), ("occurred_on", "")]
            )
            .is_err()
        );
    }
    /// L66: the Linux app's own forms send what the server takes.
    #[test]
    fn sales_vests_transfers_renames_and_reopening() {
        assert_eq!(
            request(
                Sell,
                &[
                    ("quantity", "2"),
                    ("price", "45.10"),
                    ("lot_method", "hifo")
                ]
            )
            .unwrap(),
            (
                Method::POST,
                "/positions/p%2Fx/events".into(),
                json!({"kind":"sell","occurred_on":"2026-01-03","quantity":"2","price":"45.10","proceeds_to":"cash","lot_method":"hifo"})
            )
        );
        // No price is needed when the proceeds do not reach this account.
        assert_eq!(
            request(Sell, &[("quantity", "2"), ("proceeds_to", "")])
                .unwrap()
                .2,
            json!({"kind":"sell","occurred_on":"2026-01-03","quantity":"2","proceeds_to":"none"})
        );
        assert!(request(Sell, &[("quantity", "2")]).is_err());
        assert!(
            request(
                Sell,
                &[
                    ("quantity", "2"),
                    ("price", "1"),
                    ("settle_on", "2026-01-02")
                ]
            )
            .is_err()
        );
        assert_eq!(
            request(
                Vest,
                &[
                    ("quantity", "21"),
                    ("gross_quantity", "30"),
                    ("withheld_quantity", "9"),
                    ("price", "46.66"),
                    ("plan", "Restricted stock units")
                ]
            )
            .unwrap()
            .2,
            json!({"kind":"vest","occurred_on":"2026-01-03","quantity":"21","price":"46.66","gross_quantity":"30","withheld_quantity":"9","lot":{"plan":"Restricted stock units"}})
        );
        assert!(
            request(
                Vest,
                &[
                    ("quantity", "21"),
                    ("gross_quantity", "30"),
                    ("withheld_quantity", "8"),
                    ("price", "1")
                ]
            )
            .is_err()
        );
        assert_eq!(
            request(Transfer, &[("quantity", "0.5")]).unwrap().2,
            json!({"kind":"transfer_out","occurred_on":"2026-01-03","quantity":"0.5"})
        );
        assert_eq!(
            request(Rename, &[("name", "Example Corp")]).unwrap(),
            (
                Method::PATCH,
                "/positions/p%2Fx".into(),
                json!({"name":"Example Corp"})
            )
        );
        assert_eq!(request(Reopen, &[]).unwrap().2, json!({"closed":false}));
    }
    #[test]
    fn split_ratio_is_integral_and_its_lots_follow_cash_in_lieu() {
        assert_eq!(
            request(
                Split,
                &[
                    ("split_numerator", "1"),
                    ("split_denominator", "10"),
                    ("cash_in_lieu", "3.09"),
                    ("lot_method", "hifo")
                ]
            )
            .unwrap()
            .2,
            json!({"kind":"split","occurred_on":"2026-01-03","split_numerator":1,"split_denominator":10,"cash_in_lieu":"3.09","lot_method":"hifo"})
        );
        assert_eq!(
            request(Split, &[("split_numerator", "2")]).unwrap().2,
            json!({"kind":"split","occurred_on":"2026-01-03","split_numerator":2,"split_denominator":1})
        );
        assert!(request(Split, &[("split_numerator", "1.5")]).is_err());
        assert!(request(Split, &[("split_numerator", "1")]).is_err());
        let change = Change::new(Split, &json!({"id":"p","tracks_lots":true}));
        let mut values = BTreeMap::new();
        assert!(!change.shows("lot_method", &values));
        values.insert("cash_in_lieu", "1.00".to_string());
        assert!(change.shows("lot_method", &values));
    }
    #[test]
    fn capture_links_require_matching_day_and_free_live_lot() {
        let mut lot = json!({"origin":"capture","acquired_on":"2026-01-03","status":"closed","capture_id":"x"});
        assert!(positions::linkable(&lot, "2026-01-03"));
        assert!(!positions::linkable(&lot, "2026-01-04"));
        lot["linked_by"] = json!({"id":"other"});
        assert!(!positions::linkable(&lot, "2026-01-03"));
        assert_eq!(positions::capture_path("a/b"), "/accounts/a%2Fb/captures");
        let captures = json!([{"id":"z","as_of":"2026-05-02"},{"id":"x","as_of":"2026-04-02"}]);
        assert_eq!(
            positions::capture(&captures, &lot).unwrap()["as_of"],
            "2026-04-02"
        );
    }
    #[test]
    fn realized_reads_preserve_holding_scope_and_closed_positions() {
        let route = Route::Holding {
            account_id: "A".into(),
            symbol: "BRK.B".into(),
        };
        let v = View {
            tab: Tab::Realized,
            year: "2025".into(),
            ..View::default()
        };
        assert_eq!(
            v.query(&route),
            (
                "/accounts/A/realized-gains".into(),
                vec![
                    ("year".into(), "2025".into()),
                    ("symbol".into(), "BRK.B".into())
                ]
            )
        );
        let closed = json!([{"id":"old","closed_at":"a"},{"id":"last","closed_at":"b"}]);
        assert_eq!(positions::preferred(&closed).unwrap()["id"], "last");
        let mixed = json!([{"id":"current","closed_at":null},{"id":"old","closed_at":"b"}]);
        assert_eq!(positions::preferred(&mixed).unwrap()["id"], "current");
        let summary = json!({"lines":[{"symbol":"BRK.B","position_id":null,"source":"feed"}]});
        assert_eq!(
            positions::holding(&summary, "BRK.B").unwrap()["source"],
            "feed"
        );
    }
}

#[test]
fn picks_send_the_visible_investment_scope_and_benchmarks_without_values() {
    let route = Route::Holding {
        account_id: "acct".into(),
        symbol: "A B".into(),
    };
    let mut view = InvestmentsPage::initial();
    view.group = "retirement".into();
    view.benchmark = "DEF, GHI".into();
    let pick = |view: &View, data: Option<&Value>| {
        serde_json::to_value(view.agent_anchor(&route, data, "Performance").api).unwrap()
    };
    let holding = pick(&view, None);
    assert_eq!(holding["kind"], "holding");
    assert_eq!(holding["account_id"], "acct");
    assert_eq!(holding["symbol"], "A B");
    assert_eq!(holding["columns"], "performance");
    assert_eq!(holding["benchmark"], json!(["DEF"]));
    assert!(holding.get("group").is_none());
    view.tab = Tab::Performance;
    let loading = pick(&view, None);
    assert_eq!(loading["route"], "/accounts/acct/holdings/A%20B");
    assert_eq!(loading["filters"]["benchmark"], json!(["DEF", "GHI"]));
    let chart = pick(
        &view,
        Some(
            &json!({"period":{"start":"2025-01-01","end":"2025-03-01","opening_date":"2024-12-31"},"figures":{"gain":"987"}}),
        ),
    );
    assert_eq!(chart["chart"], "investment_performance");
    assert_eq!(
        chart["range"],
        json!({"start":"2025-01-01","end":"2025-03-01"})
    );
    assert_eq!(chart["benchmark"], json!(["DEF", "GHI"]));
    assert!(!chart.to_string().contains("987"));
}

#[test]
fn allocation_and_tax_picks_carry_scope_and_selected_table() {
    let mut view = InvestmentsPage::initial();
    view.group = "brokerage".into();
    view.tab = Tab::Allocation;
    let pick = |view: &View| {
        serde_json::to_value(view.agent_anchor(&Route::Investments, None, "Simple").api).unwrap()
    };
    let mix = pick(&view);
    assert_eq!(mix["group"], "brokerage");
    assert_eq!(mix["view"], "mix");
    view.tab = Tab::Sales;
    view.year = "2025".into();
    let sales = pick(&view);
    assert_eq!(sales["part"], "sold_table");
    assert_eq!(sales["year"], 2025);
    view.tab = Tab::Losses;
    let losses = pick(&view);
    assert_eq!(losses["view"], "losses");
    assert_eq!(losses["part"], "unsold_table");
}

#[test]
fn tax_picks_use_only_one_sale_identifier_and_no_financial_values() {
    let mut row = json!({"symbol":"ABC","account_id":"a","lot_id":"l","event_id":"e","disposition_id":"d","proceeds":"1.23"});
    for (kind, key) in [
        ("sale", "disposition_id"),
        ("sale", "event_id"),
        ("lot", "lot_id"),
    ] {
        let anchor = tax::tax_anchor(&row, Some(2026)).unwrap();
        let value = serde_json::to_value(anchor.api).unwrap();
        assert_eq!(value["kind"], kind);
        assert_eq!(value[key], row[key]);
        assert!(value.get("proceeds").is_none());
        if key == "disposition_id" {
            assert!(value.get("event_id").is_none());
            assert_eq!(value["year"], 2026);
        }
        row[key] = Value::Null;
    }
    assert!(tax::tax_anchor(&row, None).is_none());
}
/// X17: the page's push buttons and links are not announced as toggle buttons. The page needs a
/// server's answer to draw, so its one builder is checked: only `toggle` sets a pressed state,
/// and `go` (which opens another page) is a link.
#[test]
fn only_choices_are_heard_as_toggle_buttons() {
    let source = include_str!("render.rs");
    assert_eq!(source.matches(".toggled(").count(), 1);
    let toggle = source
        .find("    pub(super) fn toggle(")
        .expect("the toggle builder");
    let pressed = source.find(".toggled(").unwrap();
    assert!(toggle < pressed);
}
/// I2: Vesting asks for every award, a fully vested one too (`include_zero`, as the web's
/// `Vesting.tsx`).
#[test]
fn vesting_lists_fully_vested_awards() {
    let mut view = InvestmentsPage::initial();
    view.tab = Tab::Vesting;
    let route = Route::Holding {
        account_id: "acct-1".into(),
        symbol: "ABC".into(),
    };
    let (path, pairs) = view.query(&route);
    assert_eq!(path, "/accounts/acct-1/awards");
    for (k, v) in [
        ("include_vests", "true"),
        ("include_zero", "true"),
        ("symbol", "ABC"),
    ] {
        assert!(
            pairs.contains(&(k.into(), v.into())),
            "{k}={v} in {pairs:?}"
        );
    }
}
/// I4: the sales read's totals are by term (`totals.short`, `.long`, `.unknown`); each term
/// with sales is a card, the others are left out.
#[test]
fn sold_totals_read_the_terms_the_server_sends() {
    let d = json!({"totals": {
        "short": {"rows": 2, "proceeds": "120.00", "cost_basis": "100.00", "realized_gain": "20.00",
            "quantity": "2", "wash_sale_adjustment": "0.00", "without_gain": 0},
        "long": {"rows": 0, "proceeds": "0.00", "cost_basis": "0.00", "realized_gain": "0.00",
            "quantity": "0", "wash_sale_adjustment": "0.00", "without_gain": 0},
        "unknown": {"rows": 1, "proceeds": "5.00", "cost_basis": "4.00", "realized_gain": "1.00",
            "quantity": "1", "wash_sale_adjustment": "0.00", "without_gain": 0}}});
    let cards = tax::term_totals(&d);
    let titles: Vec<&str> = cards.iter().map(|(t, _)| *t).collect();
    assert_eq!(titles, ["Short-term", "No term"]);
    assert_eq!(cards[0].1["realized_gain"], "20.00");
}
