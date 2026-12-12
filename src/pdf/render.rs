// Only fixed, non-interactive Poppler converters. The caller supplies an
// in-memory PDF, never a filename, URL, command, password or output path.
use super::Rect;
use crate::{Error, Result};
use base64::Engine;
use serde::Serialize;
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
fn invalid() -> Error {
    Error::Invalid("无法读取 PDF，请检查文件、页码或加密状态")
}

fn convert(pdf: &[u8], exe: &str, args: &[&str], limit: usize) -> Result<Vec<u8>> {
    static SLOT: Mutex<()> = Mutex::new(());
    let _exclusive = SLOT
        .lock()
        .map_err(|_| Error::Invalid("PDF 转换器不可用"))?;
    let started = Instant::now();
    thread::scope(|scope| {
        let mut worker = Worker(
            Command::new("/usr/bin/prlimit")
                .current_dir("/")
                .env_clear()
                .args([
                    "--as=536870912",
                    "--cpu=6",
                    "--core=0",
                    "--fsize=0",
                    "--nofile=64",
                    "--",
                    exe,
                ])
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| Error::Invalid("PDF 预览需要 Linux、prlimit 和 poppler-utils"))?,
        );
        let mut input = worker.0.stdin.take().ok_or_else(invalid)?;
        let output = worker.0.stdout.take().ok_or_else(invalid)?;
        let writer = thread::Builder::new().spawn_scoped(scope, move || input.write_all(pdf))?;
        let reader = thread::Builder::new().spawn_scoped(scope, move || {
            let mut bytes = Vec::new();
            output.take(limit as u64 + 1).read_to_end(&mut bytes)?;
            Ok::<_, std::io::Error>(bytes)
        })?;
        let exit = loop {
            if started.elapsed() >= Duration::from_secs(9) {
                return Err(Error::Invalid("PDF 读取超时"));
            }
            if let Some(status) = worker.0.try_wait()? {
                break status;
            }
            thread::sleep(Duration::from_millis(10));
        };
        if exit.code() == Some(127) {
            return Err(Error::Invalid("PDF 预览需要 poppler-utils"));
        }
        if !exit.success() {
            return Err(invalid());
        }
        let bytes = reader.join().map_err(|_| invalid())??;
        if bytes.len() > limit {
            return Err(Error::Invalid("PDF 页面输出过大"));
        }
        writer
            .join()
            .map_err(|_| invalid())?
            .map_err(|_| invalid())?;
        Ok(bytes)
    })
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub count: u32,
    crop: Rect,
    rotation: u16,
}
fn number(raw: &str) -> Result<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() <= 1e7)
        .ok_or_else(invalid)
}
pub(super) fn info(bytes: &[u8], page: u32) -> Result<Geometry> {
    if !(1..=100_000).contains(&page) {
        return Err(invalid());
    }
    let n = page.to_string();
    let data = convert(
        bytes,
        "/usr/bin/pdfinfo",
        &["-box", "-f", &n, "-l", &n, "-"],
        64 * 1024,
    )?;
    let mut count = None;
    let mut rotation = None;
    let mut crop = None;
    // Reject duplicate metadata (including any forged lines in PDF titles).
    for line in String::from_utf8_lossy(&data).lines() {
        let fields = line.split_ascii_whitespace().take(8).collect::<Vec<_>>();
        let duplicate = match fields.as_slice() {
            ["Pages:", c] => count
                .replace(c.parse::<u32>().map_err(|_| invalid())?)
                .is_some(),
            ["Page", p, "rot:", r] if *p == n => rotation
                .replace(r.parse::<u16>().map_err(|_| invalid())?)
                .is_some(),
            ["Page", p, "CropBox:", l, b, r, t] if *p == n => crop
                .replace([number(l)?, number(b)?, number(r)?, number(t)?])
                .is_some(),
            _ => false,
        };
        if duplicate {
            return Err(invalid());
        }
    }
    let crop = crop.ok_or_else(invalid)?;
    let [l, b, r, t] = crop;
    if !(1.0..=30_000.0).contains(&(r - l)) || !(1.0..=30_000.0).contains(&(t - b)) {
        return Err(invalid());
    }
    Ok(Geometry {
        crop,
        count: count
            .filter(|c| (page..=100_000).contains(c))
            .ok_or_else(invalid)?,
        rotation: rotation
            .filter(|r| matches!(r, 0 | 90 | 180 | 270))
            .ok_or_else(invalid)?,
    })
}

