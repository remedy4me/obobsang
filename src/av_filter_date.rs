//! SiYuan compares local calendar periods, not fixed multiples of 24 hours.
//! Compile boundaries once per rule. All stored instants have millisecond
//! precision, so the last millisecond of each period is inclusive.
use super::{EMPTY, FILLED, INVALID, boolean, string};
use crate::{Error, Result};
use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, TimeZone};
use serde::Deserialize;
use serde_json::Value;

const RANGE: Error = Error::Invalid("日期超出范围，或本地日期边界不存在或有歧义");
const BETWEEN: &str = "Is between";

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Date {
    content: Option<i64>,
    is_not_empty: bool,
    content2: Option<i64>,
    has_end_date: bool,
    is_not_empty2: bool,
}

impl Date {
    fn read(v: &Value) -> Result<Self> {
        if v.is_null() {
            return Ok(Self::default());
        }
        if !v.is_object() {
            return Err(INVALID);
        }
        let date = Self::deserialize(v).map_err(|_| INVALID)?;
        boolean(v, "isNotTime")?;
        if (date.is_not_empty && date.content.is_none())
            || (date.is_not_empty2 && date.content2.is_none())
        {
            return Err(INVALID);
        }
        for stamp in [date.content, date.content2].into_iter().flatten() {
            // Avoid any platform-dependent conversion of out-of-range timestamps.
            if !crate::av::date::TIMESTAMP_RANGE.contains(&stamp) {
                return Err(RANGE);
            }
        }
        Ok(date)
    }

    fn endpoint(&self, end: bool) -> Option<i64> {
        if !self.is_not_empty {
            return None;
        }
        if end && self.has_end_date {
            self.content2.filter(|_| self.is_not_empty2)
        } else {
            self.content
        }
    }
}

fn day(stamp: i64) -> Result<NaiveDate> {
    Ok(DateTime::from_timestamp_millis(stamp)
        .ok_or(RANGE)?
        .with_timezone(&Local)
        .date_naive())
}

fn midnight(date: NaiveDate) -> Result<i64> {
    if !(1..=10000).contains(&date.year()) {
        return Err(RANGE);
    }
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).ok_or(RANGE)?)
        .single()
        .map(|t| t.timestamp_millis())
        .ok_or(RANGE)
}

#[derive(Clone, Copy, Debug)]
struct Span {
    start: i64,
    end: i64,
}

impl Span {
    fn days(first: NaiveDate, last: NaiveDate) -> Result<Self> {
        Ok(Self {
            start: midnight(first)?,
            end: midnight(last.succ_opt().ok_or(RANGE)?)? - 1,
        })
    }
    fn includes(self, time: i64) -> bool {
        (self.start..=self.end).contains(&time)
    }
}

#[derive(Deserialize)]
struct Relative {
    count: u32,
    unit: u8,
    direction: i8,
}

impl Relative {
    fn period(v: &Value, today: NaiveDate) -> Result<(Span, i8)> {
        if !v.is_object() {
            return Err(INVALID);
        }
        let Self {
            count,
            unit,
            direction,
        } = Self::deserialize(v).map_err(|_| INVALID)?;
        let base = match unit {
            0 => today,
            1 => today
                .checked_sub_days(Days::new(today.weekday().num_days_from_monday().into()))
                .ok_or(RANGE)?,
            2 => today.with_day(1).ok_or(RANGE)?,
            3 => today.with_ordinal(1).ok_or(RANGE)?,
            _ => return Err(INVALID),
        };
        let shift = |d: NaiveDate, n: u32, prior: bool| -> Result<NaiveDate> {
            let shifted = if unit <= 1 {
                let days = Days::new(u64::from(n) * if unit == 1 { 7 } else { 1 });
                if prior {
                    d.checked_sub_days(days)
                } else {
                    d.checked_add_days(days)
                }
            } else {
                let months =
                    Months::new(n.checked_mul(if unit == 3 { 12 } else { 1 }).ok_or(RANGE)?);
                if prior {
                    d.checked_sub_months(months)
                } else {
                    d.checked_add_months(months)
                }
            }
            .ok_or(RANGE)?;
            if !(1..=9999).contains(&shifted.year()) {
                return Err(RANGE);
            }
            Ok(shifted)
        };
        let span = match direction {
            // Go calcRelativeTimeRegion deliberately includes the very
            // first instant of the current period for a "before" rule.
            -1 => Span {
                start: midnight(shift(base, count, true)?)?,
                end: midnight(base)?,
            },
            0 | 1 => {
                let start = if direction == 0 {
                    base
                } else {
                    shift(base, count, false)?
                };
                Span {
                    start: midnight(start)?,
                    end: midnight(shift(start, 1, false)?)? - 1,
                }
            }
            _ => return Err(INVALID),
        };
        Ok((span, direction))
    }
}

