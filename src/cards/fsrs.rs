// Rust adaptation of go-fsrs/v3 v3.3.1, parameters.go and scheduler_basic.go.
// SiYuan sets EnableShortTerm=true and EnableFuzz=false for normal reviews.
//
// MIT License
// Copyright (c) 2022 open-spaced-repetition
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) const VERSION: &str = "go-fsrs-v3.3.1-fsrs6";
const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;
const AGAIN: usize = 1;
const HARD: usize = 2;
const GOOD: usize = 3;
const EASY: usize = 4;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preset {
    weights: [f64; 19],
    request_retention: f64,
    maximum_interval: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Before {
    state: String,
    #[serde(default)]
    last_review: i64,
    difficulty: f64,
    stability: f64,
    reps: u64,
    lapses: u64,
}

fn bad() -> Error {
    Error::Invalid("不支持的 FSRS 参数或卡片状态")
}

pub(super) fn schedule(
    before: &Value,
    preset: &Value,
    rating: &str,
    now: i64,
    revision: &str,
) -> Result<Value> {
    let grade = match rating {
        "again" => AGAIN,
        "hard" => HARD,
        "good" => GOOD,
        "easy" => EASY,
        _ => return Err(Error::Invalid("未知的复习评分")),
    };
    if preset["schedulerVersion"] != VERSION {
        return Err(bad());
    }
    let params: Preset = serde_json::from_value(preset.clone()).map_err(|_| bad())?;
    let old: Before = serde_json::from_value(before.clone()).map_err(|_| bad())?;
    if old.last_review < 0
        || old.last_review > now
        || old.difficulty < 0.0
        || old.stability < 0.0
        || params.request_retention <= 0.0
        || params.request_retention > 1.0
        || params.maximum_interval < 1
    {
        return Err(bad());
    }
    let elapsed = if old.state == "new" || old.last_review == 0 {
        0
    } else {
        (now - old.last_review) / DAY
    };
    let w = params.weights;
    let factor = 0.9_f64.powf(-2.0) - 1.0;
    let interval = |s: f64| -> i64 {
        (s / factor * (params.request_retention.powf(-2.0) - 1.0))
            .round()
            .clamp(1.0, params.maximum_interval as f64) as i64
    };
    let initial = |grade: usize| (w[4] - (w[5] * (grade - 1) as f64).exp() + 1.0).clamp(1.0, 10.0);
    let d = old.difficulty;
    let s = old.stability;
    let delta = -w[6] * (grade as f64 - 3.0);
    let difficulty = if old.state == "new" {
        initial(grade)
    } else {
        (w[7] * initial(EASY) + (1.0 - w[7]) * (d + (10.0 - d) * delta / 9.0)).clamp(1.0, 10.0)
    };
    let mut lapses = old.lapses;
    let (state, stability, days, minutes) = match old.state.as_str() {
        "new" => {
            let stability = w[grade - 1].max(0.1);
            if grade == EASY {
                ("review", stability, interval(stability), 0)
            } else {
                ("learning", stability, 0, [0, 1, 5, 10][grade])
            }
        }
        "learning" | "relearning" => {
            let short = |grade: usize| s * (w[17] * (grade as f64 - 3.0 + w[18])).exp();
            let stability = short(grade);
            if grade <= HARD {
                (
                    old.state.as_str(),
                    stability,
                    0,
                    if grade == AGAIN { 5 } else { 10 },
                )
            } else {
                let good = interval(short(GOOD));
                let days = if grade == EASY {
                    interval(stability).max(good.saturating_add(1))
                } else {
                    good
                };
                ("review", stability, days, 0)
            }
        }
        "review" => {
            if s <= 0.0 || d <= 0.0 {
                return Err(bad());
            }
            let r = (1.0 + factor * elapsed as f64 / s).powf(-0.5);
            if grade == AGAIN {
                lapses = lapses.checked_add(1).ok_or_else(bad)?;
                let forget = w[11]
                    * d.powf(-w[12])
                    * ((s + 1.0).powf(w[13]) - 1.0)
                    * ((1.0 - r) * w[14]).exp();
                ("relearning", (s / (w[17] * w[18]).exp()).min(forget), 0, 5)
            } else {
                let gain =
                    w[8].exp() * (11.0 - d) * s.powf(-w[9]) * (((1.0 - r) * w[10]).exp() - 1.0);
                let hard = s * (1.0 + gain * w[15]);
                let good = s * (1.0 + gain);
                let easy = s * (1.0 + gain * w[16]);
                let h = interval(hard).min(interval(good));
                let g = interval(good).max(h.saturating_add(1));
                let e = interval(easy).max(g.saturating_add(1));
                (
                    "review",
                    [0.0, 0.0, hard, good, easy][grade],
                    [0, 0, h, g, e][grade],
                    0,
                )
            }
        }
        _ => return Err(bad()),
    };
    if !difficulty.is_finite() || !stability.is_finite() || stability < 0.0 {
        return Err(bad());
    }
    let due = days
        .checked_mul(DAY)
        .and_then(|n| n.checked_add(minutes * MINUTE))
        .and_then(|ms| now.checked_add(ms))
        .ok_or_else(bad)?;
    Ok(
        json!({"state":state,"due":due,"lastReview":now,"stability":stability,"difficulty":difficulty,
        "elapsedDays":elapsed,"scheduledDays":days,"reps":old.reps.checked_add(1).ok_or_else(bad)?,
        "lapses":lapses,"suspended":false,"stateRevisionID":revision}),
    )
}

#[test]
fn all_short_term_transitions_match_go_fsrs_3_3_1() {
    // Reference data from the original Go scheduler.Next with DefaultParam,
    // EnableShortTerm=true, EnableFuzz=false and the input values below.
    let (_, data) = super::bootstrap(1).unwrap();
    let segment: Value = serde_json::from_slice(&data).unwrap();
    let preset = &segment["batches"][0]["changes"][3]["revision"]["payload"];
    let now = 1_750_000_000_000_i64;
    #[rustfmt::skip]
    let vectors=[
        ("new","again","learning",1750000060000,0,0,0,7.1949,0.40255),
        ("new","hard","learning",1750000300000,0,0,0,6.488305268471453,1.18385),
        ("new","good","learning",1750000600000,0,0,0,5.282434422319005,3.173),
        ("new","easy","review",1751382400000,16,0,0,3.2245015893713678,15.69105),
        ("learning","again","learning",1750000300000,0,7,1,7.494549673711108,2.7456363125804257),
        ("learning","hard","learning",1750000600000,0,7,1,6.900155190511108,4.602330731607507),
        ("learning","good","review",1750691200000,8,7,1,6.305760707311109,7.714586256761726),
        ("learning","easy","review",1751123200000,13,7,1,5.711366224111109,12.931456816930995),
        ("review","again","relearning",1750000300000,0,7,2,7.494549673711108,1.5461326547100347),
        ("review","hard","review",1750777600000,9,7,1,6.900155190511108,8.512718900751493),
        ("review","good","review",1751641600000,19,7,1,6.305760707311109,18.580297627436245),
        ("review","easy","review",1753888000000,45,7,1,5.711366224111109,44.647269846508884),
        ("relearning","again","relearning",1750000300000,0,7,1,7.494549673711108,2.7456363125804257),
        ("relearning","hard","relearning",1750000600000,0,7,1,6.900155190511108,4.602330731607507),
        ("relearning","good","review",1750691200000,8,7,1,6.305760707311109,7.714586256761726),
        ("relearning","easy","review",1751123200000,13,7,1,5.711366224111109,12.931456816930995),

    ];
    for (state, grade, expected, due, days, elapsed, lapses, d, s) in vectors {
        let before = if state == "new" {
            json!({"state":state,"difficulty":0,"stability":0,"reps":0,"lapses":0})
        } else {
            json!({"state":state,"difficulty":6.32,"stability":5.48,"lastReview":now-173*3_600_000,"reps":4,"lapses":1})
        };
        let actual = schedule(&before, preset, grade, now, "next").unwrap();
        let due: i64 = due;
        assert_eq!(actual["state"], expected, "{state} {grade}");
        assert_eq!(actual["due"], due, "{state} {grade}");
        assert_eq!(actual["scheduledDays"], days);
        assert_eq!(actual["elapsedDays"], elapsed);
        assert_eq!(actual["lapses"], lapses);
        assert!((actual["difficulty"].as_f64().unwrap() - d).abs() < 1e-10);
        assert!((actual["stability"].as_f64().unwrap() - s).abs() < 1e-10);
    }
}