impl Geometry {
    // PDF.js serializes the viewport top-left and bottom-right in PDF points.
    // Crop origin and page rotation affect both text and area selections.
    fn point(self, x: f64, y: f64) -> (f64, f64) {
        let [l, b, r, t] = self.crop;
        let (u, v) = match self.rotation {
            90 => (y, x),
            180 => (1. - x, y),
            270 => (1. - y, 1. - x),
            _ => (x, 1. - y),
        };
        (l + u * (r - l), b + v * (t - b))
    }
    fn screen(self, x: f64, y: f64) -> (f64, f64) {
        let [l, b, r, t] = self.crop;
        let u = (x - l) / (r - l);
        let v = (y - b) / (t - b);
        match self.rotation {
            90 => (v, u),
            180 => (1. - u, v),
            270 => (1. - v, 1. - u),
            _ => (u, 1. - v),
        }
    }
    pub fn pdf(self, [l, t, r, b]: Rect) -> Result<Rect> {
        if !(0. <= l && l < r && r <= 1. && 0. <= t && t < b && b <= 1.) {
            return Err(Error::Invalid("批注位置超出页面"));
        }
        let (x, y) = self.point(l, t);
        let (a, c) = self.point(r, b);
        Ok([x, y, a, c])
    }
    pub fn visible(self, [x, y, a, c]: Rect) -> Option<Rect> {
        let (l, t) = self.screen(x, y);
        let (r, b) = self.screen(a, c);
        clipped([l.min(r), t.min(b), l.max(r), t.max(b)])
    }
    fn words(self, data: &str) -> Result<Vec<Word>> {
        let [l, b, r, t] = self.crop;
        let (w, h) = if matches!(self.rotation, 90 | 270) {
            (t - b, r - l)
        } else {
            (r - l, t - b)
        };
        let mut words = vec![];
        for line in data.lines().filter(|s| s.starts_with("5\t")) {
            let mut fields = line.splitn(12, '\t').skip(6);
            let x = number(fields.next().ok_or_else(invalid)?)?;
            let y = number(fields.next().ok_or_else(invalid)?)?;
            let width = number(fields.next().ok_or_else(invalid)?)?;
            let height = number(fields.next().ok_or_else(invalid)?)?;
            let text = fields.nth(1).ok_or_else(invalid)?;
            if text.is_empty() || text.len() > 4096 || text.chars().any(char::is_control) {
                continue;
            }
            if let Some(rect) = clipped([x / w, y / h, (x + width) / w, (y + height) / h]) {
                if words.len() >= 12_000 {
                    return Err(invalid());
                }
                words.push(Word {
                    text: text.into(),
                    rect,
                });
            }
        }
        Ok(words)
    }
}
fn clipped([l, t, r, b]: Rect) -> Option<Rect> {
    let rect = [l.max(0.), t.max(0.), r.min(1.), b.min(1.)];
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}
#[derive(Serialize)]
pub struct Word {
    pub rect: Rect,
    pub text: String,
}
#[derive(Serialize)]
pub struct Image {
    pub png: String,
    pub words: Vec<Word>,
    pub rotation: u16,
}
pub(super) fn image(bytes: &[u8], page: u32, geometry: Geometry) -> Result<Image> {
    let n = page.to_string();
    let png = convert(
        bytes,
        "/usr/bin/pdftoppm",
        &[
            "-cropbox",
            "-f",
            &n,
            "-l",
            &n,
            "-singlefile",
            "-scale-to",
            "1800",
            "-png",
            "-",
        ],
        12 * 1024 * 1024,
    )?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.len() < 24 {
        return Err(invalid());
    }
    for dimension in png[16..24].as_chunks::<4>().0 {
        if !(1..=1802).contains(&u32::from_be_bytes(*dimension)) {
            return Err(invalid());
        }
    }
    // Scans and restricted text layers should still allow area annotations.
    let words = convert(
        bytes,
        "/usr/bin/pdftotext",
        &[
            "-f", &n, "-l", &n, "-enc", "UTF-8", "-cropbox", "-tsv", "-", "-",
        ],
        2 * 1024 * 1024,
    )
    .and_then(|raw| geometry.words(std::str::from_utf8(&raw).map_err(|_| invalid())?))
    .unwrap_or_default();
    Ok(Image {
        png: base64::engine::general_purpose::STANDARD.encode(png),
        words,
        rotation: geometry.rotation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotation_roundtrip() {
        for rotation in [0, 90, 180, 270] {
            let geometry = Geometry {
                count: 2,
                crop: [-20., 31., 380., 631.],
                rotation,
            };
            let rect = [0.125, 0.25, 0.5, 0.75];
            assert_eq!(geometry.visible(geometry.pdf(rect).unwrap()), Some(rect));
        }
    }
}
