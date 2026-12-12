use obobsang::{
    Error, Store,
    av::{BoardMove, CellEdit, NewCard, Table, VisualConfig},
};
use serde_json::{Value, json};
use std::fs;
use tempfile::tempdir;

fn sample() -> Value {
    json!({"id":"demo","name":"项目","spec":8,"extra":{"keep":true},
    "keyValues":[{"key":{"id":"p","name":"标题","type":"block"},"values":[
        {"id":"a","keyID":"p","blockID":"r1","type":"block","isDetached":true,"block":{"content":"甲","ext":42}},
        {"id":"b","keyID":"p","blockID":"r2","type":"block","isDetached":true,"block":{"content":"乙"}},
        {"id":"c","keyID":"p","blockID":"r3","type":"block","isDetached":true,"block":{"content":"丙"}}
    ]},{"key":{"id":"m","type":"mSelect","name":"主题","options":[{"name":"A","color":"1"},{"name":"B","color":"2"},{"name":"C","color":"3"}]},
        "values":[{"id":"m1","keyID":"m","type":"mSelect","blockID":"r1","mSelect":[{"content":"A","color":"1"},{"content":"B","color":"2"}],"extra":"keep"},
        {"id":"m2","keyID":"m","type":"mSelect","blockID":"r2","mSelect":[{"content":"A","color":"1"}]}]}],
    "views":[{"id":"v","name":"表格","type":"table","itemIds":["r2","r1","r3"],"table":{"columns":[{"id":"p","width":"100px"},{"id":"m","hidden":true}]}}]})
}
const PATH: &str = "storage/av/demo.json";
struct Db {
    store: Store,
    book: i64,
    id: i64,
}
impl Db {
    fn new(value: &Value) -> Self {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("one/.siyuan")).unwrap();
        fs::create_dir_all(root.join("storage/av")).unwrap();
        fs::write(root.join("one/.siyuan/conf.json"), br#"{"name":"one"}"#).unwrap();
        fs::write(root.join(PATH), value.to_string()).unwrap();
        let mut store = Store::open(":memory:").unwrap();
        let book = store.import_workspace(root).unwrap().books[0];
        let id = store
            .resources(book)
            .unwrap()
            .into_iter()
            .find(|r| r.path == PATH)
            .unwrap()
            .id;
        Self { store, book, id }
    }
    fn value(&self, original: bool) -> Value {
        let dir = tempdir().unwrap();
        let out = dir.path().join("data");
        if original {
            self.store.export_snapshot(self.book, &out)
        } else {
            self.store.export_current(self.book, &out)
        }
        .unwrap();
        serde_json::from_slice(&fs::read(out.join(PATH)).unwrap()).unwrap()
    }
    fn create(&self, revision: i64, config: VisualConfig) -> String {
        self.store
            .configure_visual(self.id, revision, None, "进度", config)
            .unwrap()
    }
    fn view(&self, view: &str) -> Table {
        self.store.visual_view(self.id, view).unwrap()
    }
}
fn board(fresh: bool) -> VisualConfig {
    VisualConfig::Kanban {
        field: if fresh { "" } else { "m" }.into(),
        new_field: fresh.then(|| "状态".into()),
        hide_empty: false,
        width: 305,
        fill: true,
        labels: true,
        empty: false,
    }
}
fn calendar() -> VisualConfig {
    VisualConfig::Calendar {
        date: String::new(),
        new_field: Some("日期".into()),
        color: String::new(),
        week_start: 0,
        row_limit: 5,
        labels: true,
    }
}
fn group(t: &Table, name: &str) -> String {
    t.grouping
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .find(|g| g.label == name)
        .unwrap()
        .id
        .clone()
}
fn movement(t: &Table, from: &str, to: &str, after: &str) -> BoardMove {
    BoardMove {
        row: "r1".into(),
        from: group(t, from),
        to: group(t, to),
        after: after.into(),
    }
}