enum Condition {
    Any,
    Empty(bool),
    Present,
    Compare(Span),
    Union(Span, Span),
}

fn relative(node: &Value, today: NaiveDate, between: bool) -> Result<Condition> {
    let (mut a, dir) = Relative::period(&node["relativeDate"], today)?;
    if !between {
        return Ok(Condition::Compare(a));
    }
    let (mut b, dir2) = if node["relativeDate2"].is_null() {
        (a, dir)
    } else {
        Relative::period(&node["relativeDate2"], today)?
    };
    if a.start > b.start {
        std::mem::swap(&mut a, &mut b);
    }
    // filterRelativeTime is not always a continuous range. A "this"
    // operand uses the union of the two periods; two past periods stop
    // at the earlier of the first end and the second start.
    if dir == 0 || dir2 == 0 {
        return Ok(Condition::Union(a, b));
    }
    let end = if dir == -1 && dir2 == -1 {
        a.end.min(b.start)
    } else {
        a.end.max(b.end)
    };
    Ok(Condition::Compare(Span {
        start: a.start,
        end,
    }))
}

pub(super) struct Predicate {
    end: bool,
    condition: Condition,
}

impl Predicate {
    pub(super) fn compile(node: &Value, op: &str, today: NaiveDate) -> Result<Self> {
        let end = match string(node, "dateEndpoint")? {
            "" | "start" => false,
            "end" => true,
            _ => return Err(INVALID),
        };
        let value = &node["value"];
        if !value.is_null() && value["type"] != "date" {
            return Err(INVALID);
        }
        let raw = &value["date"];
        let filter = Date::read(raw)?;
        let rel = !node["relativeDate"].is_null();
        if !node["relativeDate2"].is_null() && (!rel || op != BETWEEN) {
            return Err(INVALID);
        }
        let condition = if value.is_null() && !rel {
            Condition::Any
        } else if matches!(op, EMPTY | FILLED) {
            if rel {
                Relative::period(&node["relativeDate"], today)?;
            }
            Condition::Empty(op == EMPTY)
        } else if rel {
            relative(node, today, op == BETWEEN)?
        } else if raw.is_null() {
            Condition::Present
        } else if !filter.is_not_empty {
            Condition::Any
        } else {
            let a = filter.content.ok_or(INVALID)?;
            let b = filter.content2.unwrap_or_default();
            if op != BETWEEN {
                let d = day(a)?;
                Condition::Compare(Span::days(d, d)?)
            } else if a == 0 || b == 0 {
                // An unfinished interval passes every present endpoint.
                Condition::Present
            } else {
                Condition::Compare(Span::days(day(a.min(b))?, day(a.max(b))?)?)
            }
        };
        Ok(Self { end, condition })
    }

    pub(super) fn matches(&self, op: &str, v: &Value) -> Result<bool> {
        let date = Date::read(v)?;
        match self.condition {
            Condition::Any => return Ok(true),
            // The native empty test precedes endpoint selection.
            Condition::Empty(expected) => return Ok(date.is_not_empty != expected),
            _ => {}
        }
        let Some(time) = date.endpoint(self.end) else {
            return Ok(false);
        };
        Ok(match self.condition {
            Condition::Compare(span) => match op {
                "=" | BETWEEN => span.includes(time),
                "!=" => !span.includes(time),
                ">" => time > span.end,
                ">=" => time >= span.start,
                "<" => time < span.start,
                "<=" => time <= span.end,
                _ => return Err(INVALID),
            },
            Condition::Union(a, b) => a.includes(time) || b.includes(time),
            _ => true,
        })
    }
}

