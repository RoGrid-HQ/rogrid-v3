use super::*;

const RUN: &str = "d970fd91-05e8-470c-b4af-c28586f67626";
const BUILD: &str = "d2a79281fc6f4f4eb9be5bbfb2cfe577";
fn batch(seq: u64, records: Value) -> Batch {
    serde_json::from_value(json!({"runId":RUN,"build":BUILD,"seq":seq,"atMs":seq*100,"players":[{"name":"Sam","id":42}],
        "playersPartial":false,"dropped":{"state":0,"normal":0,"logs":0,"problems":0},"records":records,"final":false})).unwrap()
}
fn run() -> Run {
    Run {
        info: RunSummary {
            run_id: RUN.into(),
            build: BUILD.into(),
            ..Default::default()
        },
        owner: Some(1),
        ..Default::default()
    }
}
fn remote(outcome: &str) -> Value {
    json!({"kind":"remote","wire":"@net/server/Shop:buy","atMs":50,"call":"request","actor":{"name":"Sam","id":42},
        "direction":"client_to_server","unreliable":false,"args":[{"name":"token","value":"fake-secret"}],
        "checks":"none","validation":"passed","outcome":outcome,"count":1,"reason":"no price"})
}
fn commit(r: &mut Run, b: Batch, last: &mut u64) {
    let mut b = b;
    assert!(b.prepare());
    r.ingest(b, last).unwrap();
}
#[test]
fn mirrored_errors_pair_once_in_both_orders() {
    for reversed in [false, true] {
        for outcome in [
            "handler_error",
            "event",
            "check_error",
            "send_error",
            "client",
        ] {
            let mut m = remote("handler_error");
            let mut log = json!({"kind":"log","atMs":55,"level":"warning","side":"server"});
            log["message"] = match outcome {
                "event" => {
                    m["call"] = json!("event");
                    log["level"] = json!("error");
                    json!("no price\ntraceback")
                }
                "check_error" => {
                    m["outcome"] = json!(outcome);
                    m["checkIndex"] = json!(2);
                    m["checks"] = json!("failed");
                    json!("RoGrid: remote check threw an error: no price")
                }
                "send_error" => {
                    m["outcome"] = json!(outcome);
                    m["direction"] = json!("server_to_client");
                    m["actor"] = Value::Null;
                    m["call"] = json!("event");
                    m["target"] = json!({"mode":"fire","count":1,"players":[{"name":"Sam","id":42}],"partial":false});
                    json!(
                        "RoGrid: reliable outbox reached capacity; dropping event \u{0060}@net/server/Shop:buy\u{0060}"
                    )
                }
                "client" => {
                    log["level"] = json!("error");
                    log["side"] = json!("client");
                    log["player"] = m["actor"].clone();
                    json!("Players.Sam.PlayerScripts.RoGrid.Hud:2: no price")
                }
                _ => json!(
                    "RoGrid: remote \u{0060}@net/server/Shop:buy\u{0060} threw an error: no price"
                ),
            };
            let mut r = run();
            let mut last = 0;
            let mut records = vec![log, m];
            if reversed {
                records.reverse();
            }
            for seq in 1..=2 {
                commit(&mut r, batch(seq, json!(records)), &mut last);
            }
            assert_eq!(
                r.events.len(),
                2,
                "{outcome} reversed={reversed}: {:?}",
                r.events
            );
            assert_eq!(r.pins.len(), 1);
            assert_eq!(
                r.activity(&ActivityQuery::default(), 0, last, LIVE_PAGE_BYTES)
                    .unwrap()
                    .rows[0]
                    .count,
                2
            );
            assert!(
                !serde_json::to_string(
                    &r.activity(&ActivityQuery::default(), 0, last, LIVE_PAGE_BYTES)
                        .unwrap()
                )
                .unwrap()
                .contains("fake-secret")
            );
        }
    }
}
#[test]
fn typed_keys_viewers_and_recovery() {
    let mut r = run();
    let mut last = 0;
    let wire = "@state/server/Game:plots";
    let store = json!({"kind":"store","atMs":0,"wire":wire,"storeKind":"dict","public":true,"rowCount":3,"ready":true,"partial":false,"snapshot":1});
    let row = |key: Value, value: Value| json!({"kind":"row","wire":wire,"key":key,"value":value,"op":"put","exclusions":[],"viewersPartial":false,"atMs":1,"snapshot":1});
    let records = json!([{"kind":"snapshot_begin","atMs":0,"snapshot":1},store,
        row(json!({"kind":"string","value":"1"}),json!("text")),
        row(json!({"kind":"number","value":1}),json!(true)),
        row(json!({"kind":"team","name":"Red","id":1}),json!(5)),
        {"kind":"snapshot_end","atMs":2,"snapshot":1,"partial":false}]);
    commit(&mut r, batch(1, records), &mut last);
    assert_eq!(last, 0);
    let mut next = batch(2, json!([]));
    next.players.push(Player {
        name: "Ada".into(),
        id: 7,
    });
    commit(&mut r, next, &mut last);
    assert_eq!(last, 0);
    for (suffix, expected) in [
        ("[1]", json!(true)),
        ("[\"1\"]", json!("text")),
        ("[team=1]", json!(5)),
    ] {
        let q = StateQuery {
            path: Some(format!("Game.plots{suffix}")),
            ..Default::default()
        };
        let result = r.state_page(&q, LIVE_PAGE_BYTES).unwrap();
        assert_eq!(result.items[0].value.as_ref(), Some(&expected));
        assert_eq!(result.items[0].viewers.len(), 2);
    }
    let missing = StateQuery {
        path: Some("Game.plots[2]".into()),
        ..Default::default()
    };
    assert!(r.state_page(&missing, LIVE_PAGE_BYTES).is_err());
    let mut update = row(json!({"kind":"number","value":1}), json!(true));
    update.as_object_mut().unwrap().remove("snapshot");
    update["exclusions"] = json!([{"name":"Sam","id":42}]);
    commit(&mut r, batch(4, json!([update])), &mut last);
    assert!(r.needs_snapshot);
    assert_eq!(r.info.missing_batches, 1);
    let partial = r.state_page(&missing, LIVE_PAGE_BYTES).unwrap();
    assert!(partial.partial && partial.items.is_empty());
    assert_eq!(last, 1);
    assert!(
        matches!(&r.events[&1].record,Event::State(c) if c.op=="access"&&c.viewers_after.is_empty())
    );
}
#[test]
fn pins_survive_busy_tail_and_cursor_pages() {
    let mut r = run();
    let mut last = 0;
    commit(
        &mut r,
        batch(1, json!([remote("handler_error")])),
        &mut last,
    );
    let mut m = remote("ok");
    m.as_object_mut().unwrap().remove("reason");
    let event: Record = serde_json::from_value(m).unwrap();
    let Data::Remote(m) = event.data else {
        panic!()
    };
    for _ in 0..=LIVE_EVENTS_PER_RUN {
        r.observe(100, Event::Remote(m.clone()), &mut last).unwrap();
    }
    assert_eq!(r.events.len(), LIVE_EVENTS_PER_RUN);
    let page = r
        .activity(
            &ActivityQuery {
                show: Some("all".into()),
                ..Default::default()
            },
            0,
            last,
            LIVE_PAGE_BYTES,
        )
        .unwrap();
    assert!(page.gap);
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[1].kind, "busy");
    assert_eq!(page.rows[1].count, LIVE_EVENTS_PER_RUN as u64);
    assert!(
        r.activity(
            &ActivityQuery {
                event_id: Some(1),
                ..Default::default()
            },
            0,
            last,
            LIVE_PAGE_BYTES,
        )
        .unwrap()
        .detail
        .is_some()
    );
    let q = ActivityQuery {
        show: Some("all".into()),
        after_id: Some(0),
        limit: Some(1),
        ..Default::default()
    };
    let first = r.activity(&q, 0, last, LIVE_PAGE_BYTES).unwrap();
    assert!(first.more);
    assert_eq!(first.through_id, Some(1));
    let mut unique = remote("handler_error");
    for i in 0..256 {
        unique["reason"] = json!(format!("err {i}"));
        commit(&mut r, batch(i as u64 + 2, json!([unique])), &mut last);
    }
    assert_eq!(r.pins.len(), 257);
    assert_eq!(r.info.totals.evicted_groups, 0);
}
#[test]
fn redact_values_without_hiding_game_numbers() {
    let mut b = batch(1, json!([remote("ok")]));
    if let Data::Remote(r) = &mut b.records[0].data {
        r.args.extend([
            Arg {
                name: "session_id".into(),
                value: json!(false),
            },
            Arg {
                name: "token".into(),
                value: json!(5),
            },
            Arg {
                name: "apiKey".into(),
                value: json!({"kind":"table","partial":false,"entries":[],"count":0}),
            },
        ]);
    }
    assert!(b.prepare());
    let Data::Remote(r) = &b.records[0].data else {
        panic!()
    };
    assert_eq!(r.args[0].value["kind"], "redacted");
    assert_eq!(r.args[3].value["kind"], "redacted");
    assert_eq!(r.args[1].value, false);
    assert_eq!(r.args[2].value, 5);
    assert!(!sanitize_text("Authorization: Bearer abc123\ncookie=hunter2").contains("abc123"));
}

