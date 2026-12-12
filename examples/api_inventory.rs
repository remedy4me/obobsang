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
    let root = "20261212000000-test001";
    let block = "20261212000000-test002";
    let heading = "20261212000000-test003";
    let av = "20261212000000-test005";
    let carrier = "20261212000000-test006";
    let key = "20261212000000-test007";
    let view = "20261212000000-test008";
    let item = "20261212000000-test009";
    let bound = "20261212000000-test012";
    let doc = json!({
        "ID":root,"Type":"NodeDocument","Spec":"2",
        "Properties":{"title":"样本"},
        "Children":[{"ID":heading,"Type":"NodeHeading","HeadingLevel":1,
            "Children":[{"Type":"NodeText","Data":"小节"}]},
            {"ID":block,"Type":"NodeParagraph",
            "Children":[{"Type":"NodeText","Data":"测试段落"}]}]
    });
    let child = json!({
        "ID":"20261212000000-test004","Type":"NodeDocument","Spec":"2",
        "Properties":{"title":"子项","bookmark":"书签"},"Children":[
            {"ID":bound,"Type":"NodeParagraph","Properties":{"custom-avs":av},
             "Children":[{"Type":"NodeText","Data":"测试段落"}]},
            {"ID":carrier,"Type":"NodeAttributeView","AttributeViewID":av,
             "AttributeViewType":"table","Properties":{"custom-sy-av-view":view}}
        ]
    });
    // Use real native notebook and document IDs even for the directory
    // endpoints. The built-in "local-1" is not a SiYuan notebook ID.
    let data = tempfile::tempdir()?;
    let book = "20261212000000-test000";
    let dir = data.path().join(book);
    fs::create_dir_all(dir.join(".siyuan"))?;
    fs::create_dir_all(dir.join(root))?;
    fs::write(dir.join(".siyuan/conf.json"), r#"{"name":"样本笔记本"}"#)?;
    fs::write(dir.join(format!("{root}.sy")), doc.to_string())?;
    fs::write(
        dir.join(root).join("20261212000000-test004.sy"),
        child.to_string(),
    )?;
    let storage = data.path().join("storage/av");
    fs::create_dir_all(&storage)?;
    fs::write(
        storage.join(format!("{av}.json")),
        json!({
            "spec":17,"id":av,"name":"样本库","keyIDs":[key],
            "keyValues":[{"key":{"id":key,"type":"block","name":"名称"},"values":[{
             "id":"20261212000000-test010","keyID":key,"blockID":item,"type":"block",
             "block":{"id":bound,"content":"测试段落","refSubtype":"d"}}]}],
            "viewID":view,"views":[{"id":view,"type":"table","name":"表格","itemIds":[item],
             "table":{"id":"20261212000000-test011","columns":[{"id":key}]}}]
        })
        .to_string(),
    )?;
    let asset = "assets/report-20261212000000-file001.pdf";
    fs::create_dir(data.path().join("assets"))?;
    fs::write(data.path().join(asset), b"synthetic PDF")?;
    fs::write(data.path().join(format!("{asset}.sya")), b"{}")?;
    fs::create_dir(data.path().join("templates"))?;
    fs::write(data.path().join("templates/sample.md"), "sample")?;
    store.import_workspace(data.path())?;
    let doc_path = format!("/{root}.sy");
    let mut output = std::io::stdout().lock();
    writeln!(
        output,
        "\u{feff}模块,路径,原版方法,原版 router.go 行号,Rust 本地分派结果"
    )?;
    let mut counters = [0; 5];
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
        // Keep the full Go inventory auditable, without probing or counting
        // excluded AI endpoints as missing implementations.
        if component == "ai"
            || matches!(
                *path,
                "/api/setting/setAI" | "/api/search/semanticSearchBlock"
            )
        {
            counters[3] += 1;
            writeln!(output, "{component},{path},{methods},{lines},AI 功能不迁移")?;
            continue;
        }
        // Write routes have their own native round-trip tests. An inventory
        // must not perform a write as a side effect of enumerating paths.
        if obobsang::api::write::ROUTES.contains(path) {
            counters[4] += 1;
            writeln!(
                output,
                "{component},{path},{methods},{lines},需显式开启写入，另有专项测试"
            )?;
            continue;
        }
        let body = match *path {
            "/api/search/getEmbedBlock" => json!({"embedBlockID":heading,"includeIDs":[block]}),
            "/api/search/searchEmbedBlock" => {
                json!({"embedBlockID":heading,"stmt":"SELECT * FROM blocks WHERE type='p' ORDER BY id LIMIT 1","excludeIDs":[]})
            }
            "/api/query/sql" => {
                json!({"mode":"readonly","stmt":"SELECT id,content FROM blocks WHERE type='d' ORDER BY id LIMIT 2"})
            }
            "/api/asset/getDocAssets"
            | "/api/asset/getDocImageAssets"
            | "/api/asset/getDocPreviewImages"
            | "/api/template/getDocSaveAsTemplateInfo" => json!({"id":root}),
            "/api/asset/getAssetCleanupIgnore"
            | "/api/asset/getMissingAssets"
            | "/api/asset/getUnusedAssets" => json!({}),
            "/api/asset/getFileAnnotation" => json!({"path":format!("{asset}.sya")}),
            "/api/asset/statAsset"
            | "/api/asset/getImageOCRText"
            | "/api/asset/findAssetReferences" => json!({"path":asset}),
            "/api/search/searchAsset" | "/api/search/searchTemplate" => json!({"k":""}),
            "/api/filetree/getDocCreateTarget" => json!({"notebook":book,"purpose":"document"}),
            "/api/filetree/getRefCreateSavePath"
            | "/api/filetree/getDocCreateSavePath"
            | "/api/filetree/getShorthandSavePath" => json!({"notebook":book}),
            "/api/filetree/planDocCreate" => {
                json!({"notebook":book,"purpose":"reference","id":"20261212000000-test013","contextID":root,"title":"拟建"})
            }
            "/api/block/getHeadingChildrenDOM"
            | "/api/block/getHeadingDeleteTransaction"
            | "/api/block/getHeadingInsertTransaction" => json!({"id":heading}),
            "/api/block/getHeadingFoldTransaction" => json!({"id":heading,"scope":"siblings"}),
            "/api/block/getHeadingLevelTransaction" => json!({"ids":[heading],"level":2}),
            "/api/block/getDocHeadingLevelTransaction" => json!({"id":root,"source":1,"target":2}),
            "/api/block/getOrderedListContinueStart"
            | "/api/block/getRefIDsByFileAnnotationID"
            | "/api/ref/getBacklinkDatabases" => json!({"id":block}),
            "/api/block/checkBlockRef" => json!({"ids":[block],"exactIDs":[block]}),
            "/api/av/getAttributeView" | "/api/av/getAttributeViewPrimaryKeyValues" => {
                json!({"id":av})
            }
            "/api/av/getAttributeViewKeysByAvID" | "/api/av/getMirrorDatabaseBlocks" => {
                json!({"avID":av})
            }
            "/api/av/getAttributeViewAddingBlockDefaultValues" => {
                json!({"avID":av,"blockID":carrier,"viewID":view,"groupID":"","previousID":item})
            }
            "/api/av/getAttributeViewRowSort" => {
                json!({"avID":av,"blockID":carrier,"viewID":view,"itemIDs":[item],"groupID":"","previousID":"","nextID":""})
            }
            "/api/av/getAttributeViewKeysByID" => json!({"avID":av,"keyIDs":[key]}),
            "/api/av/getAttributeViewFieldViews" => json!({"avID":av,"keyID":key}),
            "/api/av/getAttributeViewItemIDsByBoundIDs" => json!({"avID":av,"blockIDs":[bound]}),
            "/api/av/getAttributeViewBoundBlockIDsByItemIDs" => json!({"avID":av,"itemIDs":[item]}),
            "/api/av/getAttributeViewKeys" | "/api/av/getAttributeViewBacklinks" => {
                json!({"id":bound})
            }
            "/api/av/getAttributeViewItemStatuses" => json!({"id":av,"itemIDs":[item]}),
            "/api/av/getAttributeViewFilterSort" | "/api/av/renderAttributeView" => {
                json!({"id":av,"blockID":carrier})
            }
            "/api/av/searchAttributeView" => json!({"keyword":"样本库"}),
            "/api/av/searchAttributeViewRelationKey"
            | "/api/av/searchAttributeViewRollupDestKeys" => json!({"avID":av,"keyword":""}),
            "/api/av/getAttributeViewSearchTarget" => json!({"id":carrier,"keywords":["测试"]}),
            "/api/notebook/lsNotebooks"
            | "/api/search/listInvalidBlockRefs"
            | "/api/block/getRecentUpdatedBlocks"
            | "/api/filetree/getPinnedDocs"
            | "/api/tag/getTag"
            | "/api/bookmark/getBookmark"
            | "/api/attr/getBookmarkLabels" => json!({}),
            "/api/notebook/getNotebookInfo" | "/api/notebook/getNotebookConf" => {
                json!({"notebook":book})
            }
            "/api/filetree/getDailyNoteInfo" => json!({"notebook":book,"date":"2026-12-12"}),
            "/api/filetree/resolveDocPath" => {
                json!({"notebook":book,"start":{"kind":"root"},"segments":["样本","子项"]})
            }
            "/api/attr/batchGetBlockAttrs" => json!({"ids":[heading,block]}),
            "/api/block/getBlockDOM" | "/api/block/getBlockDOMWithEmbed" => json!({"id":heading}),
            "/api/block/getBlockDOMs" | "/api/block/getBlockDOMsWithEmbed" => {
                json!({"ids":[heading, block]})
            }
            "/api/block/getDOMText" | "/api/lute/spinBlockDOM" => {
                let block = store.api("/api/block/getBlockDOM", &json!({"id":block}));
                json!({"dom":block["data"]["dom"]})
            }
            "/api/graph/getGraph" => json!({"conf":{"dailyNote":true}}),
            "/api/graph/getLocalGraph" => json!({"id":root,"conf":{"type":{"paragraph":true}}}),
            "/api/filetree/getDoc" => json!({"id":root,"mode":0,"size":32,"includeDocInfo":true}),
            "/api/ref/getBacklinkDoc" | "/api/ref/getBackmentionDoc" => {
                json!({"defID":root,"refTreeID":"20261212000000-test004","keyword":""})
            }
            "/api/ref/getGlobalBacklinkContexts" => {
                let req = json!({"id":root,"sort":1,"containChildren":true});
                let list = store.api("/api/ref/getGlobalBacklinks", &req);
                json!({"id":root,"sort":1,"containChildren":true,"snapshot":list["data"]["snapshot"],"ids":[]})
            }
            "/api/ref/getBacklink2" => json!({"id":root,"k":"","mk":""}),
            "/api/ref/getGlobalBacklinks" => json!({"id":root,"sort":1,"containChildren":true}),
            "/api/search/searchRefBlock" => {
                json!({"id":block,"rootID":root,"k":"子项","beforeLen":12})
            }
            "/api/search/fullTextSearchBlock" => json!({"query":"样本"}),
            "/api/filetree/searchDocs" | "/api/search/searchTag" => json!({"k":"样本"}),
            "/api/filetree/listDocTreeRange" => json!({"notebook":book,"parentID":"","offset":0}),
            "/api/filetree/locateDocTreeItem" => json!({"notebook":book,"id":root}),
            "/api/filetree/listDocsByPath" | "/api/filetree/listDocTree" => {
                json!({"notebook":book,"path":doc_path})
            }
            "/api/outline/getDocHeadingNumbers" | "/api/outline/getDocOutline" => {
                json!({"id":root})
            }
            "/api/filetree/getDocPaths" => json!({"notebook":book,"ids":[root]}),
            "/api/filetree/getHPathByPath" => json!({"notebook":book,"path":doc_path}),
            "/api/filetree/getHPathsByPaths" => json!({"paths":[doc_path]}),
            "/api/filetree/getIDsByHPath" => json!({"notebook":book,"path":"/样本"}),
            "/api/block/getDocInfo"
            | "/api/block/getDocTitle"
            | "/api/block/getDocBlocksOrders"
            | "/api/block/getChildBlocks"
            | "/api/block/getTailChildBlocks"
            | "/api/block/getTreeStat" => json!({"id":root}),
            "/api/block/getBlockTreeInfos" => json!({"ids":[root,heading,block]}),
            "/api/block/getBlockRelevantIDs" | "/api/block/getBlockBreadcrumb" => {
                json!({"id":block})
            }
            "/api/block/getBlockBreadcrumbChildren" | "/api/block/getHeadingChildrenIDs" => {
                json!({"id":heading})
            }
            "/api/block/getDocsInfo" => json!({"ids":[root],"refCount":true,"av":false}),
            "/api/block/getBlockDefIDsByRefText" => json!({"anchor":"样本"}),
            "/api/block/getContentWordCount" => json!({"content":"测试段落"}),
            _ => json!({"id":block, "ids":[block]}),
        };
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
        "{} 个唯一路径，排除 {} 个 AI 路径，范围内 {} 个，{} 个只读样本通过，{} 个写入接口，{} 个未接入，{} 个需复核",
        paths.len(),
        counters[3],
        paths.len() - counters[3],
        counters[0],
        counters[4],
        counters[1],
        counters[2]
    );
    Ok(())
}
