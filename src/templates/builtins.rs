// Restricted pure subset of text/template, Sprig and filesys/template.go.
// Keep names explicit: e.g. no SQL, arbitrary methods, includes, file, network,
// environment, process, dynamic code, or document creation functions.
use super::{
    Connection, Result, TOO_LARGE, UNSUPPORTED,
    date::{self, Calendar},
    render::Value::{self, *},
};
use std::cmp::Ordering;

const MAX: usize = 512 * 1024;
pub(super) fn known(s: &str) -> bool {
    matches!(
        s,
        "statBlock"
            | "getHPathByID"
            | "parseTime"
            | "toDate"
            | "mustToDate"
            | "date"
            | "htmlDate"
            | "unixEpoch"
            | "dateModify"
            | "date_modify"
            | "mustDateModify"
            | "must_date_modify"
            | "ISOWeekDate"
            | "ISOYear"
            | "ISOWeek"
            | "ISOMonth"
            | "Weekday"
            | "WeekdayCN"
            | "WeekdayCN2"
            | "eq"
            | "ne"
            | "gt"
            | "ge"
            | "lt"
            | "le"
            | "and"
            | "or"
            | "not"
            | "empty"
            | "default"
            | "coalesce"
            | "ternary"
            | "len"
            | "list"
            | "tuple"
            | "index"
            | "first"
            | "last"
            | "join"
            | "splitList"
            | "has"
            | "until"
            | "untilStep"
            | "countif"
            | "int"
            | "int64"
            | "atoi"
            | "toString"
            | "add"
            | "add1"
            | "sub"
            | "mul"
            | "div"
            | "mod"
            | "min"
            | "max"
            | "pow"
            | "trim"
            | "trimAll"
            | "trimPrefix"
            | "trimSuffix"
            | "upper"
            | "lower"
            | "contains"
            | "hasPrefix"
            | "hasSuffix"
            | "replace"
            | "repeat"
            | "nospace"
            | "quote"
            | "squote"
            | "cat"
            | "print"
            | "println"
            | "printf"
            | "runeCount"
            | "wordCount"
    )
}
pub(super) fn field(s: &str) -> bool {
    matches!(
        s,
        "WordCount"
            | "RuneCount"
            | "ImageCount"
            | "RefCount"
            | "BlockCount"
            | "LinkCount"
            | "title"
            | "id"
            | "parentID"
            | "alias"
            | "name"
            | "hPath"
            | "rootID"
            | "Year"
            | "Month"
            | "Day"
            | "Weekday"
            | "YearDay"
            | "Hour"
            | "Minute"
            | "Second"
            | "Unix"
            | "Hours"
            | "Minutes"
            | "Seconds"
    )
}

pub(super) fn callable_method(field: &str) -> bool {
    matches!(
        field,
        "Format" | "AddDate" | "Sub" | "Before" | "After" | "Equal"
    )
}
pub(super) fn method(db: &Connection, value: &Value, field: &str) -> Result<Value> {
    if let Stats(stats) = value {
        return Ok(Int(*stats.get(field).ok_or(UNSUPPORTED)? as i64));
    }
    if let Duration(seconds) = value {
        return Ok(Decimal(
            *seconds as f64
                / match field {
                    "Hours" => 3600.0,
                    "Minutes" => 60.0,
                    "Seconds" => 1.0,
                    _ => return Err(UNSUPPORTED),
                },
        ));
    }
    let Time(stamp) = *value else {
        return Err(UNSUPPORTED);
    };
    let cal = Calendar::at(db, stamp)?;
    let token = match field {
        "Year" => "2006",
        "Day" => "02",
        "YearDay" => "002",
        "Hour" => "15",
        "Minute" => "04",
        "Second" => "05",
        "Unix" => return Ok(Int(stamp)),
        "Month" => {
            return Ok(NamedInt(
                cal.format("01")?.parse().map_err(|_| UNSUPPORTED)?,
                cal.format("January")?,
            ));
        }
        "Weekday" => {
            return Ok(NamedInt(
                cal.field("Weekday")?.parse().map_err(|_| UNSUPPORTED)?,
                cal.format("Monday")?,
            ));
        }
        _ => return Err(UNSUPPORTED),
    };
    Ok(Int(cal.format(token)?.parse().map_err(|_| UNSUPPORTED)?))
}

