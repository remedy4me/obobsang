//! Local profile isolation, unsafe data, optimistic concurrency and AV guards.
use obobsang::renderer_styles::RendererStyles;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{Arc, Barrier},
};
use tempfile::tempdir;

const GET: &str = "/api/storage/getInlineStyles";
const SET: &str = "/api/storage/setInlineStyles";
const PALETTE: &str = "/api/storage/setWorkspaceAVPalette";
const LOAD: &str = "/api/snippet/getSnippet";
const SAVE: &str = "/api/snippet/setSnippet";
const REMOVE: &str = "/api/snippet/removeSnippet";
const SETTINGS: &str = "/api/setting/setSnippet";
const ID: &str = "20250102030405-abcdefg";
const FILE: &str = "renderer-styles.sqlite";
const EMPTY: &str = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";

fn ok(api: &RendererStyles, endpoint: &str, args: Value) -> Value {
    let response = api.handle(endpoint, &args).unwrap().unwrap();
    assert_eq!(response["code"], 0, "{response}");
    assert_eq!(response["msg"], "");
    response["data"].clone()
}

fn blocked(api: &RendererStyles, endpoint: &str, args: Value) -> String {
    let response = api.handle(endpoint, &args).unwrap().unwrap();
    assert_eq!(response["code"], -1, "{response}");
    assert!(response["data"].is_null());
    let msg = response["msg"].as_str().unwrap();
    assert!(!msg.is_empty() && !msg.contains(['<', '>']));
    msg.to_owned()
}

fn all(api: &RendererStyles) -> Value {
    ok(api, LOAD, json!({"type":"all","enabled":2}))
}

fn snippet() -> Value {
    json!({"id":"abc","name":"foo <>&🌱","type":"js","content":"let foo = 'hi';","enabled":false})
}

fn style() -> Value {
    json!({"id":ID,"name":" 前景🌱 ","light":{"color":" #aaAAbC "},"dark":{"color":"#aaaaDE"}})
}

fn palette(hidden: bool) -> Value {
    let theme = json!({"color":"#000011", "backgroundColor":"#f0f0f0"});
    json!({"colors":[{"index":18,"hidden":hidden,"light":theme,"dark":theme}],"order":["18","1","18","invalid"]})
}