#[test]
fn headers_quotes_and_roblox_text_do_not_leak_secrets() {
    for s in [
        "Authorization: Basic hunter2",
        "Proxy-Authorization: Basic hunter2",
        r#"{\"token\":\"hunter2\"}"#,
        r#"{\"Authorization\":\"Basic hunter2\"}"#,
        r#"{\"token\":\"some \\\"quoted\\\" hunter2\"}"#,
        r#"["token"] = "hunter2""#,
        "['token'] = 'hunter2'",
        "Authorization: Token hunter2",
        "Cookie: foo=bar; .ROBLOSECURITY=hunter2; session=hunter2",
        "Set-Cookie: auth=hunter2; Path=/",
        ".ROBLOSECURITY=hunter2",
        r#"{"password":"it's-hunter2"}"#,
        r#"{"token":"a\"hunter2\"b"}"#,
        r#"secret='a\'hunter2'"#,
    ] {
        let cleaned = sanitize_text(&format!("{s}\r\ncontinue"));
        assert!(
            !cleaned.contains("hunter2")
                && cleaned.contains("<redacted>")
                && cleaned.ends_with("continue"),
            "{cleaned}"
        );
    }
    let mut m = remote("ok");
    m["args"] = json!([{"name":"arg1","value":{"kind":"roblox","type":"Player","text":"Cookie: fake=hunter2"}}]);
    let mut b = batch(1, json!([m]));
    assert!(b.prepare());
    assert!(
        !serde_json::to_string(&b.records)
            .unwrap()
            .contains("hunter2")
    );
    for count in [
        json!(-1),
        json!(false),
        json!("2"),
        Value::Null,
        json!(0),
        json!(LIVE_SAFE_INTEGER + 1),
    ] {
        m["args"][0]["value"] =
            json!({"kind":"table","count":count,"partial":true,"entries":[{"key":"x","value":2}]});
        for key in ["data", "password"] {
            m["args"][0]["name"] = json!(key);
            assert!(!batch(1, json!([m])).prepare());
        }
    }
}

