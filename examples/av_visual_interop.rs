//! Driver for tests/av_visual_compat.py. Read native layouts, recreate them
//! independently, then edit the native pair and export a series of snapshots.
use obobsang::{
    Result, Store,
    av::{BoardMove, CellEdit, NewCard, VisualConfig},
};
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
};
const BOARD: &str = "20261205000000-board01";
const MONTH: &str = "20261205000000-dates01";
const GENRE: &str = "20240208160021-bpcl3hm";
const STATUS: &str = "20261025000000-status1";
const DATE: &str = "20261028000000-date001";
const FIRST: &str = "20240208155931-cr0e00b";
const SECOND: &str = "20240208160855-iv1fsnu";
fn open(source: &Path) -> Result<(Store, i64, i64)> {
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(source)?.books[0];
    let file = db
        .resources(book)?
        .into_iter()
        .find(|r| r.path.ends_with("20240208155918-uylgwbj.json"))
        .unwrap();
    Ok((db, book, file.id))
}
fn board(db: &Store, id: i64, view: &str) -> Result<Value> {
    let t = db.visual_view(id, view)?;
    assert!(t.visual.unwrap().can_move);
    let g = t.grouping.unwrap();
    Ok(json!(
        g.groups
            .iter()
            .map(|v| json!([v.label, v.rows]))
            .collect::<Vec<_>>()
    ))
}
fn main() -> Result<()> {
    let root = PathBuf::from(env::args_os().nth(1).unwrap());
    if let Some(view) = env::args().nth(2) {
        let (db, _, id) = open(&root)?;
        let visual = db.visual_view(id, &view)?.visual.unwrap();
        assert!(visual.conditional && !visual.color_warning);
        let colors: std::collections::BTreeMap<_, _> = visual
            .items
            .into_iter()
            .map(|(id, card)| (id, card.color))
            .collect();
        println!("{}", json!(colors));
        return Ok(());
    }
    let (db, book, id) = open(&root.join("plain"))?;
    let b = db.configure_visual(
        id,
        1,
        None,
        "进度",
        VisualConfig::Kanban {
            field: GENRE.into(),
            new_field: None,
            hide_empty: false,
            width: 304,
            fill: true,
            labels: true,
            empty: false,
        },
    )?;
    let c = db.configure_visual(
        id,
        2,
        None,
        "计划",
        VisualConfig::Calendar {
            date: DATE.into(),
            new_field: None,
            color: STATUS.into(),
            week_start: 0,
            row_limit: 5,
            labels: true,
        },
    )?;
    db.export_current(book, &root.join("created"))?;
    let mut report = json!({"created":board(&db,id,&b)?,"calendar":db.visual_view(id,&c)?.visual});
    let (db, book, id) = open(&root.join("native"))?;
    report["initial"] = board(&db, id, BOARD)?;
    for (phase, row, from, to) in [
        ("rank", FIRST, "科幻", "科幻"),
        ("cross", FIRST, "获奖", "改编"),
        ("clear", FIRST, "改编", ""),
        ("restore", FIRST, "", "改编"),
    ] {
        let t = db.visual_view(id, BOARD)?;
        let groups = t.grouping.unwrap().groups;
        let gid = |name: &str| groups.iter().find(|g| g.label == name).unwrap().id.clone();
        db.move_board_card(
            id,
            t.revision,
            BOARD,
            BoardMove {
                row: row.into(),
                from: gid(from),
                to: gid(to),
                after: String::new(),
            },
        )?;
        report[phase] = board(&db, id, BOARD)?;
        db.export_current(book, &root.join(phase))?;
    }
    let t = db.visual_view(id, MONTH)?;
    report["native_calendar"] = json!(t.visual);
    let date = std::fs::read_to_string(root.join("date.json")).unwrap();
    db.save_table(
        id,
        t.revision,
        vec![CellEdit {
            column: DATE.into(),
            row: SECOND.into(),
            text: date,
        }],
    )?;
    db.export_current(book, &root.join("changed"))?;
    let t = db.visual_view(id, BOARD)?;
    let g = t
        .grouping
        .unwrap()
        .groups
        .into_iter()
        .find(|g| g.label == "改编")
        .unwrap();
    let new = db.add_visual_card(
        id,
        t.revision,
        "新卡片",
        BOARD,
        NewCard::Kanban { group: g.id },
    )?;
    report["added"] = json!(new);
    db.export_current(book, &root.join("added"))?;
    // Automatic field creation should work on the same AV as existing
    // linked layouts. Use a hidden date binding and a fresh status field.
    let revision = db.table(id)?.revision;
    let progress = db.configure_visual(
        id,
        revision,
        None,
        "状态面板",
        VisualConfig::Kanban {
            field: String::new(),
            new_field: Some("进度选项".into()),
            hide_empty: false,
            width: 280,
            fill: true,
            labels: false,
            empty: false,
        },
    )?;
    let t = db.visual_view(id, &progress)?;
    let state = t.grouping.unwrap();
    let group = state.groups.iter().find(|g| g.label == "进行中").unwrap();
    let task = db.add_visual_card(
        id,
        t.revision,
        "新任务",
        &progress,
        NewCard::Kanban {
            group: group.id.clone(),
        },
    )?;
    let calendar = db.configure_visual(
        id,
        t.revision + 1,
        None,
        "排期",
        VisualConfig::Calendar {
            date: String::new(),
            new_field: Some("截止日".into()),
            color: state.field,
            week_start: 1,
            row_limit: -1,
            labels: false,
        },
    )?;
    let day = std::fs::read_to_string(root.join("day"))
        .unwrap()
        .parse()
        .unwrap();
    let scheduled = db.add_visual_card(
        id,
        t.revision + 2,
        "新日程",
        &calendar,
        NewCard::Calendar { day },
    )?;
    report["automatic"] =
        json!({"task":task,"event":scheduled,"board":progress,"calendar":calendar});
    db.export_current(book, &root.join("automatic"))?;
    db.export_snapshot(book, &root.join("snapshot"))?;
    println!("{report}");
    Ok(())
}
