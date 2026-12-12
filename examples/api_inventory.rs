//! Inventory the Go router's literal /api/ registrations and probe only the
//! Rust dispatcher on a disposable fixture. No HTTP requests or user profiles.
use obobsang::Store;
use regex::Regex;
use serde_json::json;
use std::{collections::BTreeMap, env, fs, io::Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let router = env::args_os()
        .nth(1)
        .ok_or("请提供 kernel/api/router.go 路径")?;
    let source = fs::read_to_string(router)?;
    let registration = Regex::new(
        r#"^ginServer\.(?:Handle\("([A-Z]+)",\s*|([A-Za-z]+)\()"(/api/[a-zA-Z0-9_./:*-]+)""#,
    )?;
    let mut paths = BTreeMap::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if !line.starts_with("ginServer.") || !line.contains("\"/api/") {
            continue;
        }
        let captures = registration
            .captures(line)
            .ok_or_else(|| format!("无法识别第 {} 行路由", index + 1))?;
        let method = captures
            .get(1)
            .or_else(|| captures.get(2))
            .unwrap()
            .as_str();
        let path = captures.get(3).unwrap().as_str();
        paths
            .entry(path)
            .or_insert_with(Vec::new)
            .push((method, index + 1));
    }
    if paths.is_empty() {
        return Err("未找到原版 API 路由".into());
    }
    let mut store = Store::open(":memory:")?;
    let block = "20261212000000-test002";
    let doc = json!({
        "ID":"20261212000000-test001","Type":"NodeDocument","Spec":"2",
        "Properties":{"title":"样本"},
        "Children":[{"ID":block,"Type":"NodeParagraph",
            "Children":[{"Type":"NodeText","Data":"测试段落"}]}]
    });
    store.import(1, vec![doc.to_string()])?;
    let body = json!({"id":block, "ids":[block]});
    let mut output = std::io::stdout().lock();
    writeln!(
        output,
        "\u{feff}模块,路径,原版方法,原版 router.go 行号,Rust 本地分派结果"
    )?;
    let mut counters = [0; 3];
    for (path, locations) in &paths {
        let component = path.split('/').nth(2).unwrap_or_default();
        let methods = locations
            .iter()
            .map(|(method, _)| *method)
            .collect::<Vec<_>>()
            .join(" / ");
        let lines = locations
            .iter()
            .map(|(_, line)| line.to_string())
            .collect::<Vec<_>>()
            .join(" / ");
        let reply = store.api(path, &body);
        let index = if reply["code"] == 0 {
            0
        } else if reply["msg"] == "暂不支持此接口" {
            1
        } else {
            2
        };
        let status = ["样本通过，契约待核对", "未接入", "样本未通过，需复核"][index];
        counters[index] += 1;
        writeln!(output, "{component},{path},{methods},{lines},{status}")?;
    }
    eprintln!(
        "{} 个唯一路径，{} 个样本通过，{} 个未接入，{} 个需复核",
        paths.len(),
        counters[0],
        counters[1],
        counters[2]
    );
    Ok(())
}