#[test]
fn invalid_rows_are_gaps_and_sibling_viewers_are_isolated() {
    let (mut r, mut last) = (run(), 0);
    let wire = "@state/server/Game:plots";
    let store = json!({"kind":"store","atMs":0,"wire":wire,"storeKind":"dict","public":true,"rowCount":2,"ready":true,"partial":false});
    let row = |key: Value| json!({"kind":"row","wire":wire,"key":{"kind":"number","value":key},"value":250,"op":"put","exclusions":[],"viewersPartial":false,"atMs":1});
    let mut first = row(json!(1));
    first["exclusions"] = json!([{"name":"Sam","id":42}]);
    first["viewersPartial"] = json!(true);
    commit(
        &mut r,
        batch(1, json!([store, first, row(json!(2))])),
        &mut last,
    );
    let initial = last;
    let mut bad = row(json!(1.0));
    bad["op"] = json!("invalid");
    bad.as_object_mut().unwrap().remove("value");
    commit(&mut r, batch(2, json!([bad])), &mut last);
    let q = StateQuery::parse(json!({"path":"Game.plots"})).unwrap();
    let items = r.state_page(&q, LIVE_PAGE_BYTES).unwrap().items;
    assert_eq!(items.len(), 3);
    assert!(items[1].viewers.is_empty() && items[1].viewers_partial && items[1].partial);
    assert_eq!(items[2].viewers.len(), 1);
    assert!(!items[2].viewers_partial && !items[2].partial);
    commit(&mut r, batch(3, json!([row(json!(1))])), &mut last);
    assert_eq!(last, initial);
    bad["key"]["value"] = json!(3);
    bad.as_object_mut().unwrap().remove("exclusions");
    let mut before = batch(4, json!([bad]));
    before.players_partial = true;
    commit(&mut r, before, &mut last);
    let mut stop = batch(5, json!([]));
    stop.players.clear();
    stop.terminal = true;
    commit(&mut r, stop, &mut last);
    let saved = r.state_page(&q, LIVE_PAGE_BYTES).unwrap();
    assert!(saved.before_leave_at_ms.is_some());
    assert!(saved.items[3].viewers.is_empty());
    assert!(saved.items.iter().all(|i| i.viewers_partial));
}