#[test]
fn native_board_move_reorder_clear_preserves_unknowns_and_snapshot() {
    let src = sample();
    let db = Db::new(&src);
    let view = db.create(1, board(false));
    let t = db.view(&view);
    assert!(t.visual.as_ref().unwrap().can_move);
    assert_eq!(t.visual.as_ref().unwrap().cards.width, 305);
    for edit in [
        movement(&t, "A", "B", ""),
        movement(&t, "A", "C", "r2"),
        movement(&t, "C", "A", ""),
    ] {
        assert!(db.store.move_board_card(db.id, 2, &view, edit).is_err());
    }
    assert_eq!(db.view(&view).revision, 2);
    db.store
        .move_board_card(db.id, 2, &view, movement(&t, "A", "A", ""))
        .unwrap();
    assert_eq!(db.value(false)["keyValues"], src["keyValues"]);
    let t = db.view(&view);
    assert_eq!(
        t.grouping
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .find(|g| g.label == "A")
            .unwrap()
            .rows,
        ["r1", "r2"]
    );
    assert!(matches!(
        db.store
            .move_board_card(db.id, 2, &view, movement(&t, "A", "C", "")),
        Err(Error::Conflict)
    ));
    db.store
        .move_board_card(db.id, 3, &view, movement(&t, "A", "C", ""))
        .unwrap();
    let doc = db.value(false);
    assert_eq!(doc["views"][0], src["views"][0]);
    assert_eq!(doc["keyValues"][0]["values"][0]["block"]["ext"], 42);
    let cell = &doc["keyValues"][1]["values"][0];
    assert_eq!(
        cell["mSelect"],
        json!([{"content":"B","color":"2"},{"content":"C","color":"3"}])
    );
    assert_eq!(cell["extra"], "keep");
    db.store
        .move_board_card(db.id, 4, &view, movement(&t, "C", "", "r3"))
        .unwrap();
    let doc = db.value(false);
    assert!(doc["keyValues"][1]["values"][0].get("mSelect").is_none());
    assert_eq!(doc["keyValues"][1]["values"][0]["extra"], "keep");
    assert_eq!(db.value(true), src);
}
#[test]
fn create_status_and_date_with_sparse_cells_and_add_rows() {
    let db = Db::new(&sample());
    let b = db.create(1, board(true));
    let t = db.view(&b);
    assert!(t.visual.as_ref().unwrap().can_add);
    let card = NewCard::Kanban {
        group: group(&t, "进行中"),
    };
    let row = db
        .store
        .add_visual_card(db.id, 2, "待确认", &b, card)
        .unwrap();
    let t = db.view(&b);
    assert_eq!(
        t.grouping
            .unwrap()
            .groups
            .iter()
            .find(|g| g.label == "进行中")
            .unwrap()
            .rows,
        [row]
    );
    let c = db.create(3, calendar());
    let t = db.view(&c);
    assert_eq!(t.columns.len(), 1);
    let visual = t.visual.unwrap();
    assert!(visual.can_add);
    assert_eq!(visual.calendar.as_ref().unwrap().week_start, 0);
    let field = visual.calendar.unwrap().date;
    let day = 1772870400000;
    let prior = db.value(false);
    assert_eq!(prior["spec"], 10);
    for invalid in [0, i64::MAX] {
        assert!(
            db.store
                .add_visual_card(db.id, 4, "无效", &c, NewCard::Calendar { day: invalid })
                .is_err()
        );
    }
    assert_eq!(db.value(false), prior);
    let new = db
        .store
        .add_visual_card(db.id, 4, "日期测试", &c, NewCard::Calendar { day })
        .unwrap();
    let item = &db.view(&c).visual.unwrap().items[&new];
    assert!(item.date_editable);
    assert_eq!(item.date.unwrap().start, Some(day));
    let end = day + 82_800_000;
    let date = CellEdit {
        column: field,
        row: new.clone(),
        text: json!({"start":day+789,"end":end,"date_only":false}).to_string(),
    };
    db.store.save_table(db.id, 5, vec![date]).unwrap();
    let updated = db.view(&c).visual.unwrap().items[&new].date.unwrap();
    assert_eq!(
        (updated.start, updated.end, updated.date_only),
        (Some(day + 789), Some(end), false)
    );
    assert_eq!(db.view(&b).visual.unwrap().items[&new].title, "日期测试");
    assert_eq!(db.store.table(db.id).unwrap().rows.len(), 5);
}

