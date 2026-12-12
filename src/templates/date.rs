// Calendar helpers mirror kernel/util/time.go. All SQL is fixed, with date
// values bound as data. The template cannot supply SQLite expressions.
use crate::{Error, Result};
use rusqlite::Connection;
const INVALID: Error = Error::Invalid("模板日期无效或格式暂不支持");
const WEEK: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTH: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub(super) fn parse_any(db: &Connection, text: &str) -> Result<i64> {
    let layout = match text.len() {
        8 => "20060102",
        10 if text.contains('/') => "2006/01/02",
        10 => "2006-01-02",
        14 => "20060102150405",
        16 => "2006-01-02 15:04",
        19 if text.contains('T') => "2006-01-02T15:04:05",
        19 => "2006-01-02 15:04:05",
        _ => return Err(INVALID),
    };
    parse(db, layout, text)
}

pub(super) fn parse(db: &Connection, layout: &str, text: &str) -> Result<i64> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let canonical = match layout {
        "2006-01-02" if text.len() == 10 => format!("{text} 00:00:00"),
        "2006-01-02 15:04:05" if text.len() == 19 => text.to_owned(),
        "2006-01-02 15:04" if text.len() == 16 => format!("{text}:00"),
        "2006-01-02T15:04:05" if text.len() == 19 && text.as_bytes()[10] == b'T' => {
            text.replace('T', " ")
        }
        "2006/01/02" | "2006.01.02" | "2006年01月02日" | "02/01/2006" | "01/02/2006"
        | "02-01-2006"
            if text.len() == layout.len() =>
        {
            let fmt = match layout {
                "2006/01/02" => "%Y/%m/%d",
                "2006.01.02" => "%Y.%m.%d",
                "2006年01月02日" => "%Y年%m月%d日",
                "02/01/2006" => "%d/%m/%Y",
                "01/02/2006" => "%m/%d/%Y",
                _ => "%d-%m-%Y",
            };
            let d = chrono::NaiveDate::parse_from_str(text, fmt).map_err(|_| INVALID)?;
            if d.format(fmt).to_string() != text {
                return Err(INVALID);
            }
            format!("{d} 00:00:00")
        }
        "20060102" | "20060102150405" if text.len() == layout.len() && digits(text) => {
            let time = if text.len() == 14 {
                &text[8..]
            } else {
                "000000"
            };
            format!(
                "{}-{}-{} {}:{}:{}",
                &text[..4],
                &text[4..6],
                &text[6..8],
                &time[..2],
                &time[2..4],
                &time[4..]
            )
        }
        _ => return Err(INVALID),
    };
    let (stamp, roundtrip): (Option<i64>, Option<String>) = db
        .prepare_cached("SELECT unixepoch(?1,'utc'), datetime(?1,'utc','localtime')")?
        .query_row([&canonical], |row| Ok((row.get(0)?, row.get(1)?)))?;
    if roundtrip.as_ref() != Some(&canonical) {
        return Err(INVALID);
    }
    stamp.ok_or(INVALID)
}

pub(super) fn shift(stamp: i64, duration: &str) -> Result<i64> {
    if matches!(duration, "0" | "+0" | "-0") {
        return Ok(stamp);
    }
    // Parse in nanoseconds and accept only exact whole-second shifts.
    // Reject a subsecond result rather than silently rounding across midnight.
    let mut tail = duration.strip_prefix(['-', '+']).unwrap_or(duration);
    if tail.is_empty() {
        return Err(INVALID);
    }
    let mut nanos = 0_i64;
    while !tail.is_empty() {
        let pos = tail
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .ok_or(INVALID)?;
        let amount = &tail[..pos];
        let (integer, fraction) = amount.split_once('.').unwrap_or((amount, ""));
        if integer.is_empty() && fraction.is_empty() || fraction.len() > 9 {
            return Err(INVALID);
        }
        let (unit, factor) = [
            ("ms", 1_000_000_i64),
            ("us", 1000),
            ("µs", 1000),
            ("μs", 1000),
            ("ns", 1),
            ("s", 1_000_000_000),
            ("m", 60_000_000_000),
            ("h", 3_600_000_000_000),
        ]
        .into_iter()
        .find(|(u, _)| tail[pos..].starts_with(u))
        .ok_or(INVALID)?;
        let whole = if integer.is_empty() {
            0
        } else {
            integer.parse::<i64>().map_err(|_| INVALID)?
        };
        let frac = if fraction.is_empty() {
            0
        } else {
            fraction.parse::<i128>().map_err(|_| INVALID)?
        };
        let part = i128::from(factor) * frac / 10_i128.pow(fraction.len() as u32);
        nanos = whole
            .checked_mul(factor)
            .and_then(|n| n.checked_add(part as i64))
            .and_then(|n| n.checked_add(nanos))
            .ok_or(INVALID)?;
        tail = &tail[pos + unit.len()..];
    }
    if nanos % 1_000_000_000 != 0 {
        return Err(INVALID);
    }
    let delta = nanos / 1_000_000_000;
    stamp
        .checked_add(if duration.starts_with('-') {
            -delta
        } else {
            delta
        })
        .ok_or(INVALID)
}

pub(super) fn add_date(
    db: &Connection,
    stamp: i64,
    years: i64,
    months: i64,
    days: i64,
) -> Result<i64> {
    // Go AddDate normalizes overflowing month and day together. Resolve the
    // target month from its first day, then add the original day offset.
    let months = years
        .checked_mul(12)
        .and_then(|n| n.checked_add(months))
        .ok_or(INVALID)?;
    if months.unsigned_abs() > 120_000 || days.unsigned_abs() > 3_660_000 {
        return Err(INVALID);
    }
    db.prepare_cached(
        "SELECT unixepoch(strftime('%Y-%m-01 %H:%M:%S',?1,'unixepoch','localtime'),
         printf('%+d months',?2),printf('%+d days',?3+strftime('%d',?1,'unixepoch','localtime')-1),'utc')",
    )?.query_row([stamp,months,days],|row|row.get::<_,Option<i64>>(0))?.ok_or(INVALID)
}