#[test]
fn leave_grace_does_not_double_the_resident_state_budget() {
    let (mut r, mut last) = (run(), 0);
    commit(&mut r, batch(1, json!([])), &mut last);
    Arc::make_mut(&mut r.state).bytes = LIVE_RUN_MEMORY_BYTES / 2 + 1;
    let mut stop = batch(
        2,
        json!([{"kind":"store","wire":"x","atMs":0,"public":true,"storeKind":"dict","rowCount":0,"ready":true,"partial":false}]),
    );
    stop.players.clear();
    commit(&mut r, stop, &mut last);
    assert!(r.before_leave.is_none());
}

#[test]
fn cursor_folds_only_the_returned_prefix_and_preserves_sample_counts() {
    let (mut r, mut last) = (run(), 0);
    let mut sample = remote("ok");
    sample["count"] = json!(3);
    let log = json!({"kind":"log","side":"server","level":"output","message":"between","atMs":55});
    commit(
        &mut r,
        batch(1, json!([sample, log, sample, sample, sample, sample])),
        &mut last,
    );
    let query =
        |after| ActivityQuery::parse(json!({"show":"all","after_id":after,"limit":1})).unwrap();
    let page = r.activity(&query(0), 0, last, LIVE_PAGE_BYTES).unwrap();
    assert_eq!(page.through_id, Some(1));
    assert!(page.more && page.candidates.is_empty());
    assert_eq!(page.rows[0].kind, "occurrence");
    assert_eq!(page.rows[0].count, 3);
    let next = r.activity(&query(1), 0, last, LIVE_PAGE_BYTES).unwrap();
    assert_eq!(next.through_id, Some(2));
    let end = r.activity(&query(2), 0, last, LIVE_PAGE_BYTES).unwrap();
    assert_eq!(end.through_id, Some(6));
    assert_eq!(end.rows[0].kind, "busy");
    assert_eq!(end.rows[0].count, 12);
    assert_eq!(end.candidates.len(), 3);
    assert!(!end.more);
}

#[test]
fn unmirroring_restores_an_evicted_pin_and_respects_warning_level() {
    let (mut r, mut last) = (run(), 0);
    let log = json!({"kind":"log","side":"client","player":{"name":"Sam","id":42},"level":"error","message":"no price","atMs":1});
    commit(&mut r, batch(1, json!([log])), &mut last);
    let filler = Event::Log(
        serde_json::from_value(json!({"side":"server","level":"output","message":"hello"}))
            .unwrap(),
    );
    for _ in 0..LIVE_EVENTS_PER_RUN {
        r.observe(100, filler.clone(), &mut last).unwrap();
    }
    assert_eq!(r.find(1).unwrap().id, 1);
    let mut later = log;
    later["atMs"] = json!(700);
    let mut m = remote("handler_error");
    m["atMs"] = json!(1100);
    commit(&mut r, batch(11, json!([later, m])), &mut last);
    assert_eq!(r.find(1).unwrap().id, 1);
    assert_eq!(r.pins.len(), 2);
    assert_eq!(
        r.pin_bytes,
        r.pins
            .values()
            .filter(|g| g.latest.id <= r.info.evicted_through.unwrap())
            .map(|g| g.latest.bytes)
            .sum::<usize>()
    );
    let wrong = json!({"kind":"log","side":"server","level":"error","message":"RoGrid: remote \u{0060}@net/server/Shop:buy\u{0060} threw an error: no price","atMs":1100});
    commit(&mut r, batch(12, json!([wrong])), &mut last);
    assert_eq!(r.pins.len(), 3);
    m["call"] = json!("event");
    m["reason"] = json!("file:5: failed\nline two");
    let stack = json!({"kind":"log","side":"server","level":"error","message":"file:5: failed\nline two\ntrace","atMs":1101});
    commit(&mut r, batch(13, json!([stack, m])), &mut last);
    assert_eq!(r.pins.len(), 4);
}

