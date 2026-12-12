//! A database block points to a separate AV resource. Create both in a
//! single write transaction; inserting a mirror only writes the note.
use super::{array, block_view, blocks, can_add_view, fields, new_table_view, text};
use crate::{Error, Result, Store, siyuan};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const INVALID: Error = Error::Invalid("数据库、视图或文档位置无效");
const SCOPE: Error = Error::Invalid("请在已打开的工作空间笔记中插入数据库");
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DatabaseSource {
    Create {
        name: String,
        primary: String,
        select: String,
    },
    Existing {
        file: i64,
        file_revision: i64,
        view: String,
    },
}
#[derive(Debug, Serialize)]
pub struct InsertedDatabase {
    pub revision: i64,
    pub block: String,
    pub file: i64,
    pub view: String,
}
#[derive(Debug, Serialize)]
pub struct DatabaseCatalog {
    pub blocks: usize,
    pub databases: Vec<DatabaseEntry>,
}
#[derive(Debug, Serialize)]
pub struct DatabaseEntry {
    pub file: i64,
    pub revision: i64,
    pub name: String,
    pub id: String,
    pub views: Vec<InsertView>,
}
#[derive(Debug, Serialize)]
pub struct InsertView {
    pub id: String,
    pub name: String,
    pub layout: String,
}

