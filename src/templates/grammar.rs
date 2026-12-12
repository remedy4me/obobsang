// Parse the whole template (including skipped branches) before evaluation.
// No expansion stage treats rendered strings or document fields as source.
use super::{Error, Result, TOO_LARGE, UNSUPPORTED, builtins, render::Value};

pub(super) enum Node<'a> {
    Literal(&'a str),
    Emit(Binding<'a>, Pipe<'a>),
    Block {
        kind: &'a str,
        bind: Binding<'a>,
        expr: Pipe<'a>,
        yes: Vec<Node<'a>>,
        no: Vec<Node<'a>>,
    },
}

#[derive(Default)]
pub(super) struct Binding<'a> {
    pub index: Option<&'a str>,
    pub name: Option<&'a str>,
    pub assign: bool,
}

pub(super) type Pipe<'a> = Vec<Command<'a>>;
pub(super) struct Command<'a> {
    pub function: Option<&'a str>,
    pub args: Vec<Arg<'a>>,
}
pub(super) enum Arg<'a> {
    Const(Value),
    Ref(&'a str),
    Cell(usize),
    Group(Pipe<'a>, Option<&'a str>),
}

const INVALID: Error = Error::Invalid("模板语法错误，请检查引号、括号、变量和条件结束符");
const MAX_DEPTH: usize = 20;
fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

pub(super) fn parse(source: &str, path: bool) -> Result<Vec<Node<'_>>> {
    parse_mode(source, path, false)
}
pub(super) fn parse_mode(source: &str, path: bool, formula: bool) -> Result<Vec<Node<'_>>> {
    let (start, end) = if path {
        ("{{", "}}")
    } else {
        (".action{", "}")
    };
    let mut parser = Parser {
        formula,
        input: source,
        start,
        end,
        left: 8192,
        tokens: 65536,
        names: vec![],
    };
    let (nodes, stop) = parser.sequence(0)?;
    if stop.is_some() {
        return Err(INVALID);
    }
    Ok(nodes)
}

struct Parser<'a> {
    formula: bool,
    input: &'a str,
    start: &'static str,
    end: &'static str,
    left: usize,
    tokens: usize,
    names: Vec<&'a str>,
}

type Sequence<'a> = (Vec<Node<'a>>, Option<Vec<&'a str>>);