#[test]
fn literal_matches_use_visible_paths_players_and_values() {
    let (mut r, mut last) = (run(), 0);
    let mut change = Change {
        wire: "@state/server/Shop:coins".into(),
        key: Key::Team {
            id: 1,
            name: "TeamBlue".into(),
        },
        path: "[team=1]".into(),
        op: "access".into(),
        viewers_before: vec![Player {
            name: "Ada".into(),
            id: 1,
        }],
        viewers_after: vec![Player {
            name: "Bob".into(),
            id: 2,
        }],
        before: None,
        after: Some(
            json!({"kind":"table","entries":[{"key":"pet","value":{"kind":"roblox","type":"Player","text":"Max"}}],"partial":true}),
        ),
    };
    r.observe(0, Event::State(change.clone()), &mut last)
        .unwrap();
    change.path = ".Sam".into();
    change.key = Key::Player {
        player: Player {
            name: "Sam".into(),
            id: 3,
        },
    };
    r.observe(0, Event::State(change), &mut last).unwrap();
    assert!(r.events.values().all(|e| e.partial));
    for term in [
        "Shop.coins.Sam",
        "TeamBlue",
        "Ada",
        "Bob",
        "pet: Player(Max)",
        "entries",
        "kind",
        "partial",
    ] {
        let q = ActivityQuery::parse(json!({"show":"all","match":term})).unwrap();
        assert_eq!(
            r.activity(&q, 0, last, LIVE_PAGE_BYTES)
                .unwrap()
                .rows
                .is_empty(),
            matches!(term, "entries" | "kind" | "partial"),
            "{term}"
        );
    }
}

#[test]
fn large_serialized_pages_preserve_complete_units_and_cursor() {
    let (mut r, mut last) = (run(), 0);
    let mut m = remote("ok");
    m["args"] = json!([{"name":"data","value":"x".repeat(22000)}]);
    let Data::Remote(m) = serde_json::from_value::<Record>(m).unwrap().data else {
        panic!()
    };
    for _ in 0..256 {
        r.observe(0, Event::Remote(m.clone()), &mut last).unwrap();
    }
    let q = ActivityQuery::parse(json!({"show":"all","after_id":0})).unwrap();
    let page = r.activity(&q, 0, last, LIVE_PAGE_BYTES).unwrap();
    assert!(cost(&page) <= LIVE_PAGE_BYTES && page.more);
    let cursor = page.through_id.unwrap();
    assert!(cursor < last);
    assert_eq!(page.rows[0].latest.id, cursor);
    assert!(page.candidates.iter().all(|e| e.id < cursor));
    let mut next = q;
    next.after_id = Some(cursor);
    assert_eq!(
        r.activity(&next, 0, last, LIVE_PAGE_BYTES)
            .unwrap()
            .through_id,
        Some(last)
    );
    let mut state = StatePage::default();
    let item: StateItem=serde_json::from_value(json!({"path":"Shop.x","wire":"x","storeKind":"dict","public":true,"ready":true,"rowCount":1,"viewers":[],"viewersPartial":false,"viewersScope":"row","partial":false,"value":"x".repeat(50000)})).unwrap();
    let mut room = LIVE_PAGE_BYTES - cost(&state);
    while state.push(item.clone(), &mut room) {}
    assert!(cost(&state) <= LIVE_PAGE_BYTES && state.more && !state.items.is_empty());
}

#[test]
fn places_without_runs_have_an_honest_selection_error() {
    let error = TelemetryStore::default()
        .select(None, None, vec!["arena".into(), "lobby".into()])
        .unwrap_err();
    assert_eq!(
        error,
        "No places have Play data yet. Set place to arena or lobby."
    );
}

#[test]
fn full_depth_values_round_trip_without_disabling_wire_validation() {
    let mut value = json!({"kind":"cut","reason":"depth"});
    for _ in 0..LIVE_MAX_RECURSION_DEPTH {
        value =
            json!({"kind":"table","entries":[{"key":"v","value":value}],"count":1,"partial":false});
    }
    let mut m = remote("ok");
    m["args"] = json!([{"name":"data","value":value}]);
    let raw = serde_json::to_vec(&m).unwrap();
    let mut b = batch(1, json!([]));
    b.records.push(decode_live(&raw).unwrap());
    assert!(b.prepare());
    let mut run = run();
    run.ingest(b, &mut 0).unwrap();
    let q = ActivityQuery::parse(json!({"show":"all"})).unwrap();
    let page = run.activity(&q, 0, 1, LIVE_PAGE_BYTES).unwrap();
    let raw = serde_json::to_vec(&json!({"data":page})).unwrap();
    let response: Value = decode_live(&raw).unwrap();
    let page: ActivityPage = serde_json::from_value(response["data"].clone()).unwrap();
    assert!(page.rows[0].latest.partial);
    assert_eq!(
        super::value(&json!({"kind":"cut","reason":"depth"}), true, 0),
        "<max depth>"
    );
    let malformed = format!(
        "{}0{}",
        "[".repeat(LIVE_JSON_DEPTH + 1),
        "]".repeat(LIVE_JSON_DEPTH + 1)
    );
    assert!(decode_live::<Value>(malformed.as_bytes()).is_err());
}

