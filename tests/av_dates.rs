use chrono::{Local, TimeZone};
use obobsang::{
    Error, Store,
    av::{CellEdit, Table},
};
use serde_json::{Value, json};
use std::fs;

// This day has 23 hours in New York. Construct the next midnight independently.
fn at(day: u32, hour: u32) -> i64 {
    // Some zones skip midnight on 9 March. Use the following week there.
    let shift = if Local
        .with_ymd_and_hms(2025, 3, 9, 0, 0, 0)
        .single()
        .is_none()
    {
        7
    } else {
        0
    };
    Local
        .with_ymd_and_hms(2025, 3, day + shift, hour, 0, 0)
        .single()
        .unwrap()
        .timestamp_millis()
}

fn sample() -> Value {
    let titles = (1..=6)
        .map(|i| {
            json!({"id":format!("t{i}"),"keyID":"title","type":"block","isDetached":true,
        "blockID":format!("r{i}"),"block":{"content":format!("Task {i}")}})
        })
        .collect::<Vec<_>>();
    let mut dates = vec![];
    for (i, start, end, day) in [
        (1, at(9, 0), at(10, 11), false),
        (2, at(10, 0) - 1, 0, false),
        (3, at(8, 0), at(9, 0), true),
        (5, 0, 0, true),
        (6, at(10, 0), 0, true),
    ] {
        dates.push(
            json!({"id":format!("d{i}"),"type":"date","blockID":format!("r{i}"),"keyID":"due",
            "createdAt":123,"updatedAt":124,"custom":"preserve","date":{
                "content":start,"isNotEmpty":start!=0,"content2":end,"hasEndDate":end!=0,
                "isNotEmpty2":end!=0,"isNotTime":day,"formattedContent":"stale","extension":7}}),
        );
    }
    json!({"spec":17,"id":"a","name":"日程","custom":3,"keyValues":[
        {"key":{"id":"title","name":"任务","type":"block"},"values":titles},
        {"key":{"id":"due","name":"截止","type":"date","date":{"autoFillNow":false}},"values":dates},
        {"key":{"id":"state","type":"select","name":"状态","options":[{"name":"A","color":"1"},{"name":"B","color":"2"}]},
            "values":[
                {"id":"s1","type":"select","keyID":"state","blockID":"r1","mSelect":[{"content":"A","color":"1"}]},
                {"id":"s2","type":"select","keyID":"state","blockID":"r2","mSelect":[{"content":"A","color":"1"}]},
                {"id":"s3","type":"select","keyID":"state","blockID":"r3","mSelect":[{"content":"B","color":"2"}]}]}
    ],"views":[
        {"id":"v","type":"table","table":{},"itemIds":["r1","r2","r3","r4","r5","r6"]},
        {"id":"hidden","type":"table","table":{"columns":[{"id":"title"},{"id":"due","hidden":true}]},"itemIds":["r6","r5","r4","r3","r2","r1"]},
        {"id":"g","type":"gallery","gallery":{"fields":[{"id":"title"}]},"itemIds":["r6","r5","r4","r3","r2","r1"]}
    ]})
}
fn fixture(doc: &Value) -> (Store, i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(data).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    (db, book, id)
}

fn current(db: &Store, book: i64) -> Value {
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("export");
    db.export_current(book, &out).unwrap();
    serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap()
}

fn edit(row: &str, start: Option<i64>, end: Option<i64>, day: bool) -> CellEdit {
    CellEdit {
        column: "due".into(),
        row: row.into(),
        text: json!({"start":start,"end":end,"date_only":day}).to_string(),
    }
}
fn stored<'a>(doc: &'a Value, row: &str) -> &'a Value {
    doc["keyValues"][1]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["blockID"] == row)
        .unwrap()
}
fn ids(table: &Table) -> Vec<&str> {
    table.rows.iter().map(|row| row.id.as_str()).collect()
}

