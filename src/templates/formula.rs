//! The AV dialect uses the shared, bounded template interpreter. Compile
//! static field paths to positional arguments before touching any row. A
//! formula never has the document context or access to arbitrary objects.
use super::{
    Connection, Error, Result, TOO_LARGE, UNSUPPORTED, builtins,
    grammar::{self, Arg, Node, Pipe},
    render,
};
#[path = "formula_decimal.rs"]
mod decimal;
use decimal::Decimal;
pub(crate) use render::Value;
pub(crate) struct Budget {
    pub now: i64,
    pub steps: usize,
    pub bytes: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Reference {
    pub name: String,
    pub id: bool,
    pub raw: bool,
    pub member: String,
}

pub(crate) struct Program<'a> {
    nodes: Vec<Node<'a>>,
    pub refs: Vec<Reference>,
}

impl<'a> Program<'a> {
    pub fn compile(source: &'a str) -> Result<Self> {
        if source.len() > 32 * 1024 || source.contains('\0') {
            return Err(TOO_LARGE);
        }
        let mut nodes = grammar::parse_mode(source, false, true)?;
        let mut refs = vec![];
        walk(&mut nodes, true, &mut refs)?;
        Ok(Self { nodes, refs })
    }
    pub fn render(&self, db: &Connection, cells: &[Value], budget: &mut Budget) -> Result<String> {
        if cells.len() != self.refs.len() {
            return Err(UNSUPPORTED);
        }
        render::formula(db, &self.nodes, cells, budget)
    }
}

fn walk(nodes: &mut [Node], root: bool, refs: &mut Vec<Reference>) -> Result<()> {
    for node in nodes {
        match node {
            Node::Literal(_) => (),
            Node::Emit(_, expr) => bind(expr, root, refs)?,
            Node::Block {
                kind,
                expr,
                yes,
                no,
                ..
            } => {
                bind(expr, root, refs)?;
                walk(yes, root && *kind == "if", refs)?;
                walk(no, root, refs)?;
            }
        }
    }
    Ok(())
}

fn slot(refs: &mut Vec<Reference>, mut r: Reference) -> Result<usize> {
    if !r.id
        && let Some(name) = r.name.strip_suffix("_raw")
    {
        r.name = name.to_owned();
        r.raw = true;
    }
    if r.name.is_empty()
        || r.name.len() > 4096
        || r.member.len() > 256
        || (!r.raw && !r.member.is_empty() && !builtins::field(&r.member))
    {
        return Err(UNSUPPORTED);
    }
    if let Some(i) = refs.iter().position(|v| v == &r) {
        return Ok(i);
    }
    if refs.len() >= 128 {
        return Err(TOO_LARGE);
    }
    refs.push(r);
    Ok(refs.len() - 1)
}

