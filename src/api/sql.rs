//! Bounded queries on an ephemeral in-memory projection. User-supplied SQL
//! is prepared exclusively by Projection, never by a Store connection.
pub(super) mod embed;
mod plan;
mod projection;

use super::{Store, required_string};
use crate::{Error, Result};
use plan::Plan;
use rusqlite::{
    Connection,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const DEFAULT: usize = 64;
const MAX_ROWS: usize = 256;
const REJECT: Error = Error::Invalid("SQL statement is not a read-only query");
const SIZE: Error = Error::Invalid("查询超出安全资源上限");
const SETUP: Error = Error::Invalid("无法生成安全块查询副本");

#[derive(Debug, Serialize)]
pub struct SqlPage {
    pub data: Vec<Value>,
    pub limit: usize,
    pub truncated: bool,
}

impl Store {
    /// Evaluate a single bounded SELECT against visible native blocks. Only
    /// plain JSON scalars are returned. Do not treat the text as HTML.
    pub fn query_sql(&self, statement: &str) -> Result<SqlPage> {
        self.project_sql(statement, true)
    }
    fn project_sql(&self, statement: &str, readonly: bool) -> Result<SqlPage> {
        let tx = self.0.unchecked_transaction()?;
        execute(&tx, statement, readonly)
    }
}

fn execute(source: &Connection, statement: &str, readonly: bool) -> Result<SqlPage> {
    let plan = Plan::parse(statement, readonly)?;
    let mut projection = Projection::new().map_err(|_| SETUP)?;
    if plan.needs_data {
        projection
            .populate(source, Instant::now() + Duration::from_secs(5))
            .map_err(|err| match err {
                Error::Invalid(_) => err,
                _ => SETUP,
            })?;
    }
    projection.run(plan, readonly)
}

pub(super) fn response(store: &Store, v: &Value) -> Value {
    let query = || -> Result<SqlPage> {
        if !v.is_object() {
            return Err(Error::Invalid("请求必须为 JSON 对象"));
        }
        let sql = required_string(v, "stmt")?;
        let mode = if v["mode"].is_null() {
            ""
        } else {
            required_string(v, "mode")?
        };
        match mode {
            "" | "readonly" => store.project_sql(sql, mode == "readonly"),
            "multiple" => Err(REJECT),
            _ => Err(Error::Invalid("unknown [mode]")),
        }
    };
    match query() {
        Ok(page) => {
            json!({"code":0,"msg":"","data":page.data,"limit":page.limit,"truncated":page.truncated})
        }
        Err(Error::Api { code, msg, data }) => json!({"code":code,"msg":msg,"data":data}),
        Err(Error::Invalid(msg)) => json!({"code":-1,"msg":msg,"data":null}),
        Err(_) => json!({"code":-1,"msg":SETUP.to_string(),"data":null}),
    }
}

struct Projection {
    db: Connection,
}

fn authorize(ctx: AuthContext<'_>) -> Authorization {
    use AuthAction::{Function, Read, Select};
    if ctx.accessor.is_some() {
        return Authorization::Deny;
    }
    match ctx.action {
        Select => Authorization::Allow,
        Read {
            table_name,
            column_name,
        } if plan::table(table_name)
            && ctx.database_name.is_none_or(|s| s == "main")
            && !column_name.eq_ignore_ascii_case("rowid") =>
        {
            Authorization::Allow
        }
        Function { function_name } if plan::function(&function_name.to_ascii_lowercase()) => {
            Authorization::Allow
        }
        _ => Authorization::Deny,
    }
}

fn failure(error: rusqlite::Error, readonly: bool) -> Error {
    use rusqlite::ErrorCode::*;
    match error.sqlite_error_code() {
        Some(OperationInterrupted | DiskFull | TooBig | OutOfMemory) => return SIZE,
        Some(AuthorizationForStatementDenied | ReadOnly) => return REJECT,
        _ => {}
    }
    let message = match &error {
        rusqlite::Error::SqlInputError { msg, .. } => msg.to_owned(),
        _ => "unsupported SQL query".to_owned(),
    };
    Error::Api {
        code: if readonly { -1 } else { 1 },
        msg: message,
        data: Value::Null,
    }
}
impl Projection {
    fn new() -> Result<Self> {
        let db = Connection::open_in_memory()?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_DQS_DML, false)?;
        db.execute_batch(
            "PRAGMA temp_store=MEMORY; PRAGMA trusted_schema=OFF;
 PRAGMA journal_mode=OFF; PRAGMA automatic_index=OFF;
 PRAGMA page_size=4096; PRAGMA max_page_count=8192;",
        )?;
        db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 256 * 1024)?;
        db.execute_batch(projection::SCHEMA)?;
        Ok(Self { db })
    }
    fn seal(&self) -> Result<()> {
        use Limit::*;
        self.db.execute_batch("PRAGMA query_only=ON;")?;
        for (k, v) in [
            (SQLITE_LIMIT_ATTACHED, 0),
            (SQLITE_LIMIT_WORKER_THREADS, 0),
            (SQLITE_LIMIT_LENGTH, 256 * 1024),
            (SQLITE_LIMIT_SQL_LENGTH, 8320),
            (SQLITE_LIMIT_COLUMN, 32),
            (SQLITE_LIMIT_EXPR_DEPTH, 32),
            (SQLITE_LIMIT_COMPOUND_SELECT, 1),
            (SQLITE_LIMIT_VDBE_OP, 8192),
            (SQLITE_LIMIT_FUNCTION_ARG, 8),
            (SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 128),
            (SQLITE_LIMIT_VARIABLE_NUMBER, 0),
            (SQLITE_LIMIT_TRIGGER_DEPTH, 0),
        ] {
            self.db.set_limit(k, v)?;
        }
        let deadline = Instant::now() + Duration::from_millis(750);
        let mut steps = 0;
        self.db.progress_handler(
            500,
            Some(move || {
                steps += 500;
                steps > 4_000_000 || Instant::now() > deadline
            }),
        );
        self.db.authorizer(Some(authorize));
        Ok(())
    }
    fn run(self, plan: Plan, readonly: bool) -> Result<SqlPage> {
        self.seal()?;
        let map = |e| failure(e, readonly);
        let mut stmt = self.db.prepare(&plan.sql).map_err(map)?;
        if !stmt.readonly()
            || stmt.is_explain() != 0
            || stmt.parameter_count() != 0
            || stmt.column_count() == 0
        {
            return Err(REJECT);
        }
        let keys = stmt
            .column_names()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut rows = stmt.query([]).map_err(map)?;
        let mut page = SqlPage {
            data: vec![],
            limit: if plan.default_limit { DEFAULT } else { 0 },
            truncated: false,
        };
        let mut budget = 4usize << 20;
        let mut encoded = 4usize << 20;
        while let Some(row) = rows.next().map_err(map)? {
            if plan.default_limit && page.data.len() == DEFAULT {
                page.truncated = true;
                break;
            }
            if page.data.len() >= MAX_ROWS {
                return Err(SIZE);
            }
            let mut item = serde_json::Map::new();
            for (i, key) in keys.iter().enumerate() {
                let value = match row.get_ref(i).map_err(map)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(f) if f.is_finite() => json!(f),
                    ValueRef::Text(bytes) => {
                        Value::String(std::str::from_utf8(bytes).map_err(|_| REJECT)?.to_owned())
                    }
                    _ => return Err(REJECT),
                };
                budget = budget
                    .checked_sub(key.len() + value.as_str().map_or(0, str::len) + 64)
                    .ok_or(SIZE)?;
                item.insert(key.clone(), value);
            }
            let output = Value::Object(item);
            encoded = encoded
                .checked_sub(output.to_string().len() + 1)
                .ok_or(SIZE)?;
            page.data.push(output);
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorizer_remains_independent_of_the_query_grammar() {
        let projection = Projection::new().unwrap();
        assert_eq!(projection.db.path(), Some(""));
        assert_eq!(
            projection
                .db
                .pragma_query_value(None, "temp_store", |r| r.get::<_, i32>(0))
                .unwrap(),
            2
        );
        projection.seal().unwrap();
        // Exercise SQLite's authorization directly, bypassing Plan::parse. No
        // statement is executed, and the private connection contains no user data.
        for stmt in [
            "select * from sqlite_schema",
            "pragma table_info(blocks)",
            "select current_timestamp",
            "select random()",
            "select sqlite_version()",
            "select rowid from blocks",
            "select load_extension('x')",
            "create temp table x(t)",
            "delete from refs",
            "update blocks set name='x'",
            "attach ':memory:' as another",
            "begin",
            "savepoint s",
        ] {
            assert!(projection.db.prepare(stmt).is_err(), "{stmt}")
        }
        assert!(projection.db.prepare("select count(*) from blocks").is_ok())
    }
}