#[test]
fn large_rosters_values_arguments_and_field_changes_have_no_count_ceiling() {
    let wire = "@state/server/Game:inventory";
    let store = json!({"kind":"store","atMs":0,"wire":wire,"storeKind":"global","public":true,"rowCount":1,"ready":true,"partial":false,"snapshot":1});
    let row = |offset: usize| {
        let entries = (0..600)
            .map(|i| json!({"key":i,"value":offset+i}))
            .collect::<Vec<_>>();
        json!({"kind":"row","wire":wire,"atMs":1,"key":{"kind":"global"},"op":"put","exclusions":[],"viewersPartial":false,
          "value":{"kind":"table","count":entries.len(),"entries":entries,"partial":false}})
    };
    let mut baseline = row(0);
    baseline["snapshot"] = json!(1);
    let mut r = run();
    let mut last = 0;
    commit(
        &mut r,
        batch(
            1,
            json!([{"kind":"snapshot_begin","atMs":0,"snapshot":1},store,baseline,{"kind":"snapshot_end","atMs":2,"snapshot":1,"partial":false}]),
        ),
        &mut last,
    );
    let mut m = remote("ok");
    m["args"] = json!(
        (0..100)
            .map(|i| json!({"name":format!("arg{i}"),"value":"s".repeat(900)}))
            .collect::<Vec<_>>()
    );
    m["stack"] = json!(
        (1..100)
            .map(|line| json!({"source":"Shop","line":line}))
            .collect::<Vec<_>>()
    );
    let mut update = batch(2, json!([row(1), m]));
    update.players = (1..=128)
        .map(|id| Player {
            name: format!("P{id}"),
            id,
        })
        .collect();
    commit(&mut r, update, &mut last);
    assert_eq!(r.info.totals.state, 600);
    assert_eq!(r.info.players.len(), 128);
    let page = r
        .activity(
            &ActivityQuery::parse(json!({"show":"all","limit":1000})).unwrap(),
            0,
            last,
            LIVE_PAGE_BYTES,
        )
        .unwrap();
    assert_eq!(page.rows.len(), 601);
    let q = StateQuery::parse(json!({"path":"Game.inventory","limit":1000})).unwrap();
    assert_eq!(r.state_page(&q, LIVE_PAGE_BYTES).unwrap().items.len(), 601);
}

#[test]
fn previous_run_is_addressable_only_by_id_and_expires_on_next_play() {
    let mut store = TelemetryStore::default();
    let open = |n: u8| Open {
        run_id: format!("{n}{}", &RUN[1..]),
        build: BUILD.into(),
        build_mixed: false,
    };
    let mut first = None;
    for n in 1..=3 {
        let run = open(n);
        let mut b = batch(1, json!([remote("ok")]));
        b.run_id.clone_from(&run.run_id);
        b.terminal = true;
        store.open(None, 1, run).unwrap();
        store.commit(&None, 1, b).unwrap();
        let id = *first.get_or_insert(store.last);
        assert!(
            store
                .read(&None, None)
                .unwrap()
                .0
                .find(store.last)
                .is_some()
        );
        assert_eq!(store.read(&None, Some(id)).is_some(), n < 3);
        assert_eq!(store.select(None, Some(id), vec![]).is_ok(), n < 3);
        if n > 1 {
            assert!(store.open(None, 1, open(n - 1)).is_err());
        }
    }
}

#[test]
fn mirrors_expire_by_time_and_run_bytes_protect_pins_from_successes() {
    let (mut r, mut last) = (run(), 0);
    let problems = (0..150).map(|i|json!({"kind":"log","level":"error","message":format!("error {i}"),"side":"server","atMs":90})).collect();
    commit(&mut r, batch(1, Value::Array(problems)), &mut last);
    assert_eq!(r.mirrors.len(), 150);
    commit(&mut r, batch(6, json!([])), &mut last);
    assert_eq!(r.mirrors.len(), 0);
    let log: Log = serde_json::from_value(
        json!({"level":"output","message":"x".repeat(1024*1024),"side":"server"}),
    )
    .unwrap();
    for _ in 0..40 {
        r.observe(600, Event::Log(log.clone()), &mut last).unwrap();
    }
    assert!(r.event_bytes + r.pin_bytes + r.roster_bytes <= LIVE_RUN_MEMORY_BYTES);
    assert_eq!(r.pins.len(), 150);
    assert!(r.find(1).is_some());
    assert!(r.info.totals.evicted_events > 150);
}