#[test]
fn edit_create_clear_and_round_trip_without_losing_native_metadata() {
    let doc = sample();
    let (db, book, id) = fixture(&doc);
    let view = db.table(id).unwrap();
    let d = view.rows[0].cells[1].date.as_ref().unwrap();
    assert_eq!(d.start, Some(at(9, 0)));
    assert_eq!(d.end, Some(at(10, 11)));
    assert!(!d.date_only);
    assert!(view.rows[2].cells[1].date.as_ref().unwrap().date_only);
    assert!(view.rows[3].cells[1].editable);
    assert!(view.rows[0].cells[0].date.is_none());
    db.save_table(
        id,
        1,
        vec![
            edit("r1", Some(at(10, 0)), None, true),
            edit("r4", Some(at(8, 14) + 321), Some(at(10, 15) + 987), false),
            edit("r3", None, None, true),
        ],
    )
    .unwrap();
    let saved = current(&db, book);
    assert_eq!(saved["views"], doc["views"]);
    assert_eq!(saved["keyValues"][0], doc["keyValues"][0]);
    assert_eq!(saved["keyValues"][1]["key"], doc["keyValues"][1]["key"]);
    assert_eq!(stored(&saved, "r2"), stored(&doc, "r2"));
    let first = stored(&saved, "r1");
    for key in ["id", "blockID", "keyID", "createdAt", "custom"] {
        assert_eq!(first[key], stored(&doc, "r1")[key]);
    }
    assert_eq!(first["date"]["extension"], 7);
    assert_eq!(first["date"]["content"], at(10, 0));
    assert_eq!(first["date"]["isNotTime"], true);
    assert_ne!(first["date"]["formattedContent"], "stale");
    for row in ["r1", "r3"] {
        let date = &stored(&saved, row)["date"];
        assert_eq!(date["hasEndDate"], false);
        assert_eq!(date["isNotEmpty2"], false);
        assert_eq!(date["content2"], 0);
    }
    let cleared = stored(&saved, "r3");
    assert_eq!(cleared["date"]["isNotEmpty"], false);
    assert_eq!(cleared["date"]["content"], 0);
    assert_eq!(cleared["id"], "d3");
    let new = stored(&saved, "r4");
    assert_eq!(new["type"], "date");
    assert_eq!(new["keyID"], "due");
    assert!(!new["id"].as_str().unwrap().is_empty());
    assert_eq!(new["date"]["hasEndDate"], true);
    assert_eq!(new["date"]["isNotEmpty2"], true);
    let (reopened, _, resource) = fixture(&saved);
    let table = reopened.table(resource).unwrap();
    let new = table.rows[3].cells[1].date.as_ref().unwrap();
    assert_eq!(new.start, Some(at(8, 14) + 321));
    assert_eq!(new.end, Some(at(10, 15) + 987));
    assert!(!new.date_only);
    assert_eq!(table.rows[2].cells[1].date.as_ref().unwrap().start, None);
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("snapshot");
    db.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("storage/av/a.json")).unwrap(),
        doc.to_string()
    );
}

#[test]
fn bad_payload_and_stale_revision_roll_back_the_whole_edit() {
    let doc = sample();
    let (db, book, id) = fixture(&doc);
    let valid = || edit("r1", Some(at(8, 0)), None, true);
    let mut invalid = vec![
        edit("r4", Some(0), None, false),
        edit("r4", None, Some(at(9, 0)), false),
        edit("r4", Some(at(9, 0)), Some(at(8, 0)), false),
        edit("r4", Some(i64::MAX), None, false),
        edit("missing", Some(at(9, 0)), None, true),
    ];
    for payload in [
        json!({"start":at(8,0),"end":null}),
        json!({"start":null,"date_only":true}),
        json!({"start":1.25,"end":null,"date_only":false}),
        json!({"start":at(8,0),"end":null,"date_only":true,"extra":"lost"}),
        json!("2025-03-08"),
    ] {
        let mut e = edit("r4", None, None, true);
        e.text = payload.to_string();
        invalid.push(e);
    }
    let title = || CellEdit {
        column: "title".into(),
        row: "r1".into(),
        text: "不得保留".into(),
    };
    assert!(db.save_table(id, 1, vec![valid(), valid()]).is_err());
    for e in invalid {
        let text = e.text.clone();
        assert!(
            db.save_table(id, 1, vec![title(), valid(), e]).is_err(),
            "{text}"
        );
    }
    assert_eq!(db.table(id).unwrap().revision, 1);
    assert_eq!(current(&db, book), doc);
    db.save_table(id, 1, vec![valid()]).unwrap();
    let saved = current(&db, book);
    assert!(matches!(
        db.save_table(id, 1, vec![edit("r1", None, None, true)]),
        Err(Error::Conflict)
    ));
    assert_eq!(current(&db, book), saved);
}

fn rule(op: &str, endpoint: &str, day: Option<i64>, until: Option<i64>) -> Value {
    let mut value = json!({"type":"date"});
    if let Some(start) = day {
        value["date"] = json!({"content":start,"isNotEmpty":true,"isNotTime":true});
        if let Some(end) = until {
            value["date"]["content2"] = json!(end);
            value["date"]["isNotEmpty2"] = json!(true);
            value["date"]["hasEndDate"] = json!(true);
        }
    }
    let mut leaf = json!({"column":"due","operator":op,"value":value});
    if !endpoint.is_empty() {
        leaf["dateEndpoint"] = json!(endpoint);
    }
    json!([{"column":"","operator":"","value":null,"combination":"and","filters":[leaf]}])
}