fn bind(pipe: &mut Pipe, root: bool, refs: &mut Vec<Reference>) -> Result<()> {
    for (position, command) in pipe.iter_mut().enumerate() {
        match command.function {
            Some("statBlock" | "getHPathByID" | "countif") => {
                return Err(Error::Invalid("数据库模板不允许访问文档或查询外部数据"));
            }
            Some("index")
                if let [Arg::Ref(base), key, ..] = command.args.as_slice()
                    && matches!(
                        *base,
                        "." | "$" | ".id_mod" | "$.id_mod" | ".id_mod_raw" | "$.id_mod_raw"
                    )
                    && (root || base.starts_with('$')) =>
            {
                let Arg::Const(Value::Text(key)) = key else {
                    return Err(Error::Invalid("数据库模板仅允许静态字段名称或 ID"));
                };
                if position != 0 || command.args.len() != 2 {
                    return Err(UNSUPPORTED);
                }
                let reference = Reference {
                    name: key.clone(),
                    id: base.contains("id_mod"),
                    raw: base.ends_with("_raw"),
                    member: String::new(),
                };
                command.function = None;
                command.args = vec![Arg::Cell(slot(refs, reference)?)];
                continue;
            }
            _ => (),
        }
        for arg in &mut command.args {
            match arg {
                Arg::Ref(token) if token.starts_with("$.") || root && token.starts_with('.') => {
                    let path = token
                        .trim_start_matches('$')
                        .strip_prefix('.')
                        .ok_or(UNSUPPORTED)?;
                    let (name, member) = path.split_once('.').unwrap_or((path, ""));
                    if name.is_empty() || matches!(name, "id_mod" | "id_mod_raw") {
                        return Err(UNSUPPORTED);
                    }
                    *arg = Arg::Cell(slot(
                        refs,
                        Reference {
                            name: name.into(),
                            id: false,
                            raw: false,
                            member: member.into(),
                        },
                    )?);
                }
                Arg::Ref("$") => return Err(UNSUPPORTED),
                Arg::Ref(token) if token.starts_with('.') && *token != "." => {
                    return Err(UNSUPPORTED);
                }
                Arg::Group(expr, member) => {
                    let before = refs.len();
                    bind(expr, root, refs)?;
                    if let Some(path) = member
                        && let [command] = expr.as_slice()
                        && command.function.is_none()
                        && let [Arg::Cell(i)] = command.args.as_slice()
                    {
                        let mut reference = refs[*i].clone();
                        if !reference.member.is_empty() {
                            return Err(UNSUPPORTED);
                        }
                        reference.member = path.to_string();
                        // Do not keep a bare raw structure as a required input.
                        if reference.raw && refs[*i].member.is_empty() {
                            if *i == before {
                                refs.pop();
                            }
                            let index = slot(refs, reference)?;
                            *arg = Arg::Cell(index);
                        } else if !builtins::field(path) {
                            return Err(UNSUPPORTED);
                        }
                    } else if member.is_some_and(|p| !builtins::field(p)) {
                        return Err(UNSUPPORTED);
                    }
                }
                _ => (),
            }
        }
    }
    Ok(())
}

pub(super) fn numeric(name: &str) -> bool {
    matches!(
        name,
        "float64"
            | "addf"
            | "add1f"
            | "mulf"
            | "subf"
            | "divf"
            | "minf"
            | "maxf"
            | "round"
            | "floor"
            | "ceil"
    )
}
fn number(value: &Value) -> Result<f64> {
    let n = match value {
        Value::Decimal(v) => *v,
        Value::Int(v) => *v as f64,
        Value::Text(v) => v.trim().parse().map_err(|_| UNSUPPORTED)?,
        Value::Missing => 0.0,
        _ => return Err(UNSUPPORTED),
    };
    if !n.is_finite() {
        return Err(UNSUPPORTED);
    }
    Ok(n)
}
pub(super) fn arithmetic(func: &str, args: &[Value]) -> Result<Value> {
    let Some((first, rest)) = args.split_first() else {
        return if func == "addf" {
            Ok(Value::Decimal(0.0))
        } else {
            Err(UNSUPPORTED)
        };
    };
    let mut n = number(first)?;
    match (func, rest) {
        ("float64", []) => (),
        ("floor", []) => n = n.floor(),
        ("ceil", []) => n = n.ceil(),
        ("round", [Value::Int(digits)]) if (-12..=12).contains(digits) => {
            let scale = 10f64.powi(*digits as i32);
            let scaled = n * scale;
            // Sprig uses math.Modf, including its signed fractional part.
            n = if scaled.fract() >= 0.5 {
                scaled.ceil()
            } else {
                scaled.floor()
            } / scale;
        }
        ("minf" | "maxf", _) => {
            for arg in rest {
                let b = number(arg)?;
                n = if func == "minf" { n.min(b) } else { n.max(b) };
            }
        }
        ("add1f", []) => {
            n = Decimal::from_float(n)?
                .apply("addf", Decimal::from_float(1.)?)?
                .float()?
        }
        ("addf" | "mulf" | "divf" | "subf", _) => {
            let mut d = Decimal::from_float(n)?;
            for arg in rest {
                d = d.apply(func, Decimal::from_float(number(arg)?)?)?;
            }
            n = d.float()?;
        }
        _ => return Err(UNSUPPORTED),
    }
    if !n.is_finite() {
        return Err(UNSUPPORTED);
    }
    Ok(Value::Decimal(n))
}

pub(crate) fn method(db: &Connection, value: &Value, member: &str) -> Result<Value> {
    builtins::method(db, value, member)
}