#[test]
fn invalid_settings_and_folded_sorted_or_filtered_moves_are_atomic() {
    let db = Db::new(&sample());
    let mut bad = calendar();
    if let VisualConfig::Calendar { week_start, .. } = &mut bad {
        *week_start = 7;
    }
    assert!(
        db.store
            .configure_visual(db.id, 1, None, "bad", bad)
            .is_err()
    );
    assert_eq!(db.value(false), sample());
    let b = db.create(1, board(false));
    let t = db.view(&b);
    let mut source = db.value(false);
    let mut sorted = source.clone();
    sorted["views"][1]["sorts"] = json!([{"column":"p","order":"ASC"}]);
    let sorted = Db::new(&sorted);
    assert!(!sorted.view(&b).visual.unwrap().can_move);
    assert!(
        sorted
            .store
            .move_board_card(sorted.id, 1, &b, movement(&t, "A", "C", ""))
            .is_err()
    );
    db.store
        .fold_table_group(db.id, 2, &b, &group(&t, "A"), true)
        .unwrap();
    assert!(
        db.store
            .move_board_card(db.id, 3, &b, movement(&t, "A", "C", ""))
            .is_err()
    );
    assert_eq!(db.view(&b).revision, 3);
    source["views"][1]["filters"] =
        json!([{"column":"p","operator":"=","value":{"type":"block","block":{"content":"乙"}}}]);
    let filtered = Db::new(&source);
    assert_eq!(filtered.view(&b).rows.len(), 1);
    assert!(
        filtered
            .store
            .move_board_card(filtered.id, 1, &b, movement(&t, "A", "C", ""))
            .is_err()
    );
    assert_eq!(filtered.value(false), source);
}

#[test]
fn old_layout_preserves_filter_sort_order_preset_and_original_source() {
    let mut src = sample();
    src["spec"] = json!(1);
    let v = &mut src["views"][0];
    v["table"]["rowIds"] = v.as_object_mut().unwrap().remove("itemIds").unwrap();
    v["table"]["sorts"] = json!([{"column":"p","order":"DESC"}]);
    v["table"]["filters"] =
        json!([{"column":"p","operator":"=","value":{"type":"block","block":{"content":"乙"}}}]);
    src["views"].as_array_mut().unwrap().push(json!({"type":"gallery","id":"g","gallery":{"cardSize":0,"cardAspectRatio":6,"fields":[{"id":"p"}]}}));
    let db = Db::new(&src);
    let b = db.create(1, board(false));
    let v = &db.value(false)["views"];
    assert_eq!(v[0]["itemIds"], src["views"][0]["table"]["rowIds"]);
    assert_eq!(v[0]["sorts"], src["views"][0]["table"]["sorts"]);
    assert_eq!(
        v[0]["filters"][0]["filters"],
        src["views"][0]["table"]["filters"]
    );
    assert_eq!(v[1]["gallery"]["cardWidth"], 180);
    assert_eq!(v[1]["gallery"]["cardAspectRatioValue"], 1.);
    assert_eq!(db.store.table(db.id).unwrap().rows.len(), 1);
    let t = db.view(&b);
    assert!(t.visual.as_ref().unwrap().can_add);
    let add = NewCard::Kanban {
        group: group(&t, "A"),
    };
    db.store.add_visual_card(db.id, 2, "测试", &b, add).unwrap();
    assert_eq!(db.store.table(db.id).unwrap().rows.len(), 1);
    assert_eq!(db.value(true), src);
}