pub(super) fn iso_date(db: &Connection, stamp: i64, day: &str) -> Result<i64> {
    let target = day.parse::<i64>().map_err(|_| INVALID)?;
    if !(1..=7).contains(&target) {
        return Err(INVALID);
    }
    db.prepare_cached(
        "SELECT unixepoch(?1,'unixepoch','localtime',
       printf('%+d days',?2-strftime('%u',?1,'unixepoch','localtime')),'utc')",
    )?
    .query_row([stamp, target], |row| row.get::<_, Option<i64>>(0))?
    .ok_or(INVALID)
}

pub(crate) struct Calendar {
    digits: String,
    offset: i64,
}
impl Calendar {
    pub fn at(db: &Connection, stamp: i64) -> Result<Self> {
        let (digits, offset): (Option<String>, Option<i64>) = db
            .prepare_cached(
                "SELECT strftime('%Y%m%d%H%M%S%w%G%V%j',?1,'unixepoch','localtime'),
            unixepoch(?1,'unixepoch','localtime')-?1",
            )?
            .query_row([stamp], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let digits = digits
            .filter(|d| d.len() == 24 && d.bytes().all(|b| b.is_ascii_digit()))
            .ok_or(INVALID)?;
        Ok(Self {
            digits,
            offset: offset.ok_or(INVALID)?,
        })
    }
    pub fn field(&self, kind: &str) -> Result<String> {
        let day = (self.digits.as_bytes()[14] - b'0') as usize;
        let text = match kind {
            "Weekday" => &self.digits[14..15],
            "WeekdayCN" => ["日", "一", "二", "三", "四", "五", "六"][day],
            "WeekdayCN2" => ["天", "一", "二", "三", "四", "五", "六"][day],
            "ISOYear" => &self.digits[15..19],
            "ISOWeek" => self.digits[19..21].trim_start_matches('0'),
            "ISOMonth" => self.digits[4..6].trim_start_matches('0'),
            _ => return Err(INVALID),
        };
        Ok(text.to_owned())
    }
    pub fn format(&self, mut layout: &str) -> Result<String> {
        if layout.len() > 4096 || layout.contains("MST") {
            return Err(INVALID);
        }
        let d = &self.digits;
        let hour = d[8..10].parse::<u8>().map_err(|_| INVALID)?;
        let h12 = format!("{:02}", (hour + 11) % 12 + 1);
        let day = WEEK[(d.as_bytes()[14] - b'0') as usize];
        let month = MONTH[d[4..6].parse::<usize>().map_err(|_| INVALID)? - 1];
        let secs = self.offset.abs();
        let zone = format!(
            "{}{:02}:{:02}",
            if self.offset < 0 { "-" } else { "+" },
            secs / 3600,
            secs / 60 % 60
        );
        let compact = zone.replace(':', "");
        let day_short = if &d[6..7] == "0" {
            format!(" {}", &d[7..8])
        } else {
            d[6..8].to_owned()
        };
        let padded_day = format!("{:>3}", d[21..24].trim_start_matches('0'));
        let tokens = [
            ("__2", padded_day.as_str()),
            ("January", month),
            ("Jan", &month[..3]),
            ("Monday", day),
            ("Mon", &day[..3]),
            ("2006", &d[..4]),
            ("06", &d[2..4]),
            ("002", &d[21..24]),
            ("01", &d[4..6]),
            ("02", &d[6..8]),
            ("_2", &day_short),
            ("15", &d[8..10]),
            ("03", h12.as_str()),
            ("04", &d[10..12]),
            ("05", &d[12..14]),
            ("PM", if hour < 12 { "AM" } else { "PM" }),
            ("pm", if hour < 12 { "am" } else { "pm" }),
            ("1", d[4..6].trim_start_matches('0')),
            ("2", d[6..8].trim_start_matches('0')),
            ("3", h12.trim_start_matches('0')),
            ("4", d[10..12].strip_prefix('0').unwrap_or(&d[10..12])),
            ("5", d[12..14].strip_prefix('0').unwrap_or(&d[12..14])),
            ("-07:00", zone.as_str()),
            ("-0700", compact.as_str()),
            ("-07", &zone[..3]),
            ("Z07:00", if secs == 0 { "Z" } else { zone.as_str() }),
            ("Z0700", if secs == 0 { "Z" } else { compact.as_str() }),
            ("Z07", if secs == 0 { "Z" } else { &zone[..3] }),
        ];
        let mut result = String::new();
        while !layout.is_empty() {
            if let Some(tail) = layout.strip_prefix(['.', ','])
                && let Some(c @ ('0' | '9')) = tail.chars().next()
                && !tail
                    .trim_start_matches(c)
                    .starts_with(|c: char| c.is_ascii_digit())
            {
                return Err(INVALID);
            }
            if let Some((token, value)) = tokens.iter().find(|(token, _)| {
                layout.starts_with(token)
                    && !(matches!(*token, "Mon" | "Jan")
                        && layout[token.len()..].starts_with(|c: char| c.is_ascii_lowercase()))
            }) {
                result.push_str(value);
                layout = &layout[token.len()..];
            } else {
                let c = layout.chars().next().ok_or(INVALID)?;
                if c.is_control() {
                    return Err(INVALID);
                }
                result.push(c);
                layout = &layout[c.len_utf8()..];
            }
        }
        Ok(result)
    }
}