#[test]
fn fixed_local_day_filters_include_both_boundaries_and_respect_the_requested_endpoint() {
    let (db, _, id) = fixture(&sample());
    let target = Some(at(9, 0));
    for (i, (op, endpoint, start, until, expected)) in [
        ("=", "start", target, None, vec!["r1", "r2"]),
        ("=", "end", target, None, vec!["r2", "r3"]),
        ("!=", "start", target, None, vec!["r3", "r6"]),
        ("<", "start", target, None, vec!["r3"]),
        ("<=", "start", target, None, vec!["r1", "r2", "r3"]),
        (">", "start", target, None, vec!["r6"]),
        (">=", "end", Some(at(10, 0)), None, vec!["r1", "r6"]),
        (
            "Is between",
            "start",
            Some(at(8, 0)),
            target,
            vec!["r1", "r2", "r3"],
        ),
        ("Is empty", "end", None, None, vec!["r4", "r5"]),
        ("Is not empty", "", None, None, vec!["r1", "r2", "r3", "r6"]),
    ]
    .into_iter()
    .enumerate()
    {
        let filters = rule(op, endpoint, start, until);
        db.set_table_filters(id, i as i64 + 1, "v", filters.clone())
            .unwrap_or_else(|e| panic!("{filters}: {e}"));
        let view = db.table(id).unwrap();
        assert!(view.filter_error.is_none() && view.has_filters && view.can_edit_filters);
        assert_eq!(view.total_rows, 6);
        assert_eq!(ids(&view), expected, "{filters}");
    }
}

#[test]
fn hidden_date_changes_recompute_table_groups_and_gallery_rows() {
    let (db, book, id) = fixture(&sample());
    db.set_table_group(id, 1, "hidden", Some("state"), true)
        .unwrap();
    let start = rule("=", "start", Some(at(9, 0)), None);
    let end = rule("=", "end", Some(at(9, 0)), None);
    db.set_table_filters(id, 2, "hidden", start.clone())
        .unwrap();
    db.set_table_filters(id, 3, "g", end.clone()).unwrap();
    let table = db.table_view(id, "hidden").unwrap();
    assert!(!table.columns.iter().any(|c| c.id == "due"));
    assert!(
        table
            .filter_fields
            .iter()
            .any(|c| c.id == "due" && c.kind == "date")
    );
    assert_eq!(ids(&table), ["r2", "r1"]);
    let groups = table.grouping.unwrap().groups;
    assert_eq!(groups[0].rows, ["r2", "r1"]);
    assert!(groups[1].hidden && groups[1].rows.is_empty());
    let gallery = db.gallery_view(id, "g").unwrap();
    assert_eq!(gallery.columns.len(), 1);
    assert_eq!(ids(&gallery), ["r3", "r2"]);
    db.save_table(
        id,
        4,
        vec![
            edit("r1", None, None, true),
            edit("r2", Some(at(8, 0)), None, true),
            edit("r3", Some(at(9, 10)), Some(at(10, 14)), false),
            edit("r4", Some(at(8, 0)), Some(at(9, 0)), true),
        ],
    )
    .unwrap();
    let table = db.table_view(id, "hidden").unwrap();
    assert_eq!(ids(&table), ["r3"]);
    let after = table.grouping.unwrap().groups;
    assert!(after[0].hidden && !after[1].hidden);
    assert_eq!(after[1].rows, ["r3"]);
    assert_eq!(ids(&db.gallery_view(id, "g").unwrap()), ["r4"]);
    let saved = current(&db, book);
    let stored_view = &saved["views"][1];
    assert_eq!(stored_view["filters"], start);
    assert_eq!(saved["views"][2]["filters"], end);
    let cache = stored_view["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == groups[0].id)
        .unwrap();
    assert_eq!(cache["groupItemIds"], json!(["r2", "r1"]));
    assert_eq!(cache["groupHidden"], 1);
    let (reopened, _, resource) = fixture(&saved);
    assert_eq!(ids(&reopened.gallery_view(resource, "g").unwrap()), ["r4"]);
}

#[test]
fn imported_reverse_range_and_missing_end_are_evaluated_without_rewriting() {
    let mut doc = sample();
    doc["views"][0]["filters"] = rule("Is between", "start", Some(at(9, 12)), Some(at(8, 12)));
    doc["views"][1]["filters"] = rule("=", "end", Some(at(9, 0)), None);
    doc["keyValues"][1]["values"][1]["date"]["hasEndDate"] = json!(true);
    let (db, book, id) = fixture(&doc);
    let view = db.table(id).unwrap();
    assert!(view.filter_error.is_none());
    assert_eq!(ids(&view), ["r1", "r2", "r3"]);
    let hidden = db.table_view(id, "hidden").unwrap();
    assert_eq!(ids(&hidden), ["r3"]);
    assert_eq!(current(&db, book), doc);
}

#[test]
fn invalid_date_filters_cannot_replace_a_valid_view() {
    let (db, book, id) = fixture(&sample());
    db.set_table_filters(id, 1, "v", rule("=", "end", Some(at(9, 0)), None))
        .unwrap();
    let before = current(&db, book);
    for filters in [
        rule("=", "bogus", Some(at(9, 0)), None),
        rule("=", "start", Some(0), None),
        rule("=", "start", Some(i64::MAX), None),
        rule("Contains", "start", Some(at(9, 0)), None),
        rule("Is between", "start", Some(at(8, 0)), None),
        rule("=", "start", None, None),
    ] {
        assert!(
            db.set_table_filters(id, 2, "v", filters.clone()).is_err(),
            "{filters}"
        );
    }
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), before);
}