#[test]
fn late_attach_commits_healthy_stores_alongside_invalid_rows_without_retries() {
    let (mut r, mut last) = (run(), 0);
    let seq = LIVE_REPLAY_BATCHES as u64 + 2;
    commit(&mut r, batch(seq, json!([])), &mut last);
    assert!(r.ack("live_ack").need_snapshot);
    let records = json!([
        {"kind":"snapshot_begin","atMs":1,"snapshot":1},
        {"kind":"store","atMs":1,"snapshot":1,"wire":"Game:score","storeKind":"global","public":true,"rowCount":1,"ready":true,"partial":false},
        {"kind":"store","atMs":1,"snapshot":1,"wire":"Game:bids","storeKind":"dict","public":false,"rowCount":0,"ready":true,"partial":true},
        {"kind":"row","atMs":1,"snapshot":1,"wire":"Game:score","key":{"kind":"global"},"op":"put","value":42,"exclusions":[],"viewersPartial":false},
        {"kind":"row","atMs":1,"snapshot":1,"wire":"Game:bids","key":{"kind":"string","value":"A"},"op":"invalid","grants":[],"viewersPartial":false},
        {"kind":"snapshot_end","atMs":1,"snapshot":1,"partial":false}
    ]);
    commit(&mut r, batch(seq + 1, records), &mut last);
    for i in 2..=4 {
        assert!(!r.ack("live_ack").need_snapshot);
        commit(&mut r, batch(seq + i, json!([])), &mut last);
    }
    let page = r
        .state_page(&StateQuery::default(), LIVE_PAGE_BYTES)
        .unwrap();
    assert!(!page.partial && page.items.len() == 2);
    assert!(page.items[0].partial && page.items[0].value.is_none());
    assert!(!page.items[1].partial);
    assert_eq!(page.items[1].value, Some(json!(42)));

    // An actual abort must preserve the last committed image and retry.
    commit(
        &mut r,
        batch(
            seq + 5,
            json!([
                {"kind":"snapshot_begin","atMs":1,"snapshot":2},
                {"kind":"snapshot_end","atMs":1,"snapshot":2,"partial":true}
            ]),
        ),
        &mut last,
    );
    assert!(r.ack("live_ack").need_snapshot);
    let page = r
        .state_page(&StateQuery::default(), LIVE_PAGE_BYTES)
        .unwrap();
    assert!(page.partial);
    assert_eq!(page.items[1].value, Some(json!(42)));
}

#[derive(Debug)]
pub(super) struct NoClone;
impl Clone for NoClone {
    fn clone(&self) -> Self {
        panic!("activity cloned a payload outside the returned page")
    }
}

#[test]
fn numeric_tables_are_heap_bounded_and_only_selected_rows_are_cloned() {
    let (mut r, mut last) = (run(), 0);
    let entries = (0..1000)
        .map(|i| json!({"key":i,"value":i}))
        .collect::<Vec<_>>();
    let table = json!({"kind":"table","count":entries.len(),"entries":entries,"partial":false});
    let mut m = remote("ok");
    m["args"] = json!([{"name":"data","value":table}]);
    let Data::Remote(mut m) = serde_json::from_value::<Record>(m).unwrap().data else {
        panic!()
    };
    for id in 1..=1500 {
        m.actor.as_mut().unwrap().id = id;
        r.observe(0, Event::Remote(m.clone()), &mut last).unwrap();
    }
    // Each entry occupies an array slot and a B-tree leaf. This lower
    // bound excludes headers, key buffers, and all outer event metadata.
    let minimum = 1000 * (size_of::<Value>() + 11 * size_of::<(String, Value)>());
    assert!(r.events.len() > 2 && r.info.totals.evicted_events > 0);
    assert!(r.events.len() * minimum <= r.event_bytes);
    assert!(r.event_bytes <= LIVE_RUN_MEMORY_BYTES);
    for (_, event) in r.events.range_mut(..last) {
        Arc::get_mut(event).unwrap().clone_guard = Some(NoClone);
    }
    let q = ActivityQuery::parse(json!({"show":"all","limit":1})).unwrap();
    let page = r.activity(&q, 0, last, LIVE_PAGE_BYTES).unwrap();
    assert_eq!(page.matched, r.events.len());
    assert_eq!(page.rows.len(), 1);
    assert!(Arc::ptr_eq(&page.rows[0].latest, &r.events[&last]));
    assert!(page.more);
    drop(page);

    // A cursor can return a single busy row with many folded contributors.
    // None of those contributors should be copied, either.
    for event in r.events.values_mut() {
        let Event::Remote(m) = &mut Arc::get_mut(event).unwrap().record else {
            panic!()
        };
        m.actor.as_mut().unwrap().id = 1;
    }
    let cursor = ActivityQuery::parse(json!({"show":"all","after_id":0,"limit":1})).unwrap();
    let page = r
        .for_query()
        .activity(&cursor, 0, last, LIVE_PAGE_BYTES)
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].count, r.events.len() as u64);
    assert_eq!(page.candidates.len(), r.events.len() - 1);
    assert!(
        page.candidates
            .iter()
            .all(|e| Arc::ptr_eq(e, &r.events[&e.id]))
    );
}

