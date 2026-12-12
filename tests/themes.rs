use obobsang::plugins::themes::{css, inspect};
use serde_json::json;
use std::{fs, io::Write, path::Path};
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

const COLORS: &str = r#"
/* :root { --b3-theme-primary: #000; } */
@import url("https://invalid.example/x.css");
@font-face {font-family: x; src:url(https://invalid.example/font.woff);}
:root {
 --seed: #39c;
 --b3-theme-primary: var(--seed);
 --b3-theme-background: #fff;
 --b3-theme-surface: rgb(225, 225, 225);
 --b3-theme-on-background: rgb(0 0 0 / 90%);
 --b3-theme-on-surface: rgb(0 0 0 / 80%);
 --b3-border-color: var(--missing, #ccc);
 --b3-protyle-inline-link-color: rgba(10,20,30,.5);
 --b3-protyle-code-background: #0001;
 --b3-protyle-inline-mark-background: rgb(252,212,126);
 --b3-protyle-inline-mark-color: var(--seed);
 --b3-protyle-inline-em-color: url('javascript:alert(1)');
 --b3-protyle-inline-strong-color: 'red; --b3-theme-primary: #f00;';
 --not-used: '<img src=x>';
}
:root[data-theme-mode='dark'][data-dark-theme="demo"] {
 --b3-theme-primary: #aabbcc;
 --b3-theme-background: #181818;
 --b3-theme-on-background: #EEE;
}
:root[data-light-theme='no-match']{--b3-theme-primary:#111}
:root { --b3-theme-primary: var(--seed) }
:root .other, body {--b3-theme-primary:#123}
@media print { :root {--b3-theme-primary: #ff0000} }
"#;

fn manifest(modes: &[&str]) -> String {
    json!({"name":"demo","version":"1.2.3","displayName":{"zh_CN":"示例","en":"Demo"},"modes":modes,"frontends":["desktop"]}).to_string()
}
fn archive(path: &Path, files: &[(&str, &str)]) {
    let mut writer = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, raw) in files {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(raw.as_bytes()).unwrap();
    }
    writer.finish().unwrap();
}
#[test]
fn projects_only_color_literals_from_modes_and_aliases() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let meta = manifest(&["light", "dark"]);
    fs::write(dir.join("theme.json"), &meta).unwrap();
    fs::write(dir.join("theme.css"), COLORS).unwrap();
    fs::write(dir.join("theme.js"), "throw Error('never run')").unwrap();
    let view = inspect(dir).unwrap();
    assert_eq!(view.title, "示例");
    let light = view.light.as_ref().unwrap();
    assert_eq!(light["paper"], "#ffffff");
    assert_eq!(light["accent"], "#3399cc");
    assert_eq!(light["ink"], "#191919");
    assert_eq!(light["muted"], "#2d2d2d");
    assert_eq!(light["inline"], "#eeeeee");
    assert_eq!(light["line"], "#cccccc");
    assert_eq!(light["link"], "#858a8f");
    assert_eq!(light["mark"], "#fcd47e");
    assert_eq!(light["markInk"], "#3399cc");
    assert!(!light.contains_key("em") && !light.contains_key("strong"));
    let dark = view.dark.as_ref().unwrap();
    assert_eq!(dark["accent"], "#aabbcc");
    assert_eq!(dark["paper"], "#181818");
    assert_eq!(dark["ink"], "#eeeeee");
    let serialized = json!(view).to_string();
    for s in [
        "invalid.example",
        "img",
        "throw",
        "url(",
        "javascript",
        "@import",
        "--b3-",
    ] {
        assert!(!serialized.contains(s));
    }
    let zip = dir.join("demo.zip");
    archive(
        &zip,
        &[
            ("wrapper/theme.json", &meta),
            ("wrapper/theme.css", COLORS),
            ("wrapper/theme.js", "console.log('inert')"),
        ],
    );
    assert_eq!(json!(inspect(&zip).unwrap()), json!(view));
    fs::write(dir.join("theme.json"), manifest(&["dark"])).unwrap();
    assert!(inspect(dir).unwrap().light.is_none());
}
#[test]
fn invalid_or_out_of_scope_css_is_never_a_style_source() {
    for s in [
        "",
        ":root{--b3-theme-primary:url(https://invalid.example)}",
        ":root{--b3-theme-primary:var(--a);--a:var(--a)}",
        "body{--b3-theme-primary:#000}",
        "/* :root{--b3-theme-primary:#123} */",
        ":root{--b3-theme-primary:rgba(0,0,0,0)}",
        ":root{--b3-theme-primary:#fff;background:red;\0}",
        ":root{--b3-theme-primary:rgb(1,2,999)}",
        ":root{--b3-theme-primary:rgb(0,,1,3)}",
        ":root{--b3-theme-primary:#fff url(x)}",
        ":root{content:';--b3-theme-primary:#000;'}",
        ":root{--b3-theme-primary:#fff;}".repeat(50000).as_str(),
    ] {
        assert!(css(s).is_err());
    }
    let view=css(":root { --b3-theme-primary:#52a !important; } [data-theme-mode=dark]{--b3-theme-primary:#ff0;}").unwrap();
    assert_eq!(view.dark.unwrap()["accent"], "#5522aa");
    assert_eq!(view.light.unwrap()["accent"], "#5522aa");
}
#[test]
fn archive_identity_limits_and_paths() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let meta = manifest(&["light"]);
    let zip = dir.join("theme.zip");
    for files in [
        vec![
            ("theme.json", &meta[..]),
            ("theme.css", COLORS),
            ("plugin.json", "{}"),
        ],
        vec![("x/theme.json", &meta), ("theme.css", COLORS)],
        vec![
            ("theme.json", &meta),
            ("theme.css", COLORS),
            ("../owned", "x"),
        ],
        vec![
            ("theme.json", &meta),
            ("theme.css", COLORS),
            ("Theme.css", "x"),
        ],
        vec![("plugin.json", &meta), ("index.js", "x")],
        vec![
            ("theme.json", &meta),
            ("theme.css", ":root{--b3-theme-primary:red;}"),
        ],
        vec![("theme.json", &meta), ("theme.css", "")],
        vec![
            ("theme.json", &meta),
            ("theme.css", COLORS),
            ("asset", "x"),
            ("ASSET/y", "z"),
        ],
    ] {
        archive(&zip, &files);
        assert!(inspect(&zip).is_err());
    }
    archive(&zip, &[("theme.json", &meta), ("theme.css", COLORS)]);
    assert!(inspect(&zip).unwrap().dark.is_none());
    assert!(inspect(Path::new("../demo.zip")).is_err());
    assert!(inspect(&dir.join("../theme.zip")).is_err());
    fs::write(dir.join("theme.css"), COLORS).unwrap();
    for raw in [
        manifest(&["auto"]),
        manifest(&[]),
        meta.replace("desktop", "mobile"),
        meta.replace("demo", "../invalid"),
    ] {
        fs::write(dir.join("theme.json"), raw).unwrap();
        assert!(inspect(dir).is_err());
    }
    fs::write(dir.join("theme.json"), meta).unwrap();
    let file = dir.join("theme.css");
    fs::File::create(&file)
        .unwrap()
        .set_len(1024 * 1024 + 1)
        .unwrap();
    assert!(inspect(dir).is_err());
    #[cfg(unix)]
    {
        fs::rename(&file, dir.join("extra.css")).unwrap();
        fs::write(dir.join("extra.css"), COLORS).unwrap();
        std::os::unix::fs::symlink(dir.join("extra.css"), file).unwrap();
        assert!(inspect(dir).is_err());
        let linked = dir.join("link.zip");
        std::os::unix::fs::symlink(zip, &linked).unwrap();
        assert!(inspect(&linked).is_err());
    }
}
