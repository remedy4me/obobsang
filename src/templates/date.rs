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

pub(super) fn parse(db: &Connection, layout: &str, text: &str) -> Result<i64> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let canonical = match layout {
        "2006-01-02" if text.len() == 10 => format!("{text} 00:00:00"),
        "2006-01-02 15:04:05" if text.len() == 19 => text.to_owned(),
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
    // Integer hours, minutes or seconds as in Go time.ParseDuration.
    let mut tail = duration.strip_prefix(['-', '+']).unwrap_or(duration);
    if tail.is_empty() {
        return Err(INVALID);
    }
    let mut delta = 0_i64;
    while !tail.is_empty() {
        let pos = tail.find(|c: char| !c.is_ascii_digit()).ok_or(INVALID)?;
        let n = tail[..pos].parse::<i64>().map_err(|_| INVALID)?;
        let unit = match tail.as_bytes()[pos] {
            b'h' => 3600,
            b'm' => 60,
            b's' => 1,
            _ => return Err(INVALID),
        };
        delta = n
            .checked_mul(unit)
            .and_then(|x| delta.checked_add(x))
            .ok_or(INVALID)?;
        tail = &tail[pos + 1..];
    }
    if delta > i64::MAX / 1_000_000_000 {
        return Err(INVALID);
    }
    stamp
        .checked_add(if duration.starts_with('-') {
            -delta
        } else {
            delta
        })
        .ok_or(INVALID)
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
        let tokens = [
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
            ("Z07:00", if secs == 0 { "Z" } else { zone.as_str() }),
            ("Z0700", if secs == 0 { "Z" } else { compact.as_str() }),
        ];
        let mut result = String::new();
        while !layout.is_empty() {
            if let Some((token, value)) = tokens.iter().find(|(token, _)| layout.starts_with(token))
            {
                result.push_str(value);
                layout = &layout[token.len()..];
            } else {
                let c = layout.chars().next().ok_or(INVALID)?;
                if c.is_ascii_alphanumeric() && c != 'T' || c.is_control() {
                    return Err(INVALID);
                }
                result.push(c);
                layout = &layout[c.len_utf8()..];
            }
        }
        Ok(result)
    }
}