#[test]
fn refuse_corrupt_rank_alias_or_timestamp_without_touching_other_rows() {
    let db = Db::new(&sample());
    let b = db.create(1, board(false));
    let t = db.view(&b);
    for (path, invalid) in [
        ("/views/1/groups/0/groupItemIds", json!(["r1", "r1"])),
        (
            "/keyValues/0/values/0/block",
            json!({"content":"甲","updated":"future"}),
        ),
        ("/views/1/groups/1/groupHidden", json!(20)),
    ] {
        let mut doc = db.value(false);
        *doc.pointer_mut(path).unwrap() = invalid;
        let bad = Db::new(&doc);
        assert!(
            bad.store
                .move_board_card(bad.id, 1, &b, movement(&t, "A", "C", ""))
                .is_err()
        );
        assert_eq!(bad.value(false), doc);
    }
    let mut doc = db.value(false);
    doc["views"][1]["groups"][0]["groupItemIDs"] = json!(["r2"]);
    let bad = Db::new(&doc);
    assert!(
        bad.store
            .move_board_card(bad.id, 1, &b, movement(&t, "A", "C", ""))
            .is_err()
    );
    assert_eq!(bad.value(false), doc);
}

#[test]
fn calendar_settings_preserve_extensions_and_invalid_ranges_stay_read_only() {
    let source = Db::new(&sample());
    let c = source.create(1, calendar());
    let mut src = source.value(false);
    let date = src["views"][1]["calendar"]["settings"]["dateKeyID"]
        .as_str()
        .unwrap()
        .to_owned();
    src["views"][1]["calendar"]["settings"]["future"] = json!([42]);
    src["keyValues"][2]["values"] = json!([
        {"type":"date","keyID":date,"id":"d1","blockID":"r1","date":{"isNotEmpty":true,"content":300,"hasEndDate":true,"isNotEmpty2":true,"content2":200}},
        {"type":"date","keyID":date,"id":"d2","blockID":"r2","date":{"isNotEmpty":false,"hasEndDate":true,"isNotEmpty2":true,"content2":100}},
    ]);
    let db = Db::new(&src);
    let v = db.view(&c).visual.unwrap();
    assert_eq!(v.items["r1"].date.unwrap().end, None);
    assert_eq!(v.items["r2"].date.unwrap().start, Some(100));
    assert!(!v.items["r1"].date_editable && !v.items["r2"].date_editable);
    let cfg = VisualConfig::Calendar {
        date,
        color: String::new(),
        new_field: None,
        week_start: 6,
        row_limit: -1,
        labels: false,
    };
    db.store
        .configure_visual(db.id, 1, Some(&c), "计划", cfg)
        .unwrap();
    let out = db.value(false);
    assert_eq!(out["keyValues"], src["keyValues"]);
    let s = &out["views"][1]["calendar"]["settings"];
    assert_eq!(s["future"], json!([42]));
    assert_eq!(s["rowLimit"], -1);
    assert_eq!(s["weekStart"], 6);
    assert!(s.get("displayFieldName").is_none());
}

#[test]
fn remember_views_per_block_checks_both_revisions_and_restores_previous_choice() {
    let mut db = Db::new(&sample());
    let block = |id: &str| json!({"Type":"NodeAttributeView","ID":id,"Properties":{"id":id,"custom-sy-av-view":"v","extra":"keep"},"AttributeViewType":"table","AttributeViewID":"demo"});
    let body = json!({"Type":"NodeDocument","Spec":"2","ID":"doc","Properties":{"title":"测试"},"Children":[block("one"),block("two")]});
    let note = db.store.import(db.book, vec![body.to_string()]).unwrap()[0];
    let b = db.create(1, board(false));
    let c = db.create(2, calendar());
    assert!(matches!(
        db.store.set_database_view(note, 1, "one", db.id, 2, &b),
        Err(Error::Conflict)
    ));
    db.store
        .set_database_view(note, 1, "one", db.id, 3, &b)
        .unwrap();
    let first = db.store.database_view(note, 2, "one").unwrap();
    assert_eq!(first.layout, "kanban");
    assert!(first.explicit && !first.gallery);
    assert_eq!(
        db.store.database_view(note, 2, "two").unwrap().layout,
        "table"
    );
    assert!(
        db.store
            .set_database_view(note, 1, "one", db.id, 3, &c)
            .is_err()
    );
    db.store
        .set_database_view(note, 2, "one", db.id, 3, &c)
        .unwrap();
    let current = db.store.database_view(note, 3, "one").unwrap();
    assert_eq!(current.layout, "calendar");
    let tree = db.store.document(note, 3).unwrap();
    assert_eq!(tree["Children"][0]["AttributeViewType"], "calendar");
    assert_eq!(tree["Children"][0]["Properties"]["extra"], "keep");
    db.store.restore(note, 3, 2).unwrap();
    assert_eq!(db.store.database_view(note, 4, "one").unwrap().view, b);
}