impl<'a> Parser<'a> {
    fn sequence(&mut self, depth: usize) -> Result<Sequence<'a>> {
        if depth > MAX_DEPTH {
            return Err(TOO_LARGE);
        }
        let mut nodes = vec![];
        while let Some((literal, tail)) = self.input.split_once(self.start) {
            self.left = self.left.checked_sub(1).ok_or(TOO_LARGE)?;
            let trimmed = tail
                .strip_prefix('-')
                .filter(|rest| rest.starts_with(space));
            let text = if trimmed.is_some() {
                literal.trim_end_matches(space)
            } else {
                literal
            };
            if !text.is_empty() {
                nodes.push(Node::Literal(text));
            }
            let tail = trimmed.unwrap_or(tail);
            let (action, rest) = lex(tail, self.end, &mut self.tokens)?;
            self.input = rest;
            match action.as_slice() {
                [] => continue, // comment
                ["end", ..] | ["else", ..] => return Ok((nodes, Some(action))),
                ["if" | "with" | "range", ..] => nodes.push(self.block(&action, depth + 1)?),
                _ => {
                    let (bind, expr) = self.expression(&action, false)?;
                    nodes.push(Node::Emit(bind, expr));
                }
            }
        }
        if !self.input.is_empty() {
            nodes.push(Node::Literal(self.input));
            self.input = "";
        }
        Ok((nodes, None))
    }

    fn block(&mut self, tokens: &[&'a str], depth: usize) -> Result<Node<'a>> {
        let kind = tokens[0];
        let before = self.names.len();
        let (bind, expr) = self.expression(&tokens[1..], kind == "range")?;
        let outer = self.names.len();
        let (yes, stop) = self.sequence(depth)?;
        self.names.truncate(outer);
        let no = match stop.as_deref() {
            Some(["end"]) => vec![],
            Some(["else"]) => {
                let (other, end) = self.sequence(depth)?;
                if !matches!(end.as_deref(), Some(["end"])) {
                    return Err(INVALID);
                }
                other
            }
            Some(["else", rest @ ..]) if rest.first() == Some(&kind) && kind != "range" => {
                vec![self.block(rest, depth + 1)?]
            }
            _ => return Err(INVALID),
        };
        self.names.truncate(before);
        Ok(Node::Block {
            kind,
            bind,
            expr,
            yes,
            no,
        })
    }

    fn expression(&mut self, tokens: &[&'a str], range: bool) -> Result<(Binding<'a>, Pipe<'a>)> {
        let mut bind = Binding::default();
        let mut args = match tokens {
            [a, ",", b, op @ (":=" | "="), rest @ ..] if range => {
                bind = Binding {
                    index: Some(*a),
                    name: Some(*b),
                    assign: *op == "=",
                };
                rest
            }
            [a, op @ (":=" | "="), rest @ ..] => {
                bind = Binding {
                    index: None,
                    name: Some(*a),
                    assign: *op == "=",
                };
                rest
            }
            _ => tokens,
        };
        let expr = self.pipe(&mut args, 0)?;
        if !args.is_empty() {
            return Err(INVALID);
        }
        for name in [bind.index, bind.name].into_iter().flatten() {
            let id = name.strip_prefix('$').ok_or(INVALID)?;
            if id.is_empty()
                || !id.chars().all(|c| c == '_' || c.is_alphanumeric())
                || bind.assign && !self.names.contains(&name)
            {
                return Err(INVALID);
            }
            if !bind.assign {
                if self.names.len() >= 256 {
                    return Err(TOO_LARGE);
                }
                self.names.push(name);
            }
        }
        Ok((bind, expr))
    }

    fn pipe(&self, tokens: &mut &[&'a str], depth: usize) -> Result<Pipe<'a>> {
        if depth > MAX_DEPTH {
            return Err(TOO_LARGE);
        }
        let mut pipe = vec![];
        loop {
            let mut args = vec![];
            let mut function = None;
            while let Some((&tok, rest)) = tokens.split_first() {
                if matches!(tok, "|" | ")") {
                    break;
                }
                *tokens = rest;
                if args.is_empty()
                    && function.is_none()
                    && (builtins::known(tok) || self.formula && super::formula::numeric(tok))
                {
                    function = Some(tok);
                    continue;
                }
                if args.len() >= 128 {
                    return Err(TOO_LARGE);
                }
                let arg = match tok {
                    "(" => {
                        let nested = self.pipe(tokens, depth + 1)?;
                        let [")", tail @ ..] = *tokens else {
                            return Err(INVALID);
                        };
                        let mut member = None;
                        // A suffix must be adjacent, so (f x).Year is not
                        // confused with the second argument in (f x) .title.
                        if let [suffix, rest @ ..] = tail
                            && tokens[0].as_ptr().wrapping_add(1) == suffix.as_ptr()
                            && let Some(field) = suffix.strip_prefix('.')
                        {
                            if args.is_empty()
                                && function.is_none()
                                && builtins::callable_method(field)
                            {
                                function = Some(field);
                            } else if builtins::field(field) || self.formula && identifier(field) {
                                member = Some(field);
                            } else {
                                return Err(UNSUPPORTED);
                            }
                            *tokens = rest;
                        } else {
                            *tokens = tail;
                        }
                        Arg::Group(nested, member)
                    }
                    "true" | "false" => Arg::Const(Value::Bool(tok == "true")),
                    "now" => Arg::Ref(tok),
                    t if t.starts_with('"') => {
                        let val: String = serde_json::from_str(t).map_err(|_| INVALID)?;
                        if val.contains('\0') {
                            return Err(INVALID);
                        }
                        Arg::Const(Value::Text(val))
                    }
                    t if t.starts_with('`') => {
                        Arg::Const(Value::Text(t[1..t.len() - 1].replace('\r', "")))
                    }
                    t if t.starts_with(['.', '$']) || t.starts_with("now.") => {
                        let (base, field) = t.split_once('.').unwrap_or((tok, ""));
                        if !matches!(base, "" | "now" | "$") && !self.names.contains(&base) {
                            return Err(INVALID);
                        }
                        if self.formula
                            && args.is_empty()
                            && function.is_none()
                            && let Some((receiver, method)) = t.rsplit_once('.')
                            && receiver.contains('.')
                            && builtins::callable_method(method)
                        {
                            function = Some(method);
                            Arg::Ref(receiver)
                        } else if args.is_empty()
                            && function.is_none()
                            && builtins::callable_method(field)
                            && !(self.formula && matches!(base, "" | "$"))
                        {
                            function = Some(field);
                            Arg::Ref(if base.is_empty() { "." } else { base })
                        } else {
                            if (!field.is_empty()
                                && !builtins::field(field)
                                && !(self.formula && matches!(base, "" | "$") && identifier(field)))
                                || (t.ends_with('.') && t != ".")
                            {
                                return Err(UNSUPPORTED);
                            }
                            Arg::Ref(t)
                        }
                    }
                    _ if self.formula && tok.contains(['.', 'e', 'E']) => {
                        let value: f64 = tok.parse().map_err(|_| UNSUPPORTED)?;
                        if !value.is_finite() {
                            return Err(UNSUPPORTED);
                        }
                        Arg::Const(Value::Decimal(value))
                    }
                    _ => Arg::Const(Value::Int(tok.parse().map_err(|_| UNSUPPORTED)?)),
                };
                args.push(arg);
            }
            if function.is_none() && args.len() != 1 {
                return Err(INVALID);
            }
            if function.is_none() && !pipe.is_empty() {
                return Err(UNSUPPORTED);
            }
            pipe.push(Command { function, args });
            if let ["|", tail @ ..] = *tokens {
                *tokens = tail;
            } else {
                break;
            }
        }
        Ok(pipe)
    }
}

// A delimiter or a pipe inside a quoted string is data. Bound the scan even
// when a hostile input has no closing quote or action terminator.
fn lex<'a>(input: &'a str, end: &str, budget: &mut usize) -> Result<(Vec<&'a str>, &'a str)> {
    let mut buf = &input[..input.floor_char_boundary(4096.min(input.len()))];
    let scan_len = buf.len();
    let mut tokens = vec![];
    let comment = buf.trim_start_matches(space).starts_with("/*");
    if comment {
        let (_, rest) = buf.split_once("*/").ok_or(INVALID)?;
        buf = rest;
    }
    loop {
        let tail = buf.trim_start_matches(space);
        let trim =
            tail.len() < buf.len() && tail.strip_prefix('-').is_some_and(|s| s.starts_with(end));
        if trim || tail.starts_with(end) {
            if tokens.is_empty() && !comment {
                return Err(INVALID);
            }
            let rest = &input[scan_len - tail.len() + end.len() + usize::from(trim)..];
            return Ok((
                tokens,
                if trim {
                    rest.trim_start_matches(space)
                } else {
                    rest
                },
            ));
        }
        if tail.is_empty() || comment {
            return Err(INVALID);
        }
        *budget = budget.checked_sub(1).ok_or(TOO_LARGE)?;
        let size = match tail.as_bytes()[0] {
            b'"' | b'`' => {
                let raw = tail.as_bytes()[0] == b'`';
                let mut escape = false;
                tail.as_bytes()
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find_map(|(i, &c)| {
                        if escape {
                            escape = false;
                        } else if c == tail.as_bytes()[0] {
                            return Some(i + 1);
                        } else if !raw && c == b'\\' {
                            escape = true;
                        }
                        None
                    })
                    .ok_or(INVALID)?
            }
            b'(' | b')' | b'|' | b',' | b'=' => 1,
            b':' if tail.starts_with(":=") => 2,
            _ => tail
                .find(|c: char| space(c) || "()|,:=}\"`".contains(c))
                .unwrap_or(tail.len()),
        };
        if size == 0 {
            return Err(INVALID);
        }
        let (token, rest) = tail.split_at(size);
        tokens.push(token);
        buf = rest;
    }
}

fn identifier(field: &str) -> bool {
    field
        .split('.')
        .all(|name| !name.is_empty() && name.chars().all(|c| c == '_' || c.is_alphanumeric()))
}