#[test]
fn relative_range_uses_the_current_local_calendar_and_rejects_invalid_offsets() {
    let (db, book, id) = fixture(&sample());
    let now = Local::now();
    // Leave enough distance from each boundary to tolerate crossing midnight.
    let from_now = |days| Some((now + chrono::Duration::days(days)).timestamp_millis());
    db.save_table(
        id,
        1,
        vec![
            edit("r1", from_now(-30), None, false),
            edit("r2", from_now(-3), None, false),
            edit("r3", from_now(3), None, false),
            edit("r6", from_now(30), None, false),
        ],
    )
    .unwrap();
    let mut filters = rule("Is between", "start", None, None);
    filters[0]["filters"][0]["relativeDate"] = json!({"count":7,"unit":0,"direction":-1});
    filters[0]["filters"][0]["relativeDate2"] = json!({"count":7,"unit":0,"direction":1});
    db.set_table_filters(id, 2, "v", filters.clone()).unwrap();
    let table = db.table(id).unwrap();
    assert_eq!(ids(&table), ["r2", "r3"]);
    assert_eq!(table.filters, filters);
    let saved = current(&db, book);
    for (key, value) in [("count", 0), ("count", 1000), ("direction", 2), ("unit", 4)] {
        let mut invalid = filters.clone();
        invalid[0]["filters"][0]["relativeDate"][key] = json!(value);
        assert!(
            db.set_table_filters(id, 3, "v", invalid).is_err(),
            "{key} {value}"
        );
    }
    assert_eq!(current(&db, book), saved);
}

#[test]
fn unsupported_rendering_and_ambiguous_dates_stay_read_only() {
    for (path, key, value) in [
        ("/keyValues/1/key", "dateFormat", json!("lunar")),
        ("/keyValues/1/key", "renderTemplate", json!("{{.content}}")),
        ("/keyValues/1/values/0/date", "isNotEmpty", json!(false)),
    ] {
        let mut doc = sample();
        doc.pointer_mut(path).unwrap()[key] = value;
        let (db, book, id) = fixture(&doc);
        let table = db.table(id).unwrap();
        assert!(!table.rows[0].cells[1].editable, "{key}");
        assert!(
            db.save_table(id, 1, vec![edit("r1", None, None, true)])
                .is_err()
        );
        assert_eq!(current(&db, book), doc);
    }
}

#[test]
fn imported_not_equal_date_filter_excludes_empty_dates() {
    let mut doc = sample();
    doc["views"][0]["filters"] = rule("!=", "end", Some(at(9, 0)), None);
    let (db, book, id) = fixture(&doc);
    let table = db.table(id).unwrap();
    assert!(table.filter_error.is_none());
    assert_eq!(ids(&table), ["r1", "r6"]);
    assert_eq!(current(&db, book), doc);
}

#[test]
fn gallery_sorts_a_hidden_date_by_the_selected_instant_with_empty_values_last() {
    let mut doc = sample();
    doc["keyValues"][1]["key"]["dateFormat"] = json!("day-month-year");
    for (order, endpoint, expected) in [
        ("ASC", "start", ["r3", "r1", "r2", "r6", "r5", "r4"]),
        ("DESC", "start", ["r6", "r2", "r1", "r3", "r5", "r4"]),
        ("ASC", "end", ["r3", "r2", "r6", "r1", "r5", "r4"]),
        ("DESC", "end", ["r1", "r6", "r2", "r3", "r5", "r4"]),
    ] {
        doc["views"][2]["sorts"] = json!([{"column":"due","order":order,"dateEndpoint":endpoint}]);
        let (db, book, id) = fixture(&doc);
        let gallery = db.gallery_view(id, "g").unwrap();
        assert_eq!(ids(&gallery), expected);
        assert_eq!(gallery.columns.len(), 1);
        assert!(gallery.rows.iter().all(|row| row.cells.len() == 1));
        assert_eq!(current(&db, book), doc);
    }
}
