//! SiYuan's decimalSum adds the shortest decimal strings before rounding
//! once to f64. Adding f64s directly loses small terms on cancellation.
use super::{BAD, Result};

// Finite binary64 values have at most 309 integer and 324 fractional places.
// Each bucket sums one decimal place; the render budget bounds the number of
// terms to two million. Carry once, then long-divide for Average and Median.
pub(super) fn mean(values: impl IntoIterator<Item = f64>, divisor: usize) -> Result<f64> {
    let mut digits = [0i64; 650];
    const UNITS: usize = 324;
    let (mut low, mut high) = (UNITS, UNITS);
    for value in values {
        if !value.is_finite() || divisor == 0 {
            return Err(BAD);
        }
        let s = value.abs().to_string();
        let mut pos = UNITS + s.find('.').unwrap_or(s.len());
        high = high.max(pos);
        let sign = if value < 0. { -1 } else { 1 };
        for digit in s.bytes().filter(u8::is_ascii_digit) {
            pos -= 1;
            digits[pos] += sign * i64::from(digit - b'0');
        }
        low = low.min(pos);
    }
    for i in low..high {
        digits[i + 1] += digits[i] / 10;
        digits[i] %= 10;
    }
    let Some(top) = digits[..=high].iter().rposition(|d| *d != 0) else {
        return Ok(0.);
    };
    let negative = digits[top] < 0;
    if negative {
        for d in &mut digits[low..=high] {
            *d = -*d;
        }
    }
    for i in low..high {
        if digits[i] < 0 {
            digits[i] += 10;
            digits[i + 1] -= 1;
        }
    }
    let mut out = if negative {
        String::from("-")
    } else {
        String::new()
    };
    let mut rem = 0;
    let divisor = divisor as i64;
    for i in (low..=high).rev() {
        if i + 1 == UNITS {
            out.push('.');
        }
        rem = rem * 10 + digits[i];
        out.push_str(&(rem / divisor).to_string());
        rem %= divisor;
    }
    if rem != 0 && low == UNITS {
        out.push('.');
    }
    // All binary64 rounding midpoints terminate within 1075 decimal
    // places. Extra places distinguish a nonzero remainder from a tie.
    for _ in UNITS - low..1100 {
        if rem == 0 {
            break;
        }
        rem *= 10;
        out.push(char::from(b'0' + (rem / divisor) as u8));
        rem %= divisor;
    }
    let value: f64 = out.parse().map_err(|_| BAD)?;
    value.is_finite().then_some(value).ok_or(BAD)
}

pub(super) fn percent(part: usize, count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    percentage(part as f64 / count as f64)
}

fn percentage(v: f64) -> String {
    let raw = format!("{:.2}", v * 100.);
    format!("{}%", raw.trim_end_matches('0').trim_end_matches('.'))
}

pub(super) fn display(value: f64, format: &str) -> Result<String> {
    if !value.is_finite() {
        return Err(BAD);
    }
    let (prefix, suffix) = match format {
        "" => return Ok(value.to_string()),
        "percent" if (value * 100.).is_finite() => return Ok(percentage(value)),
        "commas" => ("", ""),
        "USD" | "usDollar" => ("$", ""),
        "CNY" | "yuan" => ("CN¥", ""),
        "EUR" | "euro" => ("", "\u{a0}€"),
        "GBP" | "pound" => ("£", ""),
        "JPY" | "yen" => ("¥", ""),
        "RUB" | "ruble" => ("", "\u{a0}₽"),
        "INR" | "rupee" => ("₹", ""),
        "KRW" | "won" => ("₩", ""),
        "TRY" | "turkishLira" => ("₺", ""),
        "CAD" | "canadianDollar" => ("CA$", ""),
        "CHF" | "franc" => ("", "\u{a0}CHF"),
        "THB" => ("฿", ""),
        "AUD" => ("A$", ""),
        "HKD" => ("HK$", ""),
        "TWD" => ("NT$", ""),
        "MOP" => ("MOP$", ""),
        "SGD" => ("S$", ""),
        "NZD" => ("NZ$", ""),
        "ILS" => ("₪", ""),
        "SKK" => ("", "\u{a0}SKK"),
        _ => return Err(BAD),
    };
    let (sep, point) = match format {
        "EUR" | "euro" | "TRY" | "turkishLira" => ('.', ','),
        "RUB" | "ruble" | "SKK" => ('\u{a0}', ','),
        "CHF" | "franc" => ('\'', '.'),
        _ => (',', '.'),
    };
    let places = match format {
        "commas" => 6,
        "JPY" | "yen" | "KRW" | "won" => 0,
        _ => 2,
    };
    let raw = format!("{:.*}", places, value.abs());
    let (whole, frac) = raw.split_once('.').unwrap_or((&raw, ""));
    let mut out = String::new();
    if value < 0. {
        out.push('-');
    }
    out.push_str(prefix);
    for (i, c) in whole.chars().enumerate() {
        let n = whole.len() - i;
        if i > 0 && (n == 3 || n > 3 && (n - 3).is_multiple_of(if prefix == "₹" { 2 } else { 3 }))
        {
            out.push(sep);
        }
        out.push(c);
    }
    let frac = if format == "commas" {
        frac.trim_end_matches('0')
    } else {
        frac
    };
    if !frac.is_empty() {
        out.push(point);
        out.push_str(frac);
    }
    out.push_str(suffix);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimal_sum_rounds_once_and_handles_subnormals_and_cancellation() {
        assert_eq!(mean([0.1, 0.2], 1).unwrap(), 0.3);
        assert_eq!(mean([-0.1, -0.2], 2).unwrap(), -0.15);
        assert_eq!(mean([1e300, 0.1, -1e300], 1).unwrap(), 0.1);
        assert_eq!(mean([f64::MAX, f64::MAX], 2).unwrap(), f64::MAX);
        assert!(mean([f64::MAX, f64::MAX], 1).is_err());
        assert_eq!(mean([1., -1.9], 1).unwrap(), -0.9);
        assert_eq!(mean([1.9, -1.], 1).unwrap(), 0.9);
        assert_eq!(mean([f64::from_bits(1)], 1).unwrap().to_bits(), 1);
        assert_eq!(mean([1.], 3).unwrap(), 1. / 3.);
        assert_eq!(display(-1234.56, "CNY").unwrap(), "-CN¥1,234.56");
        assert_eq!(display(1234.5, "EUR").unwrap(), "1.234,50\u{a0}€");
        assert_eq!(display(1234.50, "commas").unwrap(), "1,234.5");
        assert_eq!(percent(1, 3), "33.33%");
    }
}
