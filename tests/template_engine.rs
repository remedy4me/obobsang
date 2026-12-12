use obobsang::Store;
use serde_json::{Value, json};
use std::fs;

const BOOK: &str = "20261027110000-box0001";
const DAY: &str = "2024-02-29";
const INFO: &str = "/api/filetree/getDailyNoteInfo";

fn fixture(mut conf: Value, source: &str) -> (Store, i64) {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let dir = data.join(BOOK).join(".siyuan");
    fs::create_dir_all(&dir).unwrap();
    conf["name"] = json!("日记本");
    fs::write(dir.join("conf.json"), conf.to_string()).unwrap();
    fs::create_dir_all(data.join("templates/日记")).unwrap();
    fs::write(data.join("templates/日记/记录.md"), source).unwrap();
    let mut store = Store::open(":memory:").unwrap();
    let id = store.import_workspace(tmp.path()).unwrap().books[0];
    (store, id)
}

fn evaluate(input: &str) -> obobsang::Result<String> {
    let (store, book) = fixture(json!({}), input);
    store.render_template(book, store.templates(book)?[0].id)
}

#[test]
fn language_has_local_scopes_short_circuit_trim_and_literal_delimiters() {
    let src = r#"start .action{- /* } | */ -}
.action{$x := "outer"}.action{if false}bad.action{else if and true (or true (div 1 0))}.action{$x := "inside"}.action{$x}.action{else}bad.action{end}
.action{$x} .action{with " foo " | upper | trim}.action{.}.action{end}
.action{range $i,$x := splitList "/" "A/B/C"}.action{if $i}, .action{end}.action{printf "%02d.%s" (add1 $i) $x}.action{end}
.action{range until 0}bad.action{else}empty.action{end}
.action{$n:=0}.action{range untilStep 5 0 -2}.action{$n=add $n .}.action{end}.action{$n}
.action{"a|b}c" | replace "|" "+"} .action{`.action{now}`} .action{"a\"b"}
.action{runeCount "abc 中😀"} .action{wordCount "abc 中😀"} .action{countif (list 1 2 3) "ge" 2}"#;
    assert_eq!(
        evaluate(src).unwrap(),
        "startinside\nouter FOO\n01.A, 02.B, 03.C\nempty\n9\na+b}c .action{now} a\"b\n5 3 2"
    );
}

#[test]
fn time_methods_use_selected_clock_and_normalize_go_add_date() {
    let src = r#".action{$d:=mustToDate "2006/01/02" "2024/01/31" -}
.action{(($d).AddDate 0 1 0).Format "2006-01-02"} .action{($d.AddDate 0 0 7).Day}
.action{div ($d.Sub (toDate "2006-01-02" "2024-01-15")).Hours 24}
.action{if $d.Before ($d.AddDate 1 0 0)}.action{$d.Year} .action{$d.Month} .action{$d.Weekday}.action{end}
.action{parseTime "2024-02-29T23:10:09" | dateModify "1h" | date "2006-01-02 15:04:05"}"#;
    assert_eq!(
        evaluate(src).unwrap(),
        "2024-03-02 7\n16\n2024 January Wednesday\n2024-03-01 00:10:09"
    );
}

#[test]
fn unsafe_unsupported_malformed_and_amplifying_inputs_are_rejected() {
    for input in [
        ".action{if false}.action{httpGet \"https://example.invalid\"}.action{end}",
        ".action{if true}yes.action{else}.action{querySQL \"select 1\"}.action{end}",
        ".action{if false}.action{createDocTree}.action{end}",
        ".action{.title.Exec}",
        ".action{(now).Location}",
        ".action{call $}",
        ".action{readFile \"../../secret\"}",
        ".action{template \"name\" .}",
        ".action{getHostByName \"x\"}",
        ".action{if true}unclosed",
        ".action{else}",
        ".action{end}",
        ".action{if true}.action{else}.action{else}.action{end}",
        ".action{if false}.action{$t := 1}.action{end}.action{$t}",
        ".action{$x = 3}",
        ".action{1 |}",
        ".action{add 9223372036854775807 1}",
        ".action{div -9223372036854775808 -1}",
        ".action{div 1 0}",
        ".action{repeat 2147483647 \"x\"}",
        ".action{printf \"%9999999d\" 1}",
        ".action{until 500000}",
        ".action{range until 1024}.action{range until 1024}.action{end}.action{end}",
        ".action{(now).AddDate 0 -9223372036854775808 0 | htmlDate}",
        ".action{range until 1024}.action{repeat 65536 \"中文\"}.action{end}",
        ".action{(now).Format \"unterminated}",
        ".action{now | date \"bad\\u0000\"}",
        &(".action{with true}".repeat(60) + &".action{end}".repeat(60)),
        &format!(".action{{{}1{}}}", "(".repeat(100), ")".repeat(100)),
    ] {
        assert!(evaluate(input).is_err(), "unexpectedly accepted {input}");
    }
}

