//! Positive, bounded grammar. SQLite still prepares the original single
//! statement on the private connection under a separate authorizer.
use super::{DEFAULT, MAX_ROWS, REJECT, SIZE};
use crate::{Error, Result};
use regex::Regex;
use std::sync::LazyLock;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)\A(?:[ \n\r\t\x0c]+|--[^\n]*|/\*.*?\*/|'(?:[^']|'')*'|"[^"]+"|`[^`]+`|\[[^\]]+\]|[A-Za-z_][A-Za-z_0-9]*|[0-9]+(?:\.[0-9]+)?|<>|!=|==|<=|>=|[=<>.(),;*+-])"#).unwrap()
});
const INVALID: Error = Error::Invalid("超出安全 SELECT 语法范围");

pub(super) fn table(name: &str) -> bool {
    matches!(name, "blocks" | "refs" | "attributes" | "spans")
}
pub(super) fn function(name: &str) -> bool {
    matches!(
        name,
        "count"
            | "sum"
            | "min"
            | "max"
            | "avg"
            | "total"
            | "length"
            | "lower"
            | "upper"
            | "substr"
            | "trim"
            | "ltrim"
            | "rtrim"
            | "coalesce"
            | "ifnull"
            | "nullif"
            | "instr"
            | "abs"
            | "round"
            | "like"
    )
}