fn compare(a: &Value, b: &Value) -> Result<Ordering> {
    Ok(match (a, b) {
        (Int(a) | NamedInt(a, _), Int(b) | NamedInt(b, _)) => a.cmp(b),
        (Decimal(a), Decimal(b)) => a.partial_cmp(b).ok_or(UNSUPPORTED)?,
        (Text(a), Text(b)) => a.cmp(b),
        (Bool(a), Bool(b)) => a.cmp(b),
        _ => return Err(UNSUPPORTED),
    })
}

pub(super) fn run(db: &Connection, fn_name: &str, args: &[Value]) -> Result<Value> {
    let num = |x: Option<i64>| x.map(Int).ok_or(UNSUPPORTED);
    match (fn_name, args) {
        ("Format", [Time(t), Text(fmt)]) => Ok(Text(Calendar::at(db, *t)?.format(fmt)?)),
        ("AddDate", [Time(t), Int(years), Int(months), Int(days)]) => {
            Ok(Time(date::add_date(db, *t, *years, *months, *days)?))
        }
        ("Sub", [Time(t), Time(other)]) => {
            let seconds = t.checked_sub(*other).ok_or(UNSUPPORTED)?;
            seconds.checked_mul(1_000_000_000).ok_or(UNSUPPORTED)?;
            Ok(Duration(seconds))
        }
        ("Before", [Time(t), Time(other)]) => Ok(Bool(t < other)),
        ("After", [Time(t), Time(other)]) => Ok(Bool(t > other)),
        ("Equal", [Time(t), Time(other)]) => Ok(Bool(t == other)),
        ("parseTime", [Text(text)]) => Ok(Time(date::parse_any(db, text)?)),
        ("toDate" | "mustToDate", [Text(layout), Text(text)]) => {
            Ok(Time(date::parse(db, layout, text)?))
        }
        ("date", [Text(layout), Time(t) | Int(t)]) => {
            Ok(Text(Calendar::at(db, *t)?.format(layout)?))
        }
        ("htmlDate", [Time(t) | Int(t)]) => Ok(Text(Calendar::at(db, *t)?.format("2006-01-02")?)),
        ("unixEpoch", [Time(t)]) => Ok(Text(t.to_string())),
        (
            "dateModify" | "date_modify" | "mustDateModify" | "must_date_modify",
            [Text(d), Time(t)],
        ) => Ok(Time(date::shift(*t, d)?)),
        ("ISOWeekDate", [Int(day), Time(t)]) => Ok(Time(date::iso_date(db, *t, &day.to_string())?)),
        (
            "ISOWeek" | "ISOYear" | "ISOMonth" | "Weekday" | "WeekdayCN" | "WeekdayCN2",
            [Time(t)],
        ) => {
            let stamp = if fn_name == "ISOMonth" {
                date::iso_date(db, *t, "4")?
            } else {
                *t
            };
            let text = Calendar::at(db, stamp)?.field(fn_name)?;
            if fn_name.starts_with("WeekdayCN") {
                Ok(Text(text))
            } else {
                Ok(Int(text.parse().map_err(|_| UNSUPPORTED)?))
            }
        }
        ("not" | "empty", [v]) => Ok(Bool(!v.truth())),
        ("and" | "or", [.., v]) => Ok(v.clone()),
        ("eq", [left, _, ..]) => {
            for right in &args[1..] {
                if compare(left, right)?.is_eq() {
                    return Ok(Bool(true));
                }
            }
            Ok(Bool(false))
        }
        ("ne" | "lt" | "gt" | "ge" | "le", [a, b]) => {
            let ord = compare(a, b)?;
            Ok(Bool(match fn_name {
                "ne" => !ord.is_eq(),
                "gt" => ord.is_gt(),
                "ge" => ord.is_ge(),
                "lt" => ord.is_lt(),
                _ => ord.is_le(),
            }))
        }
        ("default", [fallback, v]) => Ok(if v.truth() { v } else { fallback }.clone()),
        ("coalesce", _) => args.iter().find(|v| v.truth()).cloned().ok_or(UNSUPPORTED),
        ("ternary", [yes, no, Bool(v)]) => Ok(if *v { yes } else { no }.clone()),
        ("len", [Text(s)]) => Ok(Int(s.len() as i64)),
        ("len", [List(items)]) => Ok(Int(items.len() as i64)),
        ("list" | "tuple", _) if !args.iter().any(|v| matches!(v, List(_) | Root)) => {
            Ok(List(args.to_vec()))
        }
        ("index", [List(items), Int(n)]) => items.get(*n as usize).cloned().ok_or(UNSUPPORTED),
        ("first", [List(v)]) => v.first().cloned().ok_or(UNSUPPORTED),
        ("last", [List(v)]) => v.last().cloned().ok_or(UNSUPPORTED),
        ("has", [v, List(items)]) => Ok(Bool(items.contains(v))),
        ("join", [Text(sep), List(v)]) => join(v, sep),
        ("splitList", [Text(sep), Text(s)]) if !sep.is_empty() => {
            let parts: Vec<_> = s
                .split(sep)
                .take(1025)
                .map(|s| Text(s.to_string()))
                .collect();
            if parts.len() > 1024 {
                return Err(TOO_LARGE);
            }
            Ok(List(parts))
        }
        ("until", [Int(n)]) => sequence(0, *n, if *n >= 0 { 1 } else { -1 }),
        ("untilStep", [Int(a), Int(b), Int(n)]) => sequence(*a, *b, *n),
        ("countif", [List(items), Text(op), threshold]) => {
            let n = threshold.integer()?;
            let mut count = 0;
            for value in items {
                let Ok(i) = value.integer() else { continue };
                let hit = match op.as_str() {
                    "gt" => i > n,
                    "ge" => i >= n,
                    "eq" => i == n,
                    "le" => i <= n,
                    "lt" => i < n,
                    _ => return Err(UNSUPPORTED),
                };
                if hit {
                    count += 1;
                }
            }
            Ok(Int(count))
        }
        ("int" | "int64" | "atoi", [v]) => Ok(Int(v.integer()?)),
        ("add1", [v]) => num(v.integer()?.checked_add(1)),
        ("sub", [a, b]) => num(a.integer()?.checked_sub(b.integer()?)),
        ("div", [a, b]) => num(a.integer()?.checked_div(b.integer()?)),
        ("mod", [a, b]) => num(a.integer()?.checked_rem(b.integer()?)),
        ("pow", [a, b]) => num(a
            .integer()?
            .checked_pow(b.integer()?.try_into().map_err(|_| UNSUPPORTED)?)),
        ("min" | "max" | "add" | "mul", [first, rest @ ..]) => {
            let mut n = first.integer()?;
            for v in rest {
                let x = v.integer()?;
                n = match fn_name {
                    "min" => n.min(x),
                    "max" => n.max(x),
                    "add" => n.checked_add(x).ok_or(UNSUPPORTED)?,
                    _ => n.checked_mul(x).ok_or(UNSUPPORTED)?,
                };
            }
            Ok(Int(n))
        }
        ("toString", [v]) => Ok(Text(v.string()?)),
        ("trim", [Text(s)]) => Ok(Text(s.trim().into())),
        ("trimAll", [Text(chars), Text(s)]) if chars.len() <= 64 => {
            Ok(Text(s.trim_matches(|c| chars.contains(c)).into()))
        }
        ("trimPrefix", [Text(p), Text(s)]) => Ok(Text(s.strip_prefix(p).unwrap_or(s).into())),
        ("trimSuffix", [Text(p), Text(s)]) => Ok(Text(s.strip_suffix(p).unwrap_or(s).into())),
        ("upper", [Text(s)]) => Ok(Text(s.to_uppercase())),
        ("lower", [Text(s)]) => Ok(Text(s.to_lowercase())),
        ("nospace", [Text(s)]) => Ok(Text(s.chars().filter(|c| !c.is_whitespace()).collect())),
        ("contains", [Text(sub), Text(s)]) => Ok(Bool(s.contains(sub))),
        ("hasPrefix", [Text(prefix), Text(s)]) => Ok(Bool(s.starts_with(prefix))),
        ("hasSuffix", [Text(suffix), Text(s)]) => Ok(Bool(s.ends_with(suffix))),
        ("replace", [Text(old), Text(new), Text(s)]) => {
            if s.matches(old).count().saturating_mul(new.len()) > MAX {
                return Err(TOO_LARGE);
            }
            Ok(Text(s.replace(old, new)))
        }
        ("repeat", [Int(n), Text(s)]) => {
            if !(0..=65536).contains(n) || s.len() * (*n as usize) > MAX {
                return Err(TOO_LARGE);
            }
            Ok(Text(s.repeat(*n as usize)))
        }
        ("runeCount" | "wordCount", [Text(s)]) => {
            let mut n = 0;
            let mut ascii = false;
            for c in s.chars() {
                if !c.is_whitespace() && (fn_name == "runeCount" || !ascii || !c.is_ascii()) {
                    n += 1;
                }
                ascii = c.is_ascii() && !c.is_whitespace();
            }
            Ok(Int(n))
        }
        ("cat", _) => join(args, " "),
        ("quote" | "squote", _) => {
            let quoted = args
                .iter()
                .map(|v| {
                    let s = v.string()?;
                    Ok(Text(if fn_name == "quote" {
                        quoted(&s)?
                    } else {
                        format!("'{s}'")
                    }))
                })
                .collect::<Result<Vec<_>>>()?;
            join(&quoted, " ")
        }
        ("print" | "println", _) => {
            let mut out = String::new();
            let mut space = false;
            for (i, v) in args.iter().enumerate() {
                if i > 0 && (fn_name == "println" || space && !matches!(v, Text(_))) {
                    out.push(' ');
                }
                out.push_str(&v.string()?);
                space = !matches!(v, Text(_));
            }
            if fn_name == "println" {
                out.push('\n');
            }
            Ok(Text(out))
        }
        ("printf", [Text(fmt), rest @ ..]) => printf(fmt, rest),
        _ => Err(UNSUPPORTED),
    }
}