fn write_data(dir: &Path, file: &str, data: &[u8]) {
    let path = dir.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

#[test]
fn native_styles_v1_v2_and_per_profile_snapshots() {
    fn shareable<T: Send + Sync>() {}
    shareable::<RendererStyles>();
    let dir = tempdir().unwrap();
    let api = RendererStyles::new(dir.path()).unwrap();
    assert!(
        api.handle("/api/storage/getInlineStyles/other", &json!({}))
            .is_none()
    );
    let initial = ok(&api, GET, json!({}));
    let stored = ok(
        &api,
        SET,
        json!({
            "version":2, "styles":[style()], "av":palette(false),
            "builtin":{"hidden":{"av":[2,1,2]}},
            "order":{"color":[ID,"3",ID,"1"]}
        }),
    );
    assert_eq!(stored["styles"][0]["light"]["color"], "#aaaabc");
    assert_eq!(stored["styles"][0]["name"], "前景🌱");
    assert_eq!(stored["order"]["color"][0], ID);
    assert_eq!(stored["builtin"]["hidden"]["av"], json!([1, 2]));
    assert_eq!(stored["av"]["order"][0], "18");
    assert_eq!(stored["av"]["order"].as_array().unwrap().len(), 15);
    let mut changed = style();
    changed["id"] = json!("");
    let legacy = ok(&api, SET, json!({"version":1,"styles":[changed]}));
    assert_eq!(legacy["version"], 2);
    assert_eq!(legacy["av"], stored["av"]);
    assert_eq!(legacy["builtin"], stored["builtin"]);
    assert_eq!(legacy["styles"][0]["id"].as_str().unwrap().len(), 22);
    drop(api);
    let other = tempdir().unwrap();
    assert_eq!(
        ok(&RendererStyles::new(other.path()).unwrap(), GET, json!({})),
        initial
    );
    let reopened = RendererStyles::new(dir.path()).unwrap();
    assert_eq!(ok(&reopened, GET, json!({})), legacy);
    assert!(!dir.path().join("notes.sqlite").exists());
}

#[test]
fn style_fields_cannot_inject_css_html_or_reflect_markup_in_errors() {
    let dir = tempdir().unwrap();
    let api = RendererStyles::new(dir.path()).unwrap();
    let before = ok(&api, SET, json!({"version":2, "styles":[style()]}));
    for color in [
        "red",
        "#abc",
        "#ffffff80",
        "#fff; background:url(file:example)",
        "</style><script>",
        "#00ff00\n!important",
    ] {
        let mut bad = style();
        bad["light"]["color"] = json!(color);
        blocked(&api, SET, json!({"version":2,"styles":[bad]}));
        let mut av = palette(false);
        av["colors"][0]["dark"]["color"] = json!(color);
        blocked(&api, PALETTE, av);
    }
    for key in ["id", "name", "hidden", "style"] {
        let mut bad = style();
        bad[key] = json!("<img>");
        blocked(&api, SET, json!({"version":2,"styles":[bad]}));
    }
    blocked(&api, SET, json!({"version":2,"styles":[style(),style()]}));
    blocked(&api, SET, json!({"version":2,"styles":vec![style();65]}));
    blocked(
        &api,
        SET,
        json!({"version":2,"styles":[],"builtin":{"hidden":{"av":[15]}}}),
    );
    assert_eq!(ok(&api, GET, json!({})), before);
}

#[test]
fn full_list_revision_includes_native_go_escaping_even_for_filtered_results() {
    let profile = tempdir().unwrap();
    let api = RendererStyles::new(profile.path()).unwrap();
    assert_eq!(all(&api)["revision"], EMPTY);
    ok(&api, SAVE, json!({"snippets":[snippet()],"revision":EMPTY}));
    let data = all(&api);
    assert_eq!(
        data["revision"],
        "c7ef467df820edbfea8d3ebd69d8ca438c77ac717516eab6bccbe3955ad089c6"
    );
    assert_eq!(data["snippets"][0]["disabledInPublish"], false);
    for filter in [
        json!({"type":"js","enabled":1}),
        json!({"type":"css","enabled":2}),
        json!({"type":"js","enabled":0,"keyword":"absent"}),
    ] {
        let empty = ok(&api, LOAD, filter);
        assert_eq!(empty["revision"], data["revision"]);
        assert_eq!(empty["snippets"], json!([]));
    }
    assert_eq!(
        blocked(&api, SAVE, json!({"snippets":[],"revision":EMPTY})),
        "snippet revision conflict"
    );
    assert_eq!(all(&api), data);
    assert!(ok(&api, REMOVE, json!({"id":"missing"})).is_null());
    assert_eq!(ok(&api, REMOVE, json!({"id":" abc "})), data["snippets"][0]);
    assert_eq!(all(&api)["revision"], EMPTY);
}

#[test]
fn concurrent_writers_check_revision_in_same_transaction() {
    let profile = tempdir().unwrap();
    let gate = Arc::new(Barrier::new(2));
    let handles = ["left", "right"].map(|name| {
        let api = RendererStyles::new(profile.path()).unwrap();
        let gate = Arc::clone(&gate);
        std::thread::spawn(move || {
            let mut entry = snippet();
            entry["name"] = json!(name);
            let version = all(&api)["revision"].clone();
            gate.wait();
            let data = json!({"revision":version,"snippets":[entry]});
            (name, api.handle(SAVE, &data).unwrap().unwrap())
        })
    });
    let mut results = handles.map(|h| h.join().unwrap());
    results.sort_by_key(|(_, v)| v["code"].as_i64().unwrap());
    assert_eq!(results[0].1["msg"], "snippet revision conflict");
    assert_eq!(results[1].1["code"], 0);
    let api = RendererStyles::new(profile.path()).unwrap();
    assert_eq!(all(&api)["snippets"][0]["name"], results[1].0);
}

#[test]
fn snippets_remain_inert_across_save_reload_and_stored_flag_changes() {
    let dir = tempdir().unwrap();
    let api = RendererStyles::new(dir.path()).unwrap();
    let mut css = snippet();
    css["type"] = json!("css");
    css["content"] = json!("p { color: green; }");
    ok(&api, SAVE, json!({"snippets":[css]}));
    let stored = all(&api);
    let settings = json!({"enabledJS":false,"enabledCSS":false});
    assert_eq!(ok(&api, SETTINGS, settings.clone()), settings);
    for key in ["enabledJS", "enabledCSS", "script"] {
        let mut args = settings.clone();
        args[key] = json!(true);
        blocked(&api, SETTINGS, args);
    }
    for (k, v) in [
        ("enabled", json!(true)),
        ("type", json!("js\"")),
        ("id", json!("unsafe\"")),
        ("content", json!("</sTYle>")),
        ("content", json!("a".repeat(1_048_577))),
    ] {
        let mut bad = css.clone();
        bad[k] = v;
        blocked(&api, SAVE, json!({"snippets":[bad]}));
    }
    blocked(&api, SAVE, json!({"snippets":[snippet(),snippet()]}));
    let mut enabled = snippet();
    enabled["enabled"] = json!(true);
    blocked(&api, SAVE, json!({"snippets":[enabled]}));
    assert_eq!(all(&api), stored);
    let conn = Connection::open(dir.path().join(FILE)).unwrap();
    conn.execute(
        "UPDATE appearance SET content=? WHERE name='snippets'",
        [json!([enabled]).to_string()],
    )
    .unwrap();
    assert_eq!(all(&api)["snippets"][0]["enabled"], false);
    assert_eq!(ok(&api, REMOVE, json!({"id":"abc"}))["enabled"], false);
}

#[test]
fn explicit_native_import_does_not_rewrite_or_execute_source_and_preserves_colors() {
    let profile = tempdir().unwrap();
    let native = tempdir().unwrap();
    let api = RendererStyles::new(profile.path()).unwrap();
    let conf = json!({"version":2,"styles":[style()],"av":palette(false)}).to_string();
    let codes = r#"[{"name":"已启用","type":"js","enabled":true,"content":"// text only"}]"#;
    let data = native.path();
    write_data(data, "storage/inline-styles.json", conf.as_bytes());
    write_data(data, "snippets/conf.json", codes.as_bytes());
    assert_eq!(all(&api)["snippets"], json!([]));
    api.import_data(data).unwrap();
    let original = all(&api);
    assert_eq!(original["snippets"][0]["enabled"], false);
    assert_eq!(original["snippets"][0]["content"], "// text only");
    assert_eq!(original["snippets"][0]["id"].as_str().unwrap().len(), 22);
    blocked(&api, PALETTE, json!({"colors":[],"order":[]}));
    blocked(&api, SET, json!({"version":2,"styles":[]}));
    assert_eq!(
        ok(&api, PALETTE, palette(true))["av"]["colors"][0]["hidden"],
        true
    );
    assert!(api.import_data(data).is_err());
    assert_eq!(
        fs::read_to_string(data.join("snippets/conf.json")).unwrap(),
        codes
    );
    assert_eq!(
        fs::read_to_string(data.join("storage/inline-styles.json")).unwrap(),
        conf
    );
    assert_eq!(all(&RendererStyles::new(profile.path()).unwrap()), original);
}

#[test]
fn import_is_atomic_on_malformed_data_or_existing_sections() {
    let profile = tempdir().unwrap();
    let native = tempdir().unwrap();
    let data = native.path();
    let api = RendererStyles::new(profile.path()).unwrap();
    assert!(api.import_data(data).is_err());
    let before = ok(&api, GET, json!({}));
    write_data(
        data,
        "storage/inline-styles.json",
        json!({"version":1,"styles":[style()]})
            .to_string()
            .as_bytes(),
    );
    for invalid in [
        r#"[{"type":"js","enabled":false,"enabled":true}]"#,
        r#"[{"type":"other"}]"#,
        "[null]",
        "[",
    ] {
        write_data(data, "snippets/conf.json", invalid.as_bytes());
        assert!(api.import_data(data).is_err());
        assert_eq!(ok(&api, GET, json!({})), before);
    }
    write_data(data, "snippets/conf.json", b"[]");
    ok(&api, SAVE, json!({"snippets":[snippet()]}));
    assert!(api.import_data(data).is_err());
    assert_eq!(ok(&api, GET, json!({})), before);
    assert_eq!(all(&api)["snippets"][0]["id"], "abc");
}

#[test]
fn referenced_or_corrupt_av_blocks_deletion_until_unused() {
    let profile = tempdir().unwrap();
    let api = RendererStyles::new(profile.path()).unwrap();
    let db = Connection::open(profile.path().join("notes.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE resources(path TEXT,data BLOB,edited BLOB)")
        .unwrap();
    let clear = json!({"colors":[],"order":[]});
    ok(&api, PALETTE, palette(false));
    db.execute(
        "INSERT INTO resources VALUES(?,X'7B7D',X'7B')",
        [format!("book/storage/av/{ID}.json")],
    )
    .unwrap();
    blocked(&api, PALETTE, clear.clone());
    let used = json!({"views":[{"groups":[{"groupKey":{"options":[{"color":"18"}]}}]}]});
    db.execute(
        "UPDATE resources SET edited=?",
        [used.to_string().as_bytes()],
    )
    .unwrap();
    assert!(blocked(&api, PALETTE, clear.clone()).contains(ID));
    blocked(&api, SET, json!({"version":2,"styles":[]}));
    ok(&api, PALETTE, palette(true));
    db.execute_batch("UPDATE resources SET edited=NULL")
        .unwrap();
    assert_eq!(ok(&api, PALETTE, clear)["av"]["colors"], json!([]));
}

#[cfg(unix)]
#[test]
fn reject_profile_sidecar_and_import_links_or_foreign_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let profile = tempdir().unwrap();
    let foreign = tempdir().unwrap();
    let path = profile.path();
    let external = foreign.path().join(FILE);
    fs::write(&external, "[]").unwrap();
    symlink(foreign.path(), path.join("linked")).unwrap();
    assert!(RendererStyles::new(&path.join("linked")).is_err());
    symlink(&external, path.join(FILE)).unwrap();
    assert!(RendererStyles::new(path).is_err());
    fs::remove_file(path.join(FILE)).unwrap();
    fs::hard_link(&external, path.join(FILE)).unwrap();
    assert!(RendererStyles::new(path).is_err());
    fs::remove_file(path.join(FILE)).unwrap();
    symlink(&external, path.join(format!("{FILE}-journal"))).unwrap();
    assert!(RendererStyles::new(path).is_err());
    fs::remove_file(path.join(format!("{FILE}-journal"))).unwrap();
    let api = RendererStyles::new(path).unwrap();
    assert_eq!(
        fs::metadata(path.join(FILE)).unwrap().permissions().mode() & 0o077,
        0
    );
    fs::create_dir(path.join("snippets")).unwrap();
    symlink(&external, path.join("snippets/conf.json")).unwrap();
    assert!(api.import_data(path).is_err());
    assert_eq!(fs::read_to_string(external).unwrap(), "[]");
    assert!(RendererStyles::new(foreign.path()).is_err());
}