pub(super) struct Plan {
    pub sql: String,
    pub default_limit: bool,
    pub needs_data: bool,
}
struct Parser {
    words: Vec<String>,
    at: usize,
    needs_data: bool,
    subquery: bool,
    distinct: bool,
}
impl Plan {
    pub fn parse(sql: &str, readonly: bool) -> Result<Self> {
        if sql.len() > 8192 {
            return Err(SIZE);
        }
        let sql = sql.trim();
        if sql.is_empty() {
            return Err(Error::Invalid("Field [stmt] must not be empty"));
        }

        if sql.contains('\0') {
            return Err(INVALID);
        }
        let mut at = 0;
        let mut end = 0;
        let mut closed = false;
        let mut words = Vec::new();
        let mut depth = 0usize;
        while at < sql.len() {
            let m = TOKEN.find(&sql[at..]).ok_or(INVALID)?;
            let raw = m.as_str();
            at += m.end();
            if raw.starts_with("--") || raw.starts_with("/*") || raw.trim().is_empty() {
                continue;
            }
            if closed {
                return Err(Error::Invalid("SQL statement is not single"));
            }
            if raw == ";" {
                closed = true;
                continue;
            }
            if raw == "(" {
                depth += 1
            }
            if raw == ")" {
                depth = depth.checked_sub(1).ok_or(INVALID)?
            }
            if depth > 12 || words.len() >= 384 || raw.len() > 1024 {
                return Err(SIZE);
            }
            end = at;
            words.push(raw.to_ascii_lowercase());
        }
        if depth != 0 {
            return Err(INVALID);
        }
        let mut p = Parser {
            words,
            at: 0,
            needs_data: false,
            subquery: false,
            distinct: false,
        };
        if p.peek() != "select" {
            return Err(REJECT);
        }
        let explicit = p.select(false, readonly)?;
        if p.at != p.words.len() {
            return Err(INVALID);
        }
        // Bound even queries that sort, without changing the response's limit field.
        let mut statement = sql[..end].to_owned();
        if !explicit {
            statement.push_str(&format!("\nLIMIT {}", DEFAULT + 1))
        }
        Ok(Self {
            sql: statement,
            default_limit: !explicit,
            needs_data: p.needs_data,
        })
    }
}
impl Parser {
    fn peek(&self) -> &str {
        self.words.get(self.at).map_or("", String::as_str)
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.peek() == s {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn require(&mut self, s: &str) -> Result<()> {
        if self.eat(s) { Ok(()) } else { Err(INVALID) }
    }
    fn ident(&mut self) -> Result<String> {
        let raw = self.peek();
        let value = raw.trim_matches(['"', '`', '[', ']']);
        if value.len() > 100
            || value.is_empty()
            || value.starts_with(|c: char| c.is_ascii_digit())
            || !value.chars().all(|c| c == '_' || c.is_alphanumeric())
        {
            return Err(INVALID);
        }
        let out = value.to_owned();
        self.at += 1;
        Ok(out)
    }
    fn number(&mut self, max: usize) -> Result<usize> {
        let n = self.peek().parse::<usize>().map_err(|_| INVALID)?;
        if n > max {
            return Err(SIZE);
        }
        self.at += 1;
        Ok(n)
    }
    fn literal(&mut self) -> bool {
        let start = self.at;
        let signed = self.eat("-") || self.eat("+");
        if self.peek().starts_with(|c: char| c.is_ascii_digit())
            || !signed && (self.peek().starts_with('\'') || self.peek() == "null")
        {
            self.at += 1;
            true
        } else {
            self.at = start;
            false
        }
    }
    fn column(&mut self) -> Result<()> {
        self.ident()?;
        if self.eat(".") {
            self.ident()?;
        }
        Ok(())
    }
    fn expr(&mut self) -> Result<()> {
        if self.literal() {
            return Ok(());
        }
        if self.words.get(self.at + 1).is_some_and(|s| s == "(") {
            let f = self.ident()?;
            if !function(&f) || f == "like" {
                return Err(REJECT);
            }
            self.require("(")?;
            if f == "count" && self.eat("*") {
                return self.require(")");
            }
            if self.eat("distinct") {
                if f != "count" || self.distinct {
                    return Err(INVALID);
                }
                self.distinct = true;
                self.column()?
            } else {
                self.expr()?;
                while self.eat(",") {
                    if matches!(f.as_str(), "trim" | "ltrim" | "rtrim") {
                        return Err(INVALID);
                    }
                    if f == "instr" && (!self.peek().starts_with('\'') || self.peek().len() > 130) {
                        return Err(INVALID);
                    }
                    self.expr()?
                }
            }
            self.require(")")?;
        } else {
            self.column()?
        }
        Ok(())
    }
    fn condition(&mut self, nested: bool, ro: bool) -> Result<()> {
        loop {
            self.eat("not");
            if self.eat("(") {
                self.condition(nested, ro)?;
                self.require(")")?;
            } else if !nested && self.eat("exists") {
                self.require("(")?;
                self.select(true, ro)?;
                self.require(")")?;
            } else {
                self.expr()?;
                self.eat("not");
                if self.eat("in") {
                    self.require("(")?;
                    if self.peek() == "select" && !nested {
                        self.select(true, ro)?;
                    } else {
                        self.expr()?;
                        while self.eat(",") {
                            self.expr()?
                        }
                    }
                    self.require(")")?;
                } else if self.eat("like") {
                    if !self.peek().starts_with('\'')
                        || self.peek().len() > 130
                        || self.peek().matches('%').count() > 2
                    {
                        return Err(INVALID);
                    }
                    self.at += 1;
                } else if self.eat("between") {
                    self.expr()?;
                    self.require("and")?;
                    self.expr()?;
                } else if self.eat("is") {
                    self.eat("not");
                    self.expr()?;
                } else if matches!(
                    self.peek(),
                    "=" | "==" | "!=" | "<>" | "<" | ">" | "<=" | ">="
                ) {
                    self.at += 1;
                    self.expr()?;
                }
            }
            if !self.eat("and") && !self.eat("or") {
                return Ok(());
            }
        }
    }
    fn alias(&mut self) -> Result<Option<String>> {
        if self.eat("as")
            || !matches!(
                self.peek(),
                "" | ","
                    | ")"
                    | "on"
                    | "left"
                    | "inner"
                    | "join"
                    | "from"
                    | "where"
                    | "group"
                    | "order"
                    | "having"
                    | "limit"
                    | "union"
                    | "cross"
                    | "right"
                    | "full"
                    | "natural"
                    | "except"
                    | "intersect"
            )
        {
            return self.ident().map(Some);
        }
        Ok(None)
    }
    fn source(&mut self, readonly: bool) -> Result<(String, String)> {
        let name = self.ident()?;
        if !table(&name) {
            return Err(Error::Api {
                code: if readonly { -1 } else { 1 },
                msg: format!("no such table: {name}"),
                data: serde_json::Value::Null,
            });
        }
        self.needs_data = true;
        let alias = self.alias()?.unwrap_or_else(|| name.clone());
        Ok((name, alias))
    }
    fn qualified(&mut self) -> Result<(String, String)> {
        let alias = self.ident()?;
        self.require(".")?;
        Ok((alias, self.ident()?))
    }
    fn select(&mut self, nested: bool, readonly: bool) -> Result<bool> {
        self.require("select")?;
        if nested && std::mem::replace(&mut self.subquery, true) {
            return Err(INVALID);
        }
        let distinct = self.eat("distinct");
        if distinct && std::mem::replace(&mut self.distinct, true) {
            return Err(INVALID);
        }
        let mut columns = 0;
        loop {
            columns += 1;
            if self.eat("*") {
                if distinct || columns > 1 {
                    return Err(INVALID);
                }
                break;
            }
            if self.words.get(self.at + 1).is_some_and(|s| s == ".")
                && self.words.get(self.at + 2).is_some_and(|s| s == "*")
            {
                if distinct || columns > 1 {
                    return Err(INVALID);
                }
                self.ident()?;
                self.at += 2;
                break;
            }
            if distinct {
                self.column()?
            } else {
                self.expr()?
            }
            self.alias()?;
            if !self.eat(",") {
                break;
            }
            if columns >= 24 || distinct && columns >= 2 {
                return Err(INVALID);
            }
        }
        let mut joined = false;
        if self.eat("from") {
            let (_, left) = self.source(readonly)?;
            if matches!(self.peek(), "join" | "inner" | "left") {
                if nested || distinct {
                    return Err(INVALID);
                }
                self.eat("left");
                self.eat("inner");
                self.require("join")?;
                let (table, right) = self.source(readonly)?;
                if left == right || table != "blocks" {
                    return Err(INVALID);
                }
                self.require("on")?;
                let (a, b) = self.qualified()?;
                self.require("=")?;
                let (c, d) = self.qualified()?;
                // Joining only onto a unique visible block ID bounds the cardinality.
                if !(a == left && c == right && d == "id" || a == right && b == "id" && c == left) {
                    return Err(INVALID);
                }
                joined = true;
            }
        }
        if self.eat("where") {
            self.condition(nested, readonly)?
        }
        if self.eat("group") {
            if joined || nested {
                return Err(INVALID);
            }
            self.require("by")?;
            self.column()?;
            if self.eat(",") {
                self.column()?
            }
            if self.eat("having") {
                self.condition(nested, readonly)?
            }
        }
        if self.eat("order") {
            if nested {
                return Err(INVALID);
            }
            self.require("by")?;
            let mut terms = 0;
            loop {
                terms += 1;
                if terms > 4 {
                    return Err(SIZE);
                }
                self.expr()?;
                if !self.eat("asc") {
                    self.eat("desc");
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        if !self.eat("limit") {
            return Ok(false);
        }
        let first = self.number(MAX_ROWS)?;
        let (count, offset) = if self.eat("offset") {
            (first, self.number(MAX_ROWS)?)
        } else if self.eat(",") {
            (self.number(MAX_ROWS)?, first)
        } else {
            (first, 0)
        };
        if count + offset > MAX_ROWS {
            return Err(SIZE);
        }
        Ok(true)
    }
}