fn sequence(start: i64, stop: i64, step: i64) -> Result<Value> {
    if step == 0 {
        return Err(UNSUPPORTED);
    }
    let mut items = Vec::new();
    let mut i = start;
    while if step > 0 { i < stop } else { i > stop } {
        if items.len() >= 1024 {
            return Err(TOO_LARGE);
        }
        items.push(Int(i));
        i = i.checked_add(step).ok_or(UNSUPPORTED)?;
    }
    Ok(List(items))
}
fn join(values: &[Value], sep: &str) -> Result<Value> {
    let mut out = String::new();
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(&v.string()?);
        if out.len() > MAX {
            return Err(TOO_LARGE);
        }
    }
    Ok(Text(out))
}
fn quoted(s: &str) -> Result<String> {
    serde_json::to_string(s).map_err(|_| UNSUPPORTED)
}

// Bounded subset of Go fmt. Refuse unknown verbs and dynamic widths.
fn printf(fmt: &str, args: &[Value]) -> Result<Value> {
    let mut chars = fmt.chars().peekable();
    let mut args = args.iter();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if chars.next_if_eq(&'%').is_some() {
            out.push('%');
            continue;
        }
        let zero = chars.next_if_eq(&'0').is_some();
        let mut width = 0;
        while let Some(d) = chars.next_if(char::is_ascii_digit) {
            width = 10 * width + (d as usize - '0' as usize);
            if width > 1024 {
                return Err(TOO_LARGE);
            }
        }
        let mut precision = None;
        if chars.next_if_eq(&'.').is_some() {
            let mut digits = 0;
            while let Some(d) = chars.next_if(char::is_ascii_digit) {
                digits = 10 * digits + (d as usize - '0' as usize);
                if digits > 16 {
                    return Err(TOO_LARGE);
                }
            }
            precision = Some(digits);
        }
        let value = args.next().ok_or(UNSUPPORTED)?;
        let verb = chars.next();
        if precision.is_some() && verb != Some('f') {
            return Err(UNSUPPORTED);
        }
        let text = match (verb, value) {
            (Some('f'), Decimal(n)) => format!("{:.*}", precision.unwrap_or(6), n),
            (Some('v'), _) | (Some('s'), Text(_)) | (Some('t'), Bool(_)) | (Some('d'), Int(_)) => {
                value.string()?
            }
            (Some('d'), NamedInt(n, _)) => n.to_string(),
            (Some('s'), NamedInt(_, s)) => s.clone(),
            (Some('q'), Text(s)) => quoted(s)?,
            _ => return Err(UNSUPPORTED),
        };
        let count = width.saturating_sub(text.chars().count());
        let mut tail = text.as_str();
        if zero && matches!(value, Int(_) | Decimal(_)) && text.starts_with('-') {
            out.push('-');
            tail = &text[1..];
        }
        out.extend(std::iter::repeat_n(if zero { '0' } else { ' ' }, count));
        out.push_str(tail);
        if out.len() > MAX {
            return Err(TOO_LARGE);
        }
    }
    if args.next().is_some() {
        return Err(UNSUPPORTED);
    }
    Ok(Text(out))
}