#[test]
#[ignore = "requires the original SiYuan guide"]
fn author_notebook_layouts_support_card_edits_without_touching_original_files() {
    let mut store = Store::open(":memory:").unwrap();
    let root = std::path::Path::new("../siyuanVIP/app/guide/20210808180117-czj9bvb")
        .canonicalize()
        .unwrap();
    let book = store.import_workspace(&root).unwrap().books[0];
    let suffix = "storage/av/20240208155809-en6nazm.json";
    let file = store
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with(suffix))
        .unwrap();
    let id = file.id;
    let db = Db { store, book, id };
    let b = db.create(1, board(true));
    let t = db.view(&b);
    let todo = group(&t, "待办");
    let row = db
        .store
        .add_visual_card(
            db.id,
            2,
            "测试卡片",
            &b,
            NewCard::Kanban {
                group: todo.clone(),
            },
        )
        .unwrap();
    let doing = group(&t, "进行中");
    db.store
        .move_board_card(
            db.id,
            3,
            &b,
            BoardMove {
                row: row.clone(),
                from: todo.clone(),
                to: doing.clone(),
                after: String::new(),
            },
        )
        .unwrap();
    db.store
        .move_board_card(
            db.id,
            4,
            &b,
            BoardMove {
                row,
                from: doing,
                to: todo.clone(),
                after: String::new(),
            },
        )
        .unwrap();
    db.store
        .fold_table_group(db.id, 5, &b, &todo, true)
        .unwrap();
    let mut cfg = board(false);
    if let VisualConfig::Kanban { field, .. } = &mut cfg {
        *field = t.grouping.unwrap().field;
    }
    db.store
        .configure_visual(db.id, 6, Some(&b), "新看板", cfg)
        .unwrap();
    assert!(
        db.view(&b)
            .grouping
            .unwrap()
            .groups
            .iter()
            .any(|g| g.id == todo && g.folded)
    );
    let c = db.create(7, calendar());
    let day = 1772870400000;
    let row = db
        .store
        .add_visual_card(db.id, 8, "里程碑", &c, NewCard::Calendar { day })
        .unwrap();
    assert_eq!(
        db.view(&c).visual.unwrap().items[&row].date.unwrap().start,
        Some(day)
    );
    let tmp = tempdir().unwrap();
    let out = tmp.path().join("data");
    db.store.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read(out.join(file.path)).unwrap(),
        fs::read(root.join(suffix)).unwrap()
    );
}

#[test]
fn calendar_direct_palette_yields_to_explicit_colors_including_cleared_rules() {
    let db = Db::new(&sample());
    let b = db.create(1, board(true));
    let t = db.view(&b);
    let field = t.grouping.unwrap().field;
    let c = db.create(
        2,
        VisualConfig::Calendar {
            date: String::new(),
            new_field: Some("时间".into()),
            color: field.clone(),
            week_start: 1,
            row_limit: 0,
            labels: false,
        },
    );
    let selection = CellEdit {
        column: field,
        row: "r1".into(),
        text: json!(["待办"]).to_string(),
    };
    db.store.save_table(db.id, 3, vec![selection]).unwrap();
    assert_eq!(db.view(&c).visual.unwrap().items["r1"].color, "1");
    let mut doc = db.value(false);
    doc["views"][2]["conditionalColors"] = json!([]);
    let cleared = Db::new(&doc).view(&c).visual.unwrap();
    assert!(cleared.conditional && cleared.items["r1"].color.is_empty());
    doc["views"][2]["conditionalColors"] = json!([
        {"target":"property","filter":{"column":"m","operator":"Is not empty"},"color":{"color":"2"}},
        {"target":"item","filter":{"column":"m","operator":"Is not empty"},"color":{"color":"4"}},
        {"target":"item","filter":{"column":"p","operator":"Is not empty"},"color":{"color":"7"}}
    ]);
    let painted = Db::new(&doc).view(&c).visual.unwrap();
    assert!(!painted.color_warning);
    assert_eq!(painted.items["r1"].color, "4");
    assert_eq!(painted.items["r3"].color, "7");
    doc["views"][2]["conditionalColors"][1]["filter"]["operator"] = json!("new op");
    doc["views"][2]["conditionalColors"][1]["filter"]["value"] =
        json!({"type":"mSelect","mSelect":[{"content":"B"}]});
    let unsupported = Db::new(&doc).view(&c).visual.unwrap();
    assert!(unsupported.color_warning);
    assert!(unsupported.items.values().all(|item| item.color.is_empty()));
}

