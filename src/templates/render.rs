use super::{
    Connection, Error, Fields, LIMIT, Result, TOO_LARGE, UNSUPPORTED, builtins,
    grammar::{self, Arg, Binding, Node, Pipe},
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Missing,
    Root,
    Text(String),
    Int(i64),
    // Go time.Month and time.Weekday have integer comparisons but print names.
    NamedInt(i64, String),
    Decimal(f64),
    Duration(i64),
    Stats(std::collections::BTreeMap<&'static str, usize>),
    Bool(bool),
    Time(i64),
    List(Vec<Value>),
}
impl Value {
    pub fn truth(&self) -> bool {
        match self {
            Self::Missing => false,
            Self::Bool(b) => *b,
            Self::Int(n) | Self::NamedInt(n, _) | Self::Duration(n) => *n != 0,
            Self::Decimal(n) => *n != 0.0,
            Self::Text(s) => !s.is_empty(),
            Self::List(items) => !items.is_empty(),
            _ => true,
        }
    }
    pub fn string(&self) -> Result<String> {
        match self {
            Self::Missing => Ok("<no value>".into()),
            Self::Int(n) => Ok(n.to_string()),
            Self::Decimal(n) => Ok(n.to_string()),
            Self::Text(s) | Self::NamedInt(_, s) => Ok(s.clone()),
            Self::Bool(b) => Ok(b.to_string()),
            _ => Err(Error::Invalid("模板需要明确指定输出格式")),
        }
    }
    pub fn integer(&self) -> Result<i64> {
        match self {
            Self::Int(n) | Self::NamedInt(n, _) => Ok(*n),
            Self::Decimal(n) => Ok(*n as i64),
            Self::Missing => Ok(0),
            Self::Text(s) => s.parse().map_err(|_| UNSUPPORTED),
            _ => Err(UNSUPPORTED),
        }
    }
    pub(crate) fn size(&self) -> usize {
        32 + match self {
            Self::Text(s) | Self::NamedInt(_, s) => s.len(),
            Self::List(items) => items.iter().map(Self::size).sum(),
            _ => 0,
        }
    }
}

struct Engine<'a> {
    db: &'a Connection,
    fields: Fields,
    cells: Option<&'a [Value]>,
    now: i64,
    stats: Option<Value>,
    vars: Vec<(&'a str, Value)>,
    bytes: usize,
    steps: usize,
    text: String,
    limit: usize,
}

pub(super) fn expand(
    db: &Connection,
    input: &str,
    now: i64,
    fields: Fields,
    path: bool,
) -> Result<String> {
    let nodes = grammar::parse(input, path)?;
    let mut engine = Engine {
        db,
        fields,
        cells: None,
        now,
        stats: None,
        vars: vec![],
        bytes: 32 * 1024 * 1024,
        steps: 100_000,
        text: String::new(),
        limit: if path { 65536 } else { LIMIT },
    };
    engine.walk(&nodes, &Value::Root)?;
    Ok(engine.text)
}

impl<'a> Engine<'a> {
    fn tick(&mut self) -> Result<()> {
        self.steps = self.steps.checked_sub(1).ok_or(TOO_LARGE)?;
        Ok(())
    }
    fn append(&mut self, s: &str) -> Result<()> {
        if self.text.len() + s.len() > self.limit || s.contains('\0') {
            return Err(TOO_LARGE);
        }
        self.text.push_str(s);
        Ok(())
    }
    fn arg(&mut self, arg: &Arg<'a>, dot: &Value) -> Result<Value> {
        self.tick()?;
        let value = match arg {
            Arg::Group(expr, member) => {
                let v = self.eval(expr, dot)?;
                if let Some(field) = member {
                    builtins::method(self.db, &v, field)?
                } else {
                    return Ok(v);
                }
            }
            Arg::Const(v) => v.clone(),
            Arg::Cell(i) => self
                .cells
                .and_then(|v| v.get(*i))
                .ok_or(UNSUPPORTED)?
                .clone(),
            Arg::Ref(name) => {
                let (key, field) = name.split_once('.').unwrap_or((name, ""));
                let time = Value::Time(self.now);
                let base = match key {
                    "" => dot,
                    "$" => &Value::Root,
                    "now" => &time,
                    _ => {
                        &self
                            .vars
                            .iter()
                            .rev()
                            .find(|(k, _)| *k == key)
                            .ok_or(UNSUPPORTED)?
                            .1
                    }
                };
                if field.is_empty() {
                    base.clone()
                } else if base == &Value::Root {
                    let key = format!(".{field}");
                    Value::Text(
                        self.fields
                            .values
                            .get(key.as_str())
                            .ok_or(Error::Invalid("模板需要当前文档或父文档的原生信息"))?
                            .clone(),
                    )
                } else {
                    builtins::method(self.db, base, field)?
                }
            }
        };
        self.charge(&value)?;
        Ok(value)
    }
    fn charge(&mut self, val: &Value) -> Result<()> {
        let size = val.size();
        if size > 1024 * 1024 {
            return Err(TOO_LARGE);
        }
        self.bytes = self.bytes.checked_sub(size).ok_or(TOO_LARGE)?;
        Ok(())
    }
    fn document(&mut self, func: &str, id: &str) -> Result<Value> {
        if self.fields.values.get(".id").map(String::as_str) != Some(id) || id.is_empty() {
            return Err(Error::Invalid("模板仅允许读取当前文档"));
        }
        if func == "getHPathByID" {
            return Ok(Value::Text(
                self.fields.values.get(".hPath").ok_or(UNSUPPORTED)?.clone(),
            ));
        }
        if let Some(stats) = &self.stats {
            return Ok(stats.clone());
        }
        let (book, note) = self.fields.current.ok_or(UNSUPPORTED)?;
        let raw: Option<String> = self.db.query_row(
            "SELECT structure FROM notes WHERE book=? AND id=? AND trash=0",
            (book, note),
            |r| r.get(0),
        )?;
        let raw = raw.ok_or(UNSUPPORTED)?;
        let tree: serde_json::Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| UNSUPPORTED)?;
        if tree["ID"] != id {
            return Err(UNSUPPORTED);
        }
        let stats = Value::Stats(crate::api::document_stat(&tree)?);
        self.stats = Some(stats.clone());
        Ok(stats)
    }
    fn eval(&mut self, pipe: &Pipe<'a>, dot: &Value) -> Result<Value> {
        let mut last = None;
        for cmd in pipe {
            self.tick()?;
            let Some(func) = cmd.function else {
                last = Some(self.arg(&cmd.args[0], dot)?);
                continue;
            };
            let mut args = vec![];
            for arg in &cmd.args {
                let v = self.arg(arg, dot)?;
                let stop = (func == "and" && !v.truth()) || (func == "or" && v.truth());
                args.push(v);
                if stop {
                    last = None;
                    break;
                }
            }
            if let Some(v) = last.take() {
                args.push(v);
            }
            let val = match (func, args.as_slice()) {
                ("statBlock" | "getHPathByID", [Value::Text(id)]) if self.cells.is_none() => {
                    self.document(func, id)?
                }
                _ if self.cells.is_some() && super::formula::numeric(func) => {
                    super::formula::arithmetic(func, &args)?
                }
                ("index", [Value::Root, Value::Text(field)]) if builtins::field(field) => {
                    Value::Text(
                        self.fields
                            .values
                            .get(format!(".{field}").as_str())
                            .ok_or(UNSUPPORTED)?
                            .clone(),
                    )
                }
                _ => builtins::run(self.db, func, &args)?,
            };
            self.charge(&val)?;
            last = Some(val);
        }
        last.ok_or(UNSUPPORTED)
    }
    fn bind(&mut self, b: &Binding<'a>, index: usize, value: &Value) -> Result<()> {
        for (key, v) in [(b.index, &Value::Int(index as i64)), (b.name, value)] {
            if let Some(k) = key {
                self.charge(v)?;
                if b.assign {
                    self.vars
                        .iter_mut()
                        .rev()
                        .find(|(s, _)| *s == k)
                        .ok_or(UNSUPPORTED)?
                        .1 = v.clone();
                } else {
                    self.vars.push((k, v.clone()));
                }
            }
        }
        Ok(())
    }
    fn walk(&mut self, nodes: &[Node<'a>], dot: &Value) -> Result<()> {
        for node in nodes {
            self.tick()?;
            match node {
                Node::Literal(s) => self.append(s)?,
                Node::Emit(bind, expr) => {
                    let v = self.eval(expr, dot)?;
                    if bind.name.is_some() {
                        self.bind(bind, 0, &v)?;
                    } else {
                        if self.cells.is_some()
                            && let Value::List(values) = &v
                        {
                            self.append("[")?;
                            for (i, item) in values.iter().enumerate() {
                                if i > 0 {
                                    self.append(" ")?
                                }
                                self.append(&item.string()?)?;
                            }
                            self.append("]")?;
                        } else {
                            self.append(&v.string()?)?;
                        }
                    }
                }
                Node::Block {
                    kind,
                    bind,
                    expr,
                    yes,
                    no,
                } => {
                    let before = self.vars.len();
                    let v = self.eval(expr, dot)?;
                    if *kind == "range" {
                        let Value::List(ref items) = v else {
                            return Err(UNSUPPORTED);
                        };
                        for (i, item) in items.iter().enumerate() {
                            self.tick()?;
                            self.bind(bind, i, item)?;
                            self.walk(yes, item)?;
                            self.vars.truncate(before);
                        }
                        if items.is_empty() {
                            self.bind(bind, 0, &v)?;
                            self.walk(no, dot)?;
                        }
                    } else {
                        self.bind(bind, 0, &v)?;
                        if v.truth() {
                            self.walk(yes, if *kind == "with" { &v } else { dot })?;
                        } else {
                            self.walk(no, dot)?;
                        }
                    }
                    self.vars.truncate(before);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn formula<'a>(
    db: &'a Connection,
    nodes: &[Node<'a>],
    cells: &'a [Value],
    budget: &mut super::formula::Budget,
) -> Result<String> {
    let steps = budget.steps.min(16_384);
    let bytes = budget.bytes.min(2 * 1024 * 1024);
    let mut engine = Engine {
        db,
        fields: Fields::default(),
        cells: Some(cells),
        now: budget.now,
        stats: None,
        vars: vec![],
        bytes,
        steps,
        text: String::new(),
        limit: 65536,
    };
    let result = engine.walk(nodes, &Value::Root);
    budget.steps -= steps - engine.steps;
    budget.bytes -= bytes - engine.bytes;
    budget.bytes = budget
        .bytes
        .checked_sub(engine.text.len())
        .ok_or(TOO_LARGE)?;
    result?;
    if engine.text == "<no value>" {
        engine.text.clear();
    }
    Ok(engine.text)
}