struct Scope {
    workspace: i64,
    folder: String,
    shared: bool,
}
impl Scope {
    fn get(store: &Store, id: i64, revision: i64) -> Result<Self> {
        let (scope, current) = store
            .0
            .query_row(
                "SELECT b.workspace,b.source_path,coalesce(w.full_import,0),n.revision
             FROM notes n JOIN books b ON b.id=n.book
             LEFT JOIN workspace_origins w ON w.workspace=b.workspace
             WHERE n.id=? AND n.trash=0 AND b.workspace IS NOT NULL AND b.source_path IS NOT NULL",
                [id],
                |r| {
                    Ok((
                        Scope {
                            workspace: r.get(0)?,
                            folder: r.get(1)?,
                            shared: r.get(2)?,
                        },
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or(SCOPE)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        Ok(scope)
    }
    fn path(&self, av: &str) -> String {
        if self.shared {
            format!("storage/av/{av}.json")
        } else {
            format!("{}/storage/av/{av}.json", self.folder)
        }
    }
}

fn name(value: &str) -> Result<&str> {
    let s = value.trim();
    if s.is_empty() || s.len() > 4096 || value.chars().any(char::is_control) {
        return Err(Error::Invalid("请填写有效的数据库名称"));
    }
    Ok(s)
}
fn usable(av: &Value) -> bool {
    block_view::safe_key(text(&av["id"]))
        && can_add_view(av)
        && array(&av["views"])
            .iter()
            .all(|v| block_view::safe_key(text(&v["id"])))
        && fields::canonical(av, &["id", "name", "views", "keyValues", "spec"])
        && av.get("name").is_none_or(Value::is_string)
}

// Match NewAttributeView in kernel/av/av.go. Default select options are
// intentionally empty. Reuse native column construction for all metadata.
fn blank(store: &Store, stamp: &str, title: &str, primary: &str, select: &str) -> Result<Value> {
    if primary.trim() == select.trim() {
        return Err(Error::Invalid("初始字段名称不能重复"));
    }
    let new = || blocks::new_id(&store.0, stamp);
    let primary = fields::key(&new()?, primary, "block")?;
    let select = fields::key(&new()?, select, "select")?;
    let mut doc = json!({"spec":8,"id":new()?,"name":name(title)?,"keyIDs":null,
        "keyValues":[{"key":primary},{"key":select}],"views":[]});
    let mut view = new_table_view(&doc, &new()?, &new()?, "表格")?;
    let obj = view.as_object_mut().ok_or(INVALID)?;
    obj.remove("itemIds");
    obj.remove("sorts");
    view["conditionalColors"] = Value::Null;
    view["groupCreated"] = json!(0);
    view["groupItemIds"] = Value::Null;
    view["groupFolded"] = json!(false);
    view["groupHidden"] = json!(0);
    view["groupSort"] = json!(0);
    view["table"]["showRelationIcon"] = json!(true);
    doc["views"] = json!([view]);
    fields::check(&doc)?;
    Ok(doc)
}

impl Store {
    // The reader needs just the title, not other rows or formula results.
    // Invalid or inaccessible files keep the ordinary unlabelled button.
    pub fn database_labels(&self, id: i64, doc: &Value) -> Value {
        #[derive(Deserialize)]
        struct Label {
            id: String,
            name: String,
        }
        let mut labels = json!({});
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![doc];
        while let Some(node) = stack.pop() {
            stack.extend(array(&node["Children"]));
            let key = text(&node["AttributeViewID"]);
            if node["Type"] != "NodeAttributeView" || !seen.insert(key) {
                continue;
            }
            let Ok(file) = self.block_file(id, key) else {
                continue;
            };
            let Ok(bytes) = self.0.query_row(
                "SELECT coalesce(edited,data) FROM accessible_resources WHERE id=?",
                [file],
                |r| r.get::<_, Vec<u8>>(0),
            ) else {
                continue;
            };
            if let Ok(label) = serde_json::from_slice::<Label>(
                bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
            ) && label.id == key
            {
                labels[key] =
                    json!({"file":file,"name":label.name.chars().take(256).collect::<String>()});
            }
        }
        labels
    }

    // Only enumerate AV files when the user chooses an existing database.
    // Counting must not materialize plain text or allocate a block ID per paragraph.
    pub fn database_slot_count(&self, id: i64, revision: i64) -> Result<usize> {
        let _tx = self.0.unchecked_transaction()?;
        Scope::get(self, id, revision)?;
        self.count_top_level(id)
    }

    fn count_top_level(&self, id: i64) -> Result<usize> {
        Ok(self.0.query_row(
            "SELECT CASE WHEN structure IS NOT NULL THEN
               json_array_length(ltrim(structure,char(65279)),'$.Children') END,
             CASE WHEN structure IS NULL THEN body END FROM notes WHERE id=?",
            [id],
            |r| match r.get::<_, Option<usize>>(0)? {
                Some(count) => Ok(count),
                None => Ok(r.get::<_, String>(1)?.split("\n\n").count()),
            },
        )?)
    }

    pub fn database_catalog(&self, id: i64, revision: i64) -> Result<DatabaseCatalog> {
        let _tx = self.0.unchecked_transaction()?;
        let scope = Scope::get(self, id, revision)?;
        let blocks = self.count_top_level(id)?;
        let mut q = self.0.prepare(
            "SELECT id,path FROM resources WHERE workspace=?1
            AND (path GLOB 'storage/av/*.json' OR
              (instr(path,?2||'/storage/av/')=1 AND path GLOB '*.json')) ORDER BY path",
        )?;
        let mut rows = q.query(params![scope.workspace, scope.folder])?;
        let mut databases = Vec::new();
        while let Some(r) = rows.next()? {
            let file = r.get(0)?;
            let path: String = r.get(1)?;
            let Some(key) = path
                .strip_prefix("storage/av/")
                .or_else(|| {
                    path.strip_prefix(&scope.folder)?
                        .strip_prefix("/storage/av/")
                })
                .and_then(|p| p.strip_suffix(".json"))
                .filter(|s| block_view::safe_key(s))
            else {
                continue;
            };
            if self.linked_file(scope.workspace, key)? != Some(file) {
                continue;
            }
            let (_, revision, av) = match self.av(file) {
                Ok(value) => value,
                Err(Error::Invalid(_)) => continue,
                Err(e) => return Err(e),
            };
            if av["id"] != key || !usable(&av) {
                continue;
            }
            let views: Vec<_> = array(&av["views"])
                .iter()
                .filter(|v| block_view::openable(v))
                .map(|v| InsertView {
                    id: text(&v["id"]).to_string(),
                    name: text(&v["name"]).to_string(),
                    layout: text(&v["type"]).to_string(),
                })
                .collect();
            if !views.is_empty() {
                databases.push(DatabaseEntry {
                    file,
                    revision,
                    name: text(&av["name"]).to_string(),
                    id: key.into(),
                    views,
                });
            }
        }
        databases.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(DatabaseCatalog { blocks, databases })
    }

    pub fn insert_database(
        &self,
        id: i64,
        revision: i64,
        index: usize,
        source: DatabaseSource,
    ) -> Result<InsertedDatabase> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let scope = Scope::get(self, id, revision)?;
        let mut root = self.read_document(id, revision, false)?;
        let children = root["Children"].as_array_mut().ok_or(INVALID)?;
        if index > children.len()
            || children
                .get(index)
                .is_some_and(|v| v["Type"] == "NodeKramdownBlockIAL")
        {
            return Err(INVALID);
        }
        let stamp = blocks::stamp(&tx)?;
        let block = blocks::new_id(&tx, &stamp)?;
        if tx.prepare_cached("SELECT 1 FROM source_blocks WHERE block=?1 UNION ALL SELECT 1 FROM main.notes WHERE source_id=?1 LIMIT 1")?.exists([&block])? {
            return Err(Error::Conflict);
        }
        let (file, av, requested) = match source {
            DatabaseSource::Create {
                name,
                primary,
                select,
            } => {
                let av = blank(self, &stamp, &name, &primary, &select)?;
                let key = text(&av["id"]);
                if tx.prepare_cached("SELECT 1 FROM resources WHERE workspace=?1 AND path IN
                    (SELECT ?2 UNION ALL SELECT source_path||'/'||?2 FROM main.books WHERE workspace=?1)")?.exists(params![scope.workspace,format!("storage/av/{key}.json")])? {
                    return Err(INVALID);
                }
                tx.execute(
                    "INSERT INTO resources(workspace,path,data,edited) VALUES(?,?,x'',?)",
                    params![
                        scope.workspace,
                        scope.path(key),
                        serde_json::to_vec_pretty(&av).map_err(|_| INVALID)?
                    ],
                )?;
                let view = text(&av["views"][0]["id"]).to_string();
                (tx.last_insert_rowid(), av, view)
            }
            DatabaseSource::Existing {
                file,
                file_revision,
                view,
            } => {
                let (workspace, av) = self.field_source(file, file_revision)?;
                if workspace != scope.workspace || !usable(&av) {
                    return Err(INVALID);
                }
                (file, av, view)
            }
        };
        let av_id = text(&av["id"]);
        let mut node = json!({"Type":"NodeAttributeView","ID":block,"AttributeViewID":av_id,
            "Properties":{"id":block,"updated":stamp,"custom-sy-av-view":requested}});
        // Repeat exactly the lookup used when opening a block so another
        // notebook's private AV can never be linked, including by stale IPC.
        if self.block_file(id, av_id)? != file {
            return Err(INVALID);
        }
        let mapping = block_view::resolve(file, &av, &node, Some(&requested))?;
        node["AttributeViewType"] = json!(mapping.layout);
        children.insert(index, node);
        blocks::touch(&mut root, &stamp)?;
        let raw = root.to_string();
        let (_, draft) = siyuan::parse(&raw)?;
        let revision = self.write_revision(id, revision, draft, Some(raw))?;
        tx.commit()?;
        Ok(InsertedDatabase {
            revision,
            block,
            file,
            view: requested,
        })
    }

    pub fn rename_database(&self, id: i64, revision: i64, title: &str) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (_, mut doc) = self.field_source(id, revision)?;
        if !usable(&doc) {
            return Err(INVALID);
        }
        let title = name(title)?;
        if doc["name"] != title {
            doc["name"] = json!(title);
            self.write_table(id, revision, &doc)?;
        }
        tx.commit()?;
        Ok(())
    }
}