#[test]
fn unsupported_template_and_calendar_settings_are_preserved_without_writes() {
    let original = Db::new(&sample());
    let c = original.create(1, calendar());
    for (path, value) in [
        ("/views/1/calendar/settings/rowLimit", json!(37)),
        ("/views/1/calendar/settings/weekStart", json!("Monday")),
        (
            "/views/1/calendar/settings/dateKeyID",
            json!({"extension":"future"}),
        ),
    ] {
        let mut source = original.value(false);
        *source.pointer_mut(path).unwrap() = value;
        let db = Db::new(&source);
        assert!(!db.view(&c).visual.unwrap().can_edit);
        let mut cfg = calendar();
        if let VisualConfig::Calendar { new_field, .. } = &mut cfg {
            *new_field = Some("新日期".into());
        }
        assert!(
            db.store
                .configure_visual(db.id, 1, Some(&c), "替换", cfg)
                .is_err()
        );
        assert_eq!(db.value(false), source);
    }
    let mut source = original.value(false);
    source["defaultTemplateID"] = json!("entry-template");
    let db = Db::new(&source);
    assert!(!db.view(&c).visual.unwrap().can_add);
    assert!(
        db.store
            .add_visual_card(
                db.id,
                1,
                "skip",
                &c,
                NewCard::Calendar { day: 1772870400000 }
            )
            .is_err()
    );
    assert_eq!(db.value(false), source);
}

#[test]
fn explicit_visual_destination_wins_over_filtered_default() {
    let db = Db::new(&sample());
    let b = db.create(1, board(false));
    let filter = json!([{"column":"m","operator":"Contains","value":{"type":"mSelect","mSelect":[{"content":"B","color":"2"}]}}]);
    db.store.set_table_filters(db.id, 2, &b, filter).unwrap();
    let view = db.view(&b);
    assert!(view.visual.as_ref().unwrap().can_add);
    let row = db
        .store
        .add_visual_card(
            db.id,
            3,
            "显式分组",
            &b,
            NewCard::Kanban {
                group: group(&view, "A"),
            },
        )
        .unwrap();
    assert!(!db.view(&b).rows.iter().any(|r| r.id == row));
    let data = db.value(false);
    let entry = data["keyValues"][1]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["blockID"] == row)
        .unwrap();
    assert_eq!(entry["mSelect"], json!([{"content":"A","color":"1"}]));

    let c = db.create(4, calendar());
    let date = db.view(&c).visual.unwrap().calendar.unwrap().date;
    db.store.set_table_filters(db.id,5,&c,json!([{"column":date,"operator":"Is empty","value":{"type":"date","date":{"content":0,"isNotEmpty":false}}}])).unwrap();
    let day = 1772870400000;
    let row = db
        .store
        .add_visual_card(db.id, 6, "显式日历", &c, NewCard::Calendar { day })
        .unwrap();
    assert!(!db.view(&c).rows.iter().any(|r| r.id == row));
    db.store.set_table_filters(db.id, 7, &c, json!([])).unwrap();
    assert_eq!(
        db.view(&c).visual.unwrap().items[&row].date.unwrap().start,
        Some(day)
    );
}