#[test]
fn rapid_problem_mirrors_pair_once_per_side_within_ack_timeout() {
    use std::time::{Duration, Instant};
    let mut remotes = Vec::new();
    let mut logs = Vec::new();
    for i in 0..500 {
        // Exercise both large groups of identical problems and sparse keys.
        let reason = if i % 2 == 0 {
            "repeated".into()
        } else {
            format!("problem {i}")
        };
        let mut m = remote("handler_error");
        m["reason"] = json!(reason);
        logs.push(
            json!({"kind":"log","side":"server","atMs":55,"level":"warning",
            "message":format!("RoGrid: remote `@net/server/Shop:buy` threw an error: {reason}")}),
        );
        logs.push(
            json!({"kind":"log","side":"client","atMs":56,"level":"error",
            "player":m["actor"],"message":reason}),
        );
        remotes.push(m);
    }
    for (first, second) in [(&logs, &remotes), (&remotes, &logs)] {
        let (mut r, mut last) = (run(), 0);
        let b = batch(
            1,
            Value::Array(first.iter().chain(second.iter().rev()).cloned().collect()),
        );
        let start = Instant::now();
        commit(&mut r, b, &mut last);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(r.info.totals.logs, 0);
        assert_eq!(r.info.totals.problem_occurrences, 500);
        assert_eq!(r.events.len(), 500);
        assert_eq!(r.pins.len(), 251);
        assert_eq!(r.pin_ids.len(), r.pins.len());
        assert_eq!(r.mirrors.len(), 0);
        assert_eq!(r.mirrors.bytes, 0);
        let page = r
            .activity(&ActivityQuery::default(), 0, last, LIVE_PAGE_BYTES)
            .unwrap();
        assert_eq!(page.matched, 251);
        assert!(page.rows.iter().any(|r| r.count == 250));
    }
}

#[test]
fn checkpoint_shares_table_allocations_but_charges_each_row_index() {
    let (mut r, mut last) = (run(), 0);
    let entries = (0..1000)
        .map(|i| json!({"key":i,"value":i}))
        .collect::<Vec<_>>();
    let table = json!({"kind":"table","count":entries.len(),"entries":entries,"partial":false});
    let store = json!({"kind":"store","atMs":0,"snapshot":1,"wire":"Game:items","storeKind":"global","public":true,"rowCount":1,"ready":true,"partial":false});
    let row = json!({"kind":"row","atMs":0,"snapshot":1,"wire":"Game:items","key":{"kind":"global"},"op":"put","value":table,"exclusions":[],"viewersPartial":false});
    let begin = json!({"kind":"snapshot_begin","atMs":0,"snapshot":1});
    let end = json!({"kind":"snapshot_end","atMs":0,"snapshot":1,"partial":false});
    commit(&mut r, batch(1, json!([begin, store, row, end])), &mut last);
    let original = r.state.bytes;
    assert!(original > cost(&table) * 10);
    commit(&mut r, batch(2, json!([begin, store, row])), &mut last);
    let (_, staged) = r.staging.as_ref().unwrap();
    assert_eq!(staged.bytes, original);
    assert!(staged.shared_bytes > cost(&table) * 10);
    assert!(staged.shared_bytes < staged.bytes);
    commit(&mut r, batch(3, json!([end])), &mut last);
    assert_eq!(r.state.bytes, original);
    assert_eq!(r.state.shared_bytes, 0);
    assert!(!r.needs_snapshot);
}