#[test]
fn daily_plan_and_body_use_one_clock_and_the_new_identity() {
    let conf = json!({
        "dailyNoteSavePath":r#"/周记/{{ISOYear now}}/{{printf "W%02d" (ISOWeek now)}}/{{date "2006年01月02日" now}}周{{WeekdayCN now}}"#,
        "dailyNoteTemplatePath":"/日记/记录.md",
    });
    let body = r#"## .action{.title}

.action{.id} .action{.rootID} .action{.parentID}

.action{with .title}.action{index $ "hPath"}.action{end}

- [ ] **计划** .action{((now).AddDate 0 0 7).Format "2006-01-02"}
- [x] .action{if eq (Weekday now) 4}周四.action{else}其他.action{end} .action{now | date "15:04:05"}"#;
    let (db, book) = fixture(conf, body);
    let path = "/周记/2024/W09/2024年02月29日周四";
    let params = json!({"notebook":BOOK,"date":DAY});
    let before = db.api(INFO, &params);
    assert_eq!(before["data"]["hPath"], path);
    assert!(db.tree(book).unwrap().is_empty());
    let id = db.daily(book, DAY).unwrap();
    let note = db.get(id).unwrap();
    let root = db.document(id, note.revision).unwrap();
    let parent = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|r| r.title == "W09")
        .unwrap()
        .id;
    let parent_root = db
        .document(parent, db.get(parent).unwrap().revision)
        .unwrap();
    let uid = root["ID"].as_str().unwrap();
    assert!(note.body.contains(&format!(
        "{uid} {uid} {}",
        parent_root["ID"].as_str().unwrap()
    )));
    assert!(note.body.contains(path), "{note:?}");
    assert!(note.body.contains("2024-03-07"));
    assert!(note.body.contains("周四 00:00:00"));
    assert_eq!(root["Properties"]["custom-dailynote-20240229"], "20240229");
    assert_eq!(root["Children"][0]["Type"], "NodeHeading");
    assert_eq!(root["Children"][3]["Type"], "NodeList");
    assert_eq!(db.api(INFO, &params)["data"]["id"], uid);
    assert_eq!(db.daily(book, DAY).unwrap(), id);
    assert_eq!(db.get(id).unwrap().revision, note.revision);
    let dir = tempfile::tempdir().unwrap();
    let exported = dir.path().join("current");
    db.export_current(book, &exported).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let copy = other.import_workspace(&exported).unwrap().books[0];
    let imported = other.daily(copy, DAY).unwrap();
    assert_eq!(other.get(imported).unwrap().body, note.body);
    assert_eq!(other.api(INFO, &params)["data"]["id"], uid);
}

#[test]
fn missing_wrong_scope_and_failed_templates_roll_back_all_created_parents() {
    for (path, source) in [
        ("/missing.md", "unused"),
        ("/../日记/记录.md", "unused"),
        ("//日记/记录.md", "unused"),
        ("/日记/记录.md", "start .action{queryBlocks \"SELECT 1\"}"),
        ("日记/记录.md", ".action{if true}no end"),
        (
            "日记/记录.md",
            ".action{range until 1024}.action{repeat 65536 \"x\"}.action{end}",
        ),
    ] {
        let (db, book) = fixture(json!({"dailyNoteTemplatePath":path}), source);
        assert!(db.daily(book, DAY).is_err(), "{path}");
        assert!(db.tree(book).unwrap().is_empty());
        assert_eq!(
            db.api(INFO, &json!({"notebook":BOOK,"date":DAY}))["data"]["existed"],
            false
        );
    }
}

#[test]
fn structured_target_honors_missing_parent_policy_and_never_retemplates_an_existing_leaf() {
    let mut target = json!({"version":2,"notebook":BOOK,"anchor":{"kind":"notebookRoot"},"up":0,
        "parents":["周报","{{ISOYear now}}"],"title":"{{WeekdayCN now}}","onMissingParent":"error"});
    let (db, book) = fixture(json!({"dailyNoteTarget":target}), "");
    assert!(db.daily(book, DAY).is_err());
    assert!(db.tree(book).unwrap().is_empty());
    target["onMissingParent"] = json!("create");
    let (db, book) = fixture(
        json!({"dailyNoteTarget":target,"dailyNoteTemplatePath":"日记/记录.md"}),
        "只在首次创建 .action{now | htmlDate}",
    );
    let id = db.daily(book, DAY).unwrap();
    assert_eq!(db.get(id).unwrap().title, "四");
    assert_eq!(db.daily(book, "2024-03-07").unwrap(), id);
    assert_eq!(db.get(id).unwrap().body, "只在首次创建 2024-02-29");
    let root = db.document(id, db.get(id).unwrap().revision).unwrap();
    assert_eq!(root["Properties"]["custom-dailynote-20240307"], "20240307");
}

#[test]
fn statistics_and_document_path_are_scoped_to_the_selected_source_root() {
    let source = r#".action{$s := statBlock .id}.action{$s.RuneCount} .action{(statBlock .rootID).WordCount} .action{$s.BlockCount} .action{$s.LinkCount} .action{getHPathByID .id}"#;
    let (db, book) = fixture(json!({}), source);
    let note = db
        .create(
            book,
            obobsang::Draft {
                title: "上下文".into(),
                body: "abc 中文".into(),
            },
        )
        .unwrap();
    let root = db.document(note, 1).unwrap();
    let resource = db.templates(book).unwrap()[0].id;
    assert_eq!(
        db.render_template_for(book, resource, Some(note)).unwrap(),
        "5 3 1 0 /上下文"
    );
    assert_eq!(db.document(note, 1).unwrap(), root);
    assert_eq!(db.get(note).unwrap().revision, 1);
    assert!(db.render_template(book, resource).is_err());
    for name in ["statBlock", "getHPathByID"] {
        let (db, book) = fixture(
            json!({}),
            &format!(".action{{{name} \"20261027110100-doc0001\"}}"),
        );
        let note = db.daily(book, DAY).unwrap();
        let resource = db.templates(book).unwrap()[0].id;
        assert!(db.render_template_for(book, resource, Some(note)).is_err());
    }
}
