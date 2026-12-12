// Sprig v3 converts each float's shortest decimal representation to a
// decimal, folds all arguments, and converts the final result back to f64.
// Keep this local and bounded: fail on overflow rather than silently switch
// to binary arithmetic partway through a bill.
use super::{Error, Result};
const RANGE: Error = Error::Invalid("公式十进制中间结果超出精度范围");

#[derive(Clone, Copy)]
pub(super) struct Decimal(i128, u32);
impl Decimal {
    pub(super) fn from_float(n: f64) -> Result<Self> {
        let text = n.to_string();
        let scale = text
            .split_once('.')
            .map_or(0, |(_, frac)| frac.len() as u32);
        if scale > 38 {
            return Err(RANGE);
        }
        let units = text.replace('.', "").parse().map_err(|_| RANGE)?;
        Ok(Self(units, scale))
    }
    pub(super) fn float(self) -> Result<f64> {
        format!("{}e-{}", self.0, self.1).parse().map_err(|_| RANGE)
    }
    fn scaled(self, scale: u32) -> Result<i128> {
        self.0
            .checked_mul(10i128.checked_pow(scale - self.1).ok_or(RANGE)?)
            .ok_or(RANGE)
    }
    pub(super) fn apply(self, op: &str, other: Self) -> Result<Self> {
        let scale = self.1.max(other.1);
        let mut next = match op {
            "mulf" => Self(self.0.checked_mul(other.0).ok_or(RANGE)?, self.1 + other.1),
            "addf" => Self(
                self.scaled(scale)?
                    .checked_add(other.scaled(scale)?)
                    .ok_or(RANGE)?,
                scale,
            ),
            "subf" => Self(
                self.scaled(scale)?
                    .checked_sub(other.scaled(scale)?)
                    .ok_or(RANGE)?,
                scale,
            ),
            "divf" => {
                if other.0 == 0 {
                    return Err(Error::Invalid("数据库模板不能除以零"));
                }
                // shopspring/decimal.Div rounds to 16 places, ties away from zero.
                let scale = self.1.max(other.1 + 16);
                let num = self.scaled(scale)?;
                let den = other.scaled(scale - 16)?;
                let mut q = num.checked_div(den).ok_or(RANGE)?;
                if (num % den).unsigned_abs() >= den.unsigned_abs().div_ceil(2) {
                    q = q.checked_add(num.signum() * den.signum()).ok_or(RANGE)?;
                }
                Self(q, 16)
            }
            _ => return Err(RANGE),
        };
        while next.1 > 0 && next.0 % 10 == 0 {
            next.0 /= 10;
            next.1 -= 1;
        }
        if next.1 > 38 {
            return Err(RANGE);
        }
        Ok(next)
    }
}
