// Native anno.ts keeps mode (how selected) separate from type (how drawn).
// Changes are patches to raw JSON so unknown fields and untouched coordinates
// survive even when their numeric precision exceeds f64.
use super::{Entries, Input, Native, Operation, Rect, bad, palette, render};
use crate::{Error, Result, siyuan};
use serde::{Deserialize, Serialize};
use serde_json::{
    json,
    value::{RawValue, to_raw_value},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub page: u32,
    pub rects: Vec<Rect>,
}

fn raw<T: Serialize>(v: T) -> Result<Box<RawValue>> {
    to_raw_value(&v).map_err(|_| bad())
}
fn color(n: u8) -> Result<String> {
    if !(1..=7).contains(&n) {
        return Err(Error::Invalid("请选择思源的七种批注颜色之一"));
    }
    Ok(palette(n))
}
fn label(text: &str) -> Result<String> {
    let t = text.trim();
    if t.is_empty() || t.len() > 8192 || t.chars().any(|c| c.is_control() && !c.is_whitespace()) {
        return Err(Error::Invalid("请填写有效的批注摘录（最多 8192 字节）"));
    }
    Ok(t.to_owned())
}
fn style(border: bool) -> &'static str {
    if border { "border" } else { "text" }
}

impl Selection {
    fn positions(self, pdf: &[u8]) -> Result<Vec<Rect>> {
        let geometry = render::info(pdf, self.page)?;
        self.rects.into_iter().map(|r| geometry.pdf(r)).collect()
    }
}
impl Input {
    pub(super) fn mark(
        &self,
        pages: Vec<Selection>,
        text: String,
        area: bool,
        border: bool,
        tint: u8,
        note: Option<String>,
    ) -> Result<Operation> {
        let content = label(&text)?;
        let color = color(tint)?;
        if !(1..=2).contains(&pages.len())
            || pages
                .windows(2)
                .any(|p| p[0].page.checked_add(1) != Some(p[1].page))
            || pages
                .iter()
                .any(|p| p.page == 0 || p.rects.is_empty() || (area && p.rects.len() != 1))
            || pages.iter().map(|p| p.rects.len()).sum::<usize>() > 512
        {
            return Err(Error::Invalid(
                "请在一页或相邻两页选择不超过 512 个词，框选每页限一个矩形",
            ));
        }
        let mut native = vec![];
        for p in pages {
            let index = p.page - 1;
            let positions = p.positions(&self.bytes)?;
            native.push(json!({"index":index,"positions":positions}));
        }
        let value = json!({"pages":native,"content":siyuan::encode_mark(&content),
            "color":color,"ids":null,"type":style(border),"mode":if area{"rect"}else{"text"}});
        Ok(Operation::Add {
            data: raw(value)?,
            content,
            note,
        })
    }
}
impl Native {
    // Older rectangular annotation labels also identify generated thumbnails.
    // Keep that label intact so that existing image references stay valid.
    pub(super) fn thumbnail(&self) -> bool {
        if self.mode == "text" {
            return false;
        }
        let Some((prefix, id)) = self.content.rsplit_once('-') else {
            return false;
        };
        let Some((prefix, date)) = prefix.rsplit_once('-') else {
            return false;
        };
        id.len() == 7
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && date.len() == 14
            && date.bytes().all(|b| b.is_ascii_digit())
            && prefix.rsplit_once("-P").is_some_and(|(_, page)| {
                !page.is_empty() && page.bytes().all(|b| b.is_ascii_digit())
            })
    }
    pub(super) fn area(&self) -> bool {
        self.mode == "rect"
            || (self.mode.is_empty()
                && self.thumbnail()
                && self.pages.iter().all(|p| p.positions.len() == 1))
    }
    pub(super) fn editable(&self) -> bool {
        matches!(self.mode.as_str(), "" | "text" | "rect")
            && matches!(self.kind.as_str(), "" | "text" | "border")
    }
    pub(super) fn update(
        &self,
        original: &RawValue,
        pdf: &[u8],
        text: Option<String>,
        tint: Option<u8>,
        border: Option<bool>,
        region: Option<Selection>,
    ) -> Result<(Box<RawValue>, String)> {
        if !self.editable() {
            return Err(Error::Invalid("暂不支持修改该批注类型"));
        }
        if text.is_none() && tint.is_none() && border.is_none() && region.is_none() {
            return Err(Error::Invalid("没有要保存的修改"));
        }
        let mut map: Entries = serde_json::from_str(original.get()).map_err(|_| bad())?;
        let content = if let Some(t) = text {
            if self.thumbnail() {
                return Err(Error::Invalid("旧版区域批注的图片标识不可修改"));
            }
            let content = label(&t)?;
            map.insert("content".into(), raw(siyuan::encode_mark(&content))?);
            content
        } else {
            siyuan::decode_entities(&self.content)
        };
        if let Some(n) = tint {
            map.insert("color".into(), raw(color(n)?)?);
        }
        if let Some(v) = border {
            map.insert("type".into(), raw(style(v))?);
        }
        if let Some(r) = region {
            let mut indices = self
                .pages
                .iter()
                .enumerate()
                .filter(|(_, p)| p.index + 1 == r.page);
            let Some((i, p)) = indices.next() else {
                return Err(bad());
            };
            if !self.area()
                || indices.next().is_some()
                || p.positions.len() != 1
                || r.rects.len() != 1
            {
                return Err(Error::Invalid("只可重画已有的单矩形区域"));
            }
            let mut pages: Vec<Box<RawValue>> =
                serde_json::from_str(map.get("pages").ok_or_else(bad)?.get()).map_err(|_| bad())?;
            let mut page: Entries = serde_json::from_str(pages[i].get()).map_err(|_| bad())?;
            page.insert("positions".into(), raw(r.positions(pdf)?)?);
            pages[i] = raw(page)?;
            map.insert("pages".into(), raw(pages)?);
        }
        Ok((raw(map)?, content))
    }
}
