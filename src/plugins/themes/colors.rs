//! A small, non-executing reader of :root color declarations. This does not
//! implement the CSS cascade or resolve arbitrary CSS functions.
use crate::{Error, Result};
use std::collections::BTreeMap;

type Palette = BTreeMap<String, String>;
type Vars = BTreeMap<String, (u8, String)>;
const LIMIT: Error = Error::Invalid("主题样式过于复杂");
const BOTH: u8 = 3;
const LIGHT: u8 = 1;
const DARK: u8 = 2;

fn scope(selector: &str, name: &str) -> Option<(u8, u8)> {
    let mut s = selector.trim();
    let mut priority = 0;
    if let Some(inner) = s.strip_prefix(":root") {
        s = inner;
        priority += 1;
    } else if let Some(inner) = s.strip_prefix("html") {
        s = inner;
    } else if !s.starts_with('[') {
        return None;
    }
    let mut mode = BOTH;
    while !s.is_empty() {
        let (attr, rest) = s.strip_prefix('[')?.split_once(']')?;
        let (key, value) = attr.split_once('=')?;
        let value = value.trim().trim_matches(['\'', '"']);
        mode &= match (key.trim(), value) {
            ("data-theme-mode", "light") => LIGHT,
            ("data-theme-mode", "dark") => DARK,
            ("data-light-theme", v) if v == name => LIGHT,
            ("data-dark-theme", v) if v == name => DARK,
            _ => return None,
        };
        priority += 1;
        if priority > 6 {
            return None;
        }
        s = rest;
    }
    Some((mode, priority))
}
fn variables(css: &str, name: &str) -> Result<[Vars; 2]> {
    let mut list = [Vars::new(), Vars::new()];
    let mut part = String::new();
    let mut scopes = vec![];
    let mut quote = None;
    let mut brackets = 0_u32;
    let mut chars = css.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            part.push(c);
            if let Some(x) = chars.next() {
                part.push(x);
            }
            continue;
        }
        if quote.is_some() {
            if quote == Some(c) {
                quote = None;
            }
            part.push(c);
            continue;
        }
        if matches!(c, '\'' | '"') {
            quote = Some(c);
        }
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(x) = chars.next() {
                if x == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
            part.push(' ');
            continue;
        }
        if c == '(' {
            brackets += 1;
        }
        if c == ')' {
            brackets = brackets.saturating_sub(1);
        }
        if brackets > 0 || !matches!(c, ';' | '{' | '}') {
            part.push(c);
            continue;
        }
        if c == '{' {
            if scopes.len() >= 32 {
                return Err(LIMIT);
            }
            let mut rule = [None; 2];
            if scopes.is_empty() && part.len() <= 4096 {
                for (m, p) in part.split(',').filter_map(|s| scope(s, name)) {
                    for (i, v) in rule.iter_mut().enumerate() {
                        if m & (1 << i) != 0 {
                            *v = (*v).max(Some(p));
                        }
                    }
                }
            }
            scopes.push(rule);
        } else {
            if let Some(rule) = scopes.last()
                && let Some((key, raw)) = part.split_once(':')
            {
                let key = key.trim();
                let raw = raw.trim();
                if key.starts_with("--")
                    && key.len() <= 100
                    && raw.len() <= 256
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    let important = raw.strip_suffix("!important");
                    for (rank, vars) in rule.iter().zip(&mut list) {
                        if let Some(rank) = rank {
                            let rank = rank + if important.is_some() { 8 } else { 0 };
                            if vars.get(key).is_none_or(|(p, _)| *p <= rank) {
                                vars.insert(
                                    key.to_owned(),
                                    (rank, important.unwrap_or(raw).trim().to_owned()),
                                );
                                if vars.len() > 2048 {
                                    return Err(LIMIT);
                                }
                            }
                        }
                    }
                }
            }
            if c == '}' {
                scopes.pop();
            }
        }
        part.clear();
    }
    Ok(list)
}

