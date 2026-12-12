// Compiled only into the desktop smoke binary. The command retains the
// TempDir in Rust state and never accepts paths from a webview.
use serde_json::json;
use std::{error::Error, fs, io::Write, path::Path};
use tempfile::{NamedTempFile, TempDir};

const BOX: &str = "data/20261025000000-syncbox";
const CONFLICT: &str = "20261025000001-sync001";
const UPDATE: &str = "20261025000002-sync002";
const PARENT: &str = "20261025000003-sync003";
const CHILD: &str = "20261025000004-sync004";
const CONF: &str = r#"{"name":"本地同步冒烟样本","closed":false}"#;

fn document(id: &str, title: &str, text: &str) -> String {
    let block = id.replace("-sync", "-para");
    json!({
        "ID":id,"Type":"NodeDocument","Spec":"2",
        "Properties":{"id":id,"title":title,"type":"doc","updated":"20261025000000"},
        "Children":[{"ID":block,"Type":"NodeParagraph","Properties":{"id":block},
            "Children":[{"Type":"NodeText","Data":text}]}]
    })
    .to_string()
}

pub fn fixture() -> Result<TempDir, Box<dyn Error>> {
    let root = tempfile::Builder::new()
        .prefix("obobsang-sync-smoke-")
        .tempdir()?;
    let book = root.path().join(BOX);
    fs::create_dir_all(book.join(".siyuan"))?;
    fs::write(book.join(".siyuan/conf.json"), CONF)?;
    fs::write(
        book.join(format!("{CONFLICT}.sy")),
        document(CONFLICT, "同步样本冲突", "冲突原始正文"),
    )?;
    fs::write(
        book.join(format!("{UPDATE}.sy")),
        document(UPDATE, "同步样本更新", "更新原始正文"),
    )?;
    if std::env::var_os("OBOBSANG_TEST_SYNC_MOVES").is_some() {
        fs::write(
            book.join(format!("{PARENT}.sy")),
            document(PARENT, "目标父文档", "目标正文"),
        )?;
        fs::write(
            book.join(format!("{CHILD}.sy")),
            document(CHILD, "另一待回收文档", "保留本地"),
        )?;
    }
    Ok(root)
}

pub fn change(root: &Path) -> Result<(), Box<dyn Error>> {
    let book = root.join(BOX);
    if !root
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("obobsang-sync-smoke-"))
        || root.is_symlink()
        || root.join("data").is_symlink()
        || book.is_symlink()
        || fs::read_to_string(book.join(".siyuan/conf.json"))? != CONF
    {
        return Err("not a sync smoke workspace".into());
    }
    let branch = book.join(PARENT);
    // Reject a second mutation or a preexisting directory link. Publish
    // files by replacement so existing file links cannot redirect writes.
    fs::create_dir(&branch)?;
    if std::env::var_os("OBOBSANG_TEST_SYNC_MOVES").is_some() {
        for id in [UPDATE, CHILD, CONFLICT] {
            fs::rename(book.join(format!("{id}.sy")), root.join(format!("{id}.sy")))?;
        }
        let mut file = NamedTempFile::new_in(&branch)?;
        file.write_all(document(UPDATE, "已移动并改名", "移动后的正文").as_bytes())?;
        file.persist(branch.join(format!("{UPDATE}.sy")))?;
        return Ok(());
    }
    for (folder, id, title, text) in [
        (&book, CONFLICT, "同步样本冲突", "冲突源端正文"),
        (&book, UPDATE, "同步样本更新", "更新源端正文"),
        (&book, PARENT, "同步新增父文档", "新增父文档正文"),
        (&branch, CHILD, "同步新增子文档", "新增子文档正文"),
    ] {
        let mut file = NamedTempFile::new_in(folder)?;
        file.write_all(document(id, title, text).as_bytes())?;
        file.persist(folder.join(format!("{id}.sy")))?;
    }
    Ok(())
}
