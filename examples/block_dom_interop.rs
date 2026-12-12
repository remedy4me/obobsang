//! Driver for tests/block_dom_compat.py. It never modifies the input folder.
use obobsang::{
    Store,
    block_dom::{parse, render, render_many},
};
use serde_json::{Value, json};
use std::{io, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input: Value = serde_json::from_reader(io::stdin().lock())?;
    let workspace = PathBuf::from(std::env::args_os().nth(1).ok_or("missing notebook")?);
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&workspace)?.books[0];
    let note = db.list(Some(book), false, "", 0)?[0].id;
    let mut results = vec![];
    for req in input["queries"].as_array().ok_or("queries")? {
        results.push(db.api(req["path"].as_str().ok_or("path")?, &req["body"]));
    }
    let mut normalized = vec![];
    for (i, dom) in input["native"]
        .as_array()
        .ok_or("native")?
        .iter()
        .enumerate()
    {
        let blocks =
            parse(dom.as_str().ok_or("dom")?).map_err(|e| format!("native DOM {i}: {e}"))?;
        normalized.push(render_many(&blocks)?)
    }
    let mut rev = 1;
    let tree = db.document(note, rev)?;
    let mut updates = vec![];
    if input["edit"] == true {
        for node in tree["Children"].as_array().ok_or("forest")? {
            let id = node["ID"].as_str().ok_or("id")?;
            let dom = render(node)?;
            assert_eq!(db.replace_block_dom(note, rev, id, &dom)?, rev);
            let dom = dom
                .replace("第 1 章", "第一章已修改")
                .replace("下划线", "下划线已修改")
                .replace("引用", "引用已修改")
                .replace("任务", "任务已修改")
                .replace("alpha", "theta")
                .replace("if x", "if z")
                .replace("前\n中", "首\n中")
                .replace("无序", "无序已修改")
                .replace("有序", "有序已修改");
            rev = db.replace_block_dom(note, rev, id, &dom)?;
            let current = db.document(note, rev)?;
            let edited = current["Children"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["ID"] == id)
                .unwrap();
            updates.push(json!({"id":id,"dom":render(edited)?}));
        }
        let added = json!({"Type":"NodeParagraph","ID":"20261220140019-bdom019","Children":[
            {"Type":"NodeText","Data":"新增段落 <安全> "},
            {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"新内容"}
        ]});
        rev = db.insert_block_dom(note, rev, 0, &render(&added)?)?;
        updates
            .push(json!({"id":added["ID"],"dom":render(&db.document(note,rev)?["Children"][0])?}));
        assert_eq!(rev, 11);
    }
    let current = db.document(note, rev)?;
    let dom = render(&current)?;
    assert_eq!(render_many(&parse(&dom)?)?, dom);
    println!(
        "{}",
        json!({"results":results,"normalized":normalized,"updates":updates,"dom":dom})
    );
    Ok(())
}