#[derive(Copy, Clone)]
struct Color([u8; 3], f64);
impl Color {
    fn on(self, base: Self) -> Self {
        Self(
            std::array::from_fn(|i| {
                (self.0[i] as f64 * self.1 + base.0[i] as f64 * (1. - self.1)).round() as u8
            }),
            1.,
        )
    }
    fn hex(self) -> String {
        let [r, g, b] = self.0;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}
fn component(s: &str, max: f64) -> Option<f64> {
    let n = if let Some(percent) = s.strip_suffix('%') {
        percent.parse::<f64>().ok()? / 100.0 * max
    } else {
        s.parse().ok()?
    };
    (0.0..=max).contains(&n).then_some(n)
}
fn color(value: &str) -> Option<Color> {
    if let Some(h) = value.strip_prefix('#') {
        if !matches!(h.len(), 3 | 4 | 6 | 8) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut out = [255; 4];
        for (i, chunk) in h
            .as_bytes()
            .chunks(if h.len() <= 4 { 1 } else { 2 })
            .enumerate()
        {
            let n = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
            out[i] = if chunk.len() == 1 { n * 17 } else { n };
        }
        return Some(Color([out[0], out[1], out[2]], out[3] as f64 / 255.));
    }
    let lower = value.to_ascii_lowercase();
    let args = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))?
        .strip_suffix(')')?;
    let parts = if args.contains(',') {
        let values = args.split(',').map(str::trim).collect::<Vec<_>>();
        if !(3..=4).contains(&values.len()) {
            return None;
        }
        values
    } else {
        let (channels, alpha) = args
            .split_once('/')
            .map_or((args, None), |(c, a)| (c, Some(a.trim())));
        let mut values = channels.split_ascii_whitespace().collect::<Vec<_>>();
        if values.len() != 3 {
            return None;
        }
        if let Some(alpha) = alpha {
            values.push(alpha);
        }
        values
    };
    let channel = |i: usize| component(parts[i], 255.).map(|x| x.round() as u8);
    let alpha = if parts.len() == 4 {
        component(parts[3], 1.)?
    } else {
        1.
    };
    Some(Color([channel(0)?, channel(1)?, channel(2)?], alpha))
}
fn resolve(vars: &Vars, raw: &str, fuel: &mut u8) -> Option<Color> {
    if *fuel == 0 {
        return None;
    }
    *fuel -= 1;
    let Some(inner) = raw.strip_prefix("var(").and_then(|s| s.strip_suffix(')')) else {
        return color(raw);
    };
    let (key, fallback) = inner
        .split_once(',')
        .map_or((inner, None), |(k, v)| (k, Some(v.trim())));
    vars.get(key.trim())
        .and_then(|(_, v)| resolve(vars, v, fuel))
        .or_else(|| resolve(vars, fallback?, fuel))
}
fn palette(vars: &Vars, dark: bool) -> Option<Palette> {
    let get = |key: &str| resolve(vars, &vars.get(key)?.1, &mut 16);
    let mut output = Palette::new();
    let default = if dark {
        Color([27, 33, 32], 1.)
    } else {
        Color([255, 254, 250], 1.)
    };
    let paper = get("--b3-theme-background").map(|c| c.on(default));
    if let Some(c) = paper {
        output.insert("paper".into(), c.hex());
    }
    let base = paper.unwrap_or(default);
    let primary = get("--b3-theme-primary").filter(|c| c.1 > 0.)?;
    output.insert("accent".into(), primary.on(base).hex());
    let surface = get("--b3-theme-surface").map_or(base, |c| c.on(base));
    let mark = get("--b3-protyle-inline-mark-background").map_or(base, |c| c.on(base));
    for (key, var, back) in [
        ("ink", "theme-on-background", base),
        ("muted", "theme-on-surface", surface),
        ("side", "theme-surface", base),
        ("active", "theme-primary-lightest", base),
        ("line", "theme-background-light", base),
        ("line", "border-color", base),
        ("link", "protyle-inline-link-color", base),
        ("reference", "protyle-inline-blockref-color", base),
        ("file", "protyle-inline-fileref-color", base),
        ("mark", "protyle-inline-mark-background", base),
        ("markInk", "protyle-inline-mark-color", mark),
        ("inline", "protyle-code-background", base),
        ("strong", "protyle-inline-strong-color", base),
        ("em", "protyle-inline-em-color", base),
        ("quote", "callout-note", base),
    ] {
        if let Some(c) = get(&format!("--b3-{var}")) {
            output.insert(key.into(), c.on(back).hex());
        }
    }
    Some(output)
}
pub(super) fn extract(text: &str, name: &str) -> Result<[Option<Palette>; 2]> {
    let vars = variables(text, name)?;
    Ok([palette(&vars[0], false), palette(&vars[1], true)])
}