pub(super) fn default_for_row(node: &Value, key: &Value, now: i64) -> Result<Option<Value>> {
    let date = Date::read(&node["value"]["date"])?;
    let mut start = date.content.unwrap_or(now);
    let mut end = if date.is_not_empty2 {
        date.content2.ok_or(INVALID)?
    } else {
        start
    };
    if !node["relativeDate"].is_null() {
        let (span, _) = Relative::period(&node["relativeDate"], day(now)?)?;
        start = span.start;
        end = span.end;
        if !node["relativeDate2"].is_null() {
            let (other, _) = Relative::period(&node["relativeDate2"], day(now)?)?;
            start = start.min(other.start);
            end = end.max(other.end);
        }
    }
    let shift = |stamp, plus| -> Result<i64> {
        let local = DateTime::from_timestamp_millis(stamp)
            .ok_or(RANGE)?
            .with_timezone(&Local);
        let result = if plus {
            local.checked_add_days(Days::new(1))
        } else {
            local.checked_sub_days(Days::new(1))
        };
        Ok(result.ok_or(RANGE)?.timestamp_millis())
    };
    let content = match string(node, "operator")? {
        "=" | ">=" | "<=" => start,
        "!=" => return Ok(None),
        ">" => shift(end, true)?,
        "<" => shift(start, false)?,
        "Is between" => {
            if start.min(end) < now && now < start.max(end) {
                now
            } else {
                start.min(end)
            }
        }
        EMPTY => 0,
        FILLED => now,
        _ => return Err(INVALID),
    };
    if !crate::av::date::TIMESTAMP_RANGE.contains(&content) {
        return Err(RANGE);
    }
    Ok(Some(
        serde_json::json!({"content":content,"isNotEmpty":content!=0,"content2":0,"hasEndDate":false,
        "isNotEmpty2":false,"isNotTime":!boolean(&key["date"],"fillSpecificTime")?,"formattedContent":""}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn calendar(d: &str) -> NaiveDate {
        d.parse().unwrap()
    }
    fn start(d: &str) -> i64 {
        midnight(calendar(d)).unwrap()
    }
    fn cell(t: i64) -> Value {
        json!({"content":t,"isNotEmpty":true})
    }
    fn fixed(t: i64) -> Value {
        json!({"value":{"type":"date","date":cell(t)}})
    }
    fn relative_rule(count: u32, unit: u8, direction: i8) -> Value {
        json!({"count":count,"unit":unit,"direction":direction})
    }
    fn check(node: &Value, op: &str, cell: &Value) -> bool {
        Predicate::compile(node, op, calendar("2024-02-29"))
            .unwrap()
            .matches(op, cell)
            .unwrap()
    }

    #[test]
    fn fixed_days_compare_every_millisecond_including_both_dst_transitions() {
        // Tested in both UTC and America/New_York. In New York these
        // dates are 23 and 25 hours long respectively.
        for (date, next, hours) in [
            ("2026-03-08", "2026-03-09", 23),
            ("2026-11-01", "2026-11-02", 25),
        ] {
            let a = start(date);
            let b = start(next);
            if std::env::var("TZ").as_deref() == Ok("America/New_York") {
                assert_eq!(b - a, hours * 3_600_000);
            }
            let rule = fixed(a + 12_345);
            for (op, want) in [
                ("=", [false, true, true, false]),
                ("!=", [true, false, false, true]),
                ("<", [true, false, false, false]),
                ("<=", [true, true, true, false]),
                (">", [false, false, false, true]),
                (">=", [false, true, true, true]),
            ] {
                assert_eq!(
                    [a - 1, a, b - 1, b].map(|t| check(&rule, op, &cell(t))),
                    want,
                    "{op}"
                );
                assert!(!check(&rule, op, &Value::Null));
            }
        }
    }

    #[test]
    fn end_falls_back_only_if_disabled_and_empty_uses_start() {
        let a = start("2026-03-07");
        let b = start("2026-03-09");
        let mut rule = fixed(a);
        rule["dateEndpoint"] = json!("end");
        let mut value = cell(a);
        value["content2"] = json!(b);
        value["isNotEmpty2"] = json!(true);
        assert!(check(&rule, "=", &value));
        value["hasEndDate"] = json!(true);
        assert!(!check(&rule, "=", &value));
        assert!(check(&rule, ">", &value));
        value["isNotEmpty2"] = json!(false);
        assert!(!check(&rule, "!=", &value));
        assert!(!check(&rule, EMPTY, &value));
        assert!(check(&rule, FILLED, &value));
        assert!(check(&rule, EMPTY, &Value::Null));
        value["isNotEmpty"] = json!(false);
        value["isNotEmpty2"] = json!(true);
        assert!(!check(&rule, ">", &value));
        assert!(check(&rule, EMPTY, &value));
    }

    #[test]
    fn fixed_between_normalizes_reversed_days_and_handles_unconfigured_rules() {
        let a = start("2024-02-28");
        let b = start("2024-03-01");
        let mut rule = fixed(b + 123);
        rule["value"]["date"]["content2"] = json!(a + 999);
        let end = start("2024-03-02");
        for t in [a, start("2024-02-29"), end - 1] {
            assert!(check(&rule, BETWEEN, &cell(t)));
        }
        for t in [a - 1, end] {
            assert!(!check(&rule, BETWEEN, &cell(t)));
        }
        rule["value"]["date"]["content2"] = json!(0);
        assert!(check(&rule, BETWEEN, &cell(end)));
        assert!(!check(&rule, BETWEEN, &Value::Null));
        rule["value"]["date"]["isNotEmpty"] = json!(false);
        assert!(check(&rule, "=", &Value::Null));
        assert!(check(&json!({"value":null}), FILLED, &Value::Null));
        assert!(check(&fixed(0), "=", &cell(0)));
    }

    #[test]
    fn relative_days_weeks_months_and_years_use_local_calendar_boundaries() {
        for (unit, previous, first, next, after) in [
            (0, "2024-02-28", "2024-02-29", "2024-03-01", "2024-03-02"),
            (1, "2024-02-19", "2024-02-26", "2024-03-04", "2024-03-11"),
            (2, "2024-01-01", "2024-02-01", "2024-03-01", "2024-04-01"),
            (3, "2023-01-01", "2024-01-01", "2025-01-01", "2026-01-01"),
        ] {
            for (direction, a, b) in [
                (-1, start(previous), start(first)),
                (0, start(first), start(next) - 1),
                (1, start(next), start(after) - 1),
            ] {
                let rule =
                    json!({"relativeDate":relative_rule(1,unit,direction),"value":{"type":"date"}});
                assert_eq!(
                    [a - 1, a, b, b + 1].map(|t| check(&rule, "=", &cell(t))),
                    [false, true, true, false]
                );
                assert!(check(&rule, ">", &cell(b + 1)));
                assert!(!check(&rule, ">", &cell(b)));
                assert!(!check(&rule, "=", &Value::Null));
            }
        }
    }

    #[test]
    fn relative_between_respects_direction_pairs_and_reversed_bounds() {
        let dates = [
            "2024-02-26",
            "2024-02-27",
            "2024-02-28",
            "2024-02-29",
            "2024-03-01",
            "2024-03-02",
            "2024-03-03",
        ];
        for (first, last, expected) in [
            (-3, -1, "1100000"),
            (-1, -3, "1100000"),
            (-3, 0, "1111000"),
            (0, 3, "0001001"),
            (3, 0, "0001001"),
            (1, 3, "0000111"),
            (3, -1, "0011111"),
            (-1, 3, "0011111"),
        ] {
            let rel = |n: i32| relative_rule(n.unsigned_abs(), 0, n.signum() as i8);
            let rule = json!({"relativeDate":rel(first),"relativeDate2":rel(last)});
            let got: String = dates
                .iter()
                .map(|d| {
                    if check(&rule, BETWEEN, &cell(start(d) + 1)) {
                        '1'
                    } else {
                        '0'
                    }
                })
                .collect();
            assert_eq!(got, expected, "{first}..{last}");
        }
        let before = json!({"relativeDate":relative_rule(1,0,-1)});
        assert!(check(&before, BETWEEN, &cell(start("2024-02-28"))));
        assert!(!check(&before, BETWEEN, &cell(start("2024-02-28") + 1)));
    }

    #[test]
    fn invalid_date_rules_fail_even_when_no_row_matches() {
        let now = calendar("2026-01-01");
        assert!(Predicate::compile(&json!({"relativeDate":"bad"}), EMPTY, now).is_err());
        for node in [
            json!({"dateEndpoint":"invalid"}),
            json!({"value":{"type":"date","date":{"content":1.5,"isNotEmpty":true}}}),
            fixed(i64::MAX),
            fixed(i64::MIN),
            json!({"relativeDate2":relative_rule(1,1,1)}),
            json!({"relativeDate":relative_rule(1,4,1)}),
            json!({"relativeDate":relative_rule(1,3,-2)}),
            json!({"relativeDate":relative_rule(u32::MAX,3,1)}),
            json!({"relativeDate":relative_rule(u32::MAX,1,-1)}),
        ] {
            assert!(Predicate::compile(&node, BETWEEN, now).is_err(), "{node}");
        }
        let valid = Predicate::compile(&fixed(0), "=", now).unwrap();
        assert!(valid.matches("=", &cell(i64::MAX)).is_err());
    }
}
