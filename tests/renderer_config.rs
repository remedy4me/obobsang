use obobsang::renderer_config::RendererConfig;
use serde_json::{Value, json};
use std::{fs, thread};
use tempfile::tempdir;

fn call(c: &RendererConfig, path: &str, body: Value) -> Value {
    c.handle(&format!("/api/{path}"), &body).unwrap().unwrap()
}
fn data(c: &RendererConfig, path: &str, body: Value) -> Value {
    let mut result = call(c, path, body);
    assert_eq!(result["code"], 0, "{path}: {}", result["msg"]);
    result["data"].take()
}
fn config(c: &RendererConfig) -> Value {
    data(c, "system/getConf", json!({}))
}
fn section(c: &RendererConfig, name: &str) -> Value {
    data(c, "setting/getSection", json!({"namespace":name}))
}
fn patch(c: &RendererConfig, value: Value) {
    assert!(data(c, "setting/patch", value).is_null())
}

#[test]
fn bootstrap_is_offline_redacted_and_read_only() {
    let tmp = tempdir().unwrap();
    let c = RendererConfig::new(tmp.path()).unwrap();
    let initial = config(&c);
    let v = &initial["conf"];
    assert_eq!(initial["revision"], 0);
    assert_eq!(initial["settingTasks"], json!({"revision":0,"tasks":[]}));
    assert_eq!(v["appearance"]["lang"], "zh-CN");
    assert_eq!(v["system"]["kernelVersion"], "3.9.0-beta.11");
    assert_eq!(v["system"]["disabledFeatures"][0], "ai");
    assert!(v.get("ai").is_none());
    assert!(v["ocr"].get("aiModelId").is_none());
    assert!(v["ocr"].get("reasoningEffort").is_none());
    for path in [
        "/system/id",
        "/system/homeDir",
        "/system/workspaceDir",
        "/api/token",
        "/accessAuthCode",
        "/userData",
        "/editor/plantUMLServePath",
    ] {
        assert_eq!(v.pointer(path), Some(&json!("")));
    }
    assert!(!v.to_string().contains("://"));
    assert_eq!(
        data(&c, "system/getWorkspaceInfo", json!({}))["workspaceDir"],
        ""
    );
    assert!(data(&c, "setting/getCloudUser", json!({"cached":true})).is_null());
    let emoji = data(&c, "system/getEmojiConf", json!({}));
    assert_eq!(emoji[0]["id"], "custom");
    assert_eq!(emoji[0]["items"], json!([]));
    assert!(emoji[1]["items"].as_array().unwrap().len() > 100);
    assert_eq!(section(&c, "system")["conf"]["api"], v["api"]);
    assert!(section(&c, "editor")["conf"]["api"].is_null());
    assert_eq!(section(&c, "editor")["conf"]["lang"], "");
    for endpoint in [
        "storage/getLocalStorage",
        "system/setUILayout",
        "petal/loadPetals",
        "setting/setAI",
        "system/importConf",
    ] {
        assert!(
            c.handle(&format!("/api/{endpoint}"), &Value::Null)
                .is_none()
        );
    }
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn sparse_merge_reset_reopen_and_isolation() {
    let (tmp, other) = (tempdir().unwrap(), tempdir().unwrap());
    let c = RendererConfig::new(tmp.path()).unwrap();
    patch(
        &c,
        json!({"editor":{"fontSize":23,"markdown":{"inlineSup":false},"codeTabSpaces":4}}),
    );
    patch(
        &c,
        json!({"appearance":{"mode":1,"modeOS":false,"codeBlockThemeLight":"github-dark"}}),
    );
    let reopen = RendererConfig::new(tmp.path()).unwrap();
    let conf = config(&reopen);
    assert_eq!(conf["revision"], 2);
    assert_eq!(section(&reopen, "editor")["revision"], 1);
    assert_eq!(section(&reopen, "appearance")["revision"], 2);
    assert_eq!(conf["conf"]["editor"]["fontSize"], 23);
    assert_eq!(conf["conf"]["appearance"]["mode"], 1);
    patch(
        &reopen,
        json!({"editor":{"fontSize":null,"markdown":{"inlineTag":false}}}),
    );
    let next = section(&c, "editor");
    assert_eq!(next["revision"], 3);
    let editor = &next["conf"]["editor"];
    assert_eq!(editor["fontSize"], 16);
    assert_eq!(editor["markdown"]["inlineSup"], false);
    assert_eq!(editor["markdown"]["inlineTag"], false);
    assert_eq!(editor["codeTabSpaces"], 4);
    assert_eq!(
        config(&RendererConfig::new(other.path()).unwrap())["revision"],
        0
    );
}

#[test]
fn rejected_fields_do_not_change_any_preferences() {
    let tmp = tempdir().unwrap();
    let c = RendererConfig::new(tmp.path()).unwrap();
    patch(&c, json!({"editor":{"fontSize":24}}));
    let before = config(&c);
    for body in [
        json!({}),
        json!({"editor":{}}),
        json!({"editor":{"fontSize":22},"appearance":{"mode":1}}),
        json!({"editor":{"fontSize":22,"plantUMLServePath":"https://invalid.example"}}),
        json!({"editor":{"fontSize":22,"markdown":{"inlineTag":false,"__proto__":{}}}}),
        json!({"editor":{"allowSVGScript":true}}),
        json!({"editor":{"allowHTMLBLockScript":true}}),
        json!({"editor":{"fontSize":"12"}}),
        json!({"editor":{"fontSize":999}}),
        json!({"appearance":{"codeBlockThemeDark":"../external"}}),
        json!({"appearance":{"themeLight":"../../bad"}}),
        json!({"appearance":{"themeJS":true}}),
        json!({"appearance":{"globalFontFamilies":[{"name":"<script>"}]}}),
        json!({"fileTree":{"removeDocWithoutConfirm":true}}),
        json!({"fileTree":{"docCreateTemplatePath":"/home/other"}}),
        json!({"search":{"limit":999999}}),
        json!({"export":{"pandocBin":"sh"}}),
        json!({"snippet":{"enabledJS":true}}),
        json!({"ai":{"embedding":{"enabled":true}}}),
        json!({"system":{"disabledFeatures":[]}}),
        json!({"sync":{"enabled":true}}),
        json!({"keymap":{"general":{"__proto__":null}}}),
        json!({"keymap":{"general":{"config":{"default":"⌥P","custom":"<img>"}}}}),
        json!({"keymap":{"general":{"config":{"default":"⌥P","custom":"A"}}}}),
        json!({"keymap":{"general":{"config":{"default":"⌥P","custom":"⌘K","bindings":{"version":1,"keys":["⌘K","<bad>"]}}}}}),
    ] {
        assert_eq!(
            call(&c, "setting/patch", body.clone())["code"],
            -1,
            "{body}"
        );
    }
    assert_eq!(before, config(&c));
}

#[test]
fn shortcut_rows_and_graph_settings_round_trip() {
    let tmp = tempdir().unwrap();
    let c = RendererConfig::new(tmp.path()).unwrap();
    let row = json!({"default":"⌥P","custom":"⌘K","bindings":{"version":1,"keys":["⌘K","F2"],"priority":{"F2":1}}});
    patch(&c, json!({"keymap":{"general":{"config":row}}}));
    let keys = &section(&c, "keymap")["conf"]["keymap"];
    assert_eq!(keys["general"]["config"], row);
    assert_eq!(keys["editor"]["general"]["redo"]["default"], "⌘Y");
    patch(&c, json!({"keymap":{"general":{"config":null}}}));
    assert_eq!(
        section(&c, "keymap")["conf"]["keymap"]["general"]["config"]["custom"],
        "⌥P"
    );
    let local = data(
        &c,
        "graph/setGraphConf",
        json!({"type":"local","conf":{"dailyNote":true,"type":{"tag":true}}}),
    );
    let graph = &section(&c, "graph")["conf"]["graph"];
    assert_eq!(graph["local"], local);
    assert_eq!(local["type"]["tag"], true);
    assert_eq!(graph["global"]["type"]["tag"], false);
    assert_eq!(
        data(&c, "graph/resetLocalGraph", json!({}))["conf"]["dailyNote"],
        false
    );
}

#[test]
fn damaged_config_fails_closed() {
    let tmp = tempdir().unwrap();
    let c = RendererConfig::new(tmp.path()).unwrap();
    patch(&c, json!({"editor":{"readOnly":true}}));
    let path = tmp.path().join("renderer-settings-v1.json");
    let mut settings: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    settings["editor"]["value"]["allowSVGScript"] = json!(true);
    let raw = settings.to_string();
    fs::write(&path, &raw).unwrap();
    assert_eq!(call(&c, "system/getConf", json!({}))["code"], -1);
    assert_eq!(
        call(&c, "setting/patch", json!({"editor":{"fontSize":13}}))["code"],
        -1
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
}

#[cfg(unix)]
#[test]
fn profile_links_are_not_followed() {
    let tmp = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let other = outside.path().join("file");
    fs::write(&other, "{}").unwrap();
    for name in ["renderer-settings-v1.json", "renderer-settings.lock"] {
        let dir = tempfile::tempdir_in(tmp.path()).unwrap();
        std::os::unix::fs::symlink(&other, dir.path().join(name)).unwrap();
        let c = RendererConfig::new(dir.path()).unwrap();
        assert_eq!(
            call(&c, "setting/patch", json!({"editor":{"fontSize":13}}))["code"],
            -1
        );
        assert_eq!(fs::read_to_string(&other).unwrap(), "{}");
    }
}

#[test]
fn simultaneous_partial_saves_preserve_both_changes() {
    let tmp = tempdir().unwrap();
    thread::scope(|scope| {
        for value in [
            json!({"editor":{"fontSize":19}}),
            json!({"editor":{"fullWidth":false}}),
            json!({"appearance":{"mode":1}}),
        ] {
            let c = RendererConfig::new(tmp.path()).unwrap();
            scope.spawn(move || patch(&c, value));
        }
    });
    let v = config(&RendererConfig::new(tmp.path()).unwrap());
    assert_eq!(v["revision"], 3);
    assert_eq!(v["conf"]["editor"]["fontSize"], 19);
    assert_eq!(v["conf"]["editor"]["fullWidth"], false);
    assert_eq!(v["conf"]["appearance"]["mode"], 1);
}
