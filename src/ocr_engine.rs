//! Explicit, local OCR. No PATH lookup, shell, input filenames or temporary files.
use crate::{Error, Result};
use std::{
    borrow::Cow,
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const MAX_INPUT: usize = 2_000_000;
const MAX_OUTPUT: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(7);
static ENGINE: Mutex<()> = Mutex::new(());

#[cfg(target_os = "windows")]
const BINARIES: &[&str] = &[r"C:\Program Files\Tesseract-OCR\tesseract.exe"];
#[cfg(target_os = "macos")]
const BINARIES: &[&str] = &["/opt/homebrew/bin/tesseract", "/usr/local/bin/tesseract"];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const BINARIES: &[&str] = &["/usr/bin/tesseract", "/usr/local/bin/tesseract"];

fn bad_image() -> Error {
    Error::Invalid("仅支持完整的静态 PNG 或 JPEG 图片")
}

fn dimensions(w: u32, h: u32) -> Result<()> {
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || w * h > 12_000_000 {
        return Err(Error::Invalid(
            "图片尺寸超出限制，每边最多 8192 像素，总计最多 1200 万像素",
        ));
    }
    Ok(())
}

fn be32(data: &[u8]) -> Result<u32> {
    Ok(u32::from_be_bytes(
        data.try_into().map_err(|_| bad_image())?,
    ))
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(crate) fn png(data: &[u8]) -> Result<Vec<u8>> {
    let mut rest = data.strip_prefix(PNG).ok_or_else(bad_image)?;
    let mut clean = Vec::with_capacity(data.len());
    clean.extend_from_slice(PNG);
    let mut header = false;
    let mut pixels = false;
    while rest.len() >= 12 {
        let n = be32(&rest[..4])? as usize;
        if n > rest.len() - 12 {
            return Err(bad_image());
        }
        let chunk = &rest[..n + 12];
        rest = &rest[n + 12..];
        let payload = &chunk[8..8 + n];
        match &chunk[4..8] {
            b"IHDR" if !header && n == 13 => {
                dimensions(be32(&payload[..4])?, be32(&payload[4..8])?)?;
                if !matches!(
                    (payload[8], payload[9]),
                    (1 | 2 | 4 | 8 | 16, 0) | (8 | 16, 2 | 4 | 6) | (1 | 2 | 4 | 8, 3)
                ) || payload[10..12] != [0, 0]
                    || payload[12] > 1
                {
                    return Err(bad_image());
                }
                header = true;
            }
            _ if !header => return Err(bad_image()),
            b"IDAT" => pixels |= n > 0,
            b"IEND" if pixels && n == 0 && rest.is_empty() => {
                clean.extend_from_slice(chunk);
                return Ok(clean);
            }
            b"PLTE" if !pixels && (3..=768).contains(&n) && n.is_multiple_of(3) => {}
            b"tRNS" if !pixels && n <= 256 => {}
            b"acTL" | b"fcTL" | b"fdAT" => return Err(bad_image()),
            // Discard ancillary metadata, especially compressed text and ICC.
            name if name[0].is_ascii_lowercase() => continue,
            _ => return Err(bad_image()),
        }
        clean.extend_from_slice(chunk);
    }
    Err(bad_image())
}

// Accept a single 8-bit baseline/extended/progressive frame. Walk scans as
// well as headers so a later frame or a DNL marker cannot change dimensions.
pub(crate) fn jpeg(data: &[u8]) -> Result<()> {
    let mut rest = data.strip_prefix(&[0xff, 0xd8]).ok_or_else(bad_image)?;
    let mut frame = false;
    let mut scan = false;
    let mut pixels = false;
    let mut quantization = false;
    let mut huffman = false;
    while !rest.is_empty() {
        if scan {
            let i = rest.iter().position(|&b| b == 0xff).ok_or_else(bad_image)?;
            pixels |= i > 0;
            rest = &rest[i..];
        }
        if rest.first() != Some(&0xff) {
            return Err(bad_image());
        }
        while rest.first() == Some(&0xff) {
            rest = &rest[1..];
        }
        let (&marker, tail) = rest.split_first().ok_or_else(bad_image)?;
        rest = tail;
        match marker {
            0x00 | 0xd0..=0xd7 if scan => {
                pixels |= marker == 0;
                continue;
            }
            0xd9 if pixels && rest.is_empty() => return Ok(()),
            _ => {}
        }
        scan = false;
        let [hi, lo, ..] = rest else {
            return Err(bad_image());
        };
        let len = u16::from_be_bytes([*hi, *lo]) as usize;
        let body = rest.get(2..len).ok_or_else(bad_image)?;
        rest = &rest[len..];
        match marker {
            0xc0..=0xc2 if !frame && body.len() >= 6 && body[0] == 8 => {
                let components = body[5] as usize;
                if !matches!(components, 1 | 3 | 4) || body.len() != 6 + 3 * components {
                    return Err(bad_image());
                }
                dimensions(
                    u16::from_be_bytes([body[3], body[4]]) as u32,
                    u16::from_be_bytes([body[1], body[2]]) as u32,
                )?;
                frame = true;
            }
            0xdb if body.len() >= 65 => quantization = true,
            0xc4 if body.len() >= 18 => huffman = true,
            0xda if frame
                && quantization
                && huffman
                && matches!(body.first(), Some(1..=4))
                && body.len() == 4 + 2 * body[0] as usize =>
            {
                scan = true
            }
            0xdd if body.len() == 2 => {}
            0xe0..=0xef | 0xfe => {}
            _ => return Err(bad_image()),
        }
    }
    Err(bad_image())
}

// Tesseract's ProcessPagesInternal treats *unrecognized* input as a list
// of filenames. Require the exact Leptonica PNG/JPEG signatures up front.
// The native decoder validates CRCs and compressed pixel data after dispatch.
pub(crate) fn image(data: &[u8]) -> Result<Cow<'_, [u8]>> {
    if data.len() > MAX_INPUT {
        return Err(Error::Invalid("OCR 图片不得超过 2,000,000 字节"));
    }
    if data.starts_with(PNG) {
        return png(data).map(Cow::Owned);
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        jpeg(data)?;
        return Ok(Cow::Borrowed(data));
    }
    Err(bad_image())
}

fn valid_code(code: &str) -> bool {
    (2..=32).contains(&code.len())
        && !matches!(code, "osd" | "equ")
        && code.as_bytes()[0].is_ascii_lowercase()
        && code
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

fn requested(language: &str) -> Result<Vec<&str>> {
    let mut codes = Vec::new();
    for code in language.split('+') {
        if codes.len() == 3 || !valid_code(code) || codes.contains(&code) {
            return Err(Error::Invalid("请选择一至三种不重复的 OCR 语言"));
        }
        codes.push(code);
    }
    Ok(codes)
}

fn unavailable() -> Error {
    Error::Invalid("未找到可用的 Tesseract 5，请检查安装及语言包")
}
fn failed() -> Error {
    Error::Invalid("Tesseract 运行失败，请检查图片和语言包")
}

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        // try_wait reaps a finished child. On all other exits, including
        // errors spawning a pipe thread, kill and reap before joining it.
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn run(args: &[&str], input: &[u8], timeout: Duration, limit: usize) -> Result<String> {
    let binary = BINARIES
        .iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .ok_or_else(unavailable)?;
    let start = Instant::now();
    thread::scope(|scope| {
        let mut worker = Worker(
            Command::new(binary)
                .current_dir(binary.parent().ok_or_else(unavailable)?)
                .env_clear()
                .env("OMP_THREAD_LIMIT", "1")
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| unavailable())?,
        );
        let mut stdin = worker.0.stdin.take().ok_or_else(failed)?;
        let stdout = worker.0.stdout.take().ok_or_else(failed)?;
        // Neither pipe may block the watchdog, including large input sent
        // before the engine finishes initializing its language models.
        let writer = thread::Builder::new().spawn_scoped(scope, move || stdin.write_all(input))?;
        let reader = thread::Builder::new().spawn_scoped(scope, move || {
            let mut output = Vec::new();
            stdout.take(limit as u64 + 1).read_to_end(&mut output)?;
            Ok::<_, std::io::Error>(output)
        })?;
        let status = loop {
            if start.elapsed() >= timeout {
                return Err(Error::Invalid("Tesseract 识别超时"));
            }
            if let Some(status) = worker.0.try_wait()? {
                break status;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let output = reader.join().map_err(|_| failed())??;
        if output.len() > limit {
            return Err(Error::Invalid("Tesseract 输出过长"));
        }
        if writer.join().map_err(|_| failed())?.is_err() || !status.success() || output.contains(&0)
        {
            return Err(failed());
        }
        String::from_utf8(output).map_err(|_| failed())
    })
}

fn installed() -> Result<Vec<String>> {
    let timeout = Duration::from_secs(2);
    if !run(&["--version"], &[], timeout, 8192)?.starts_with("tesseract 5.") {
        return Err(unavailable());
    }
    let listing = run(&["--list-langs"], &[], timeout, 32 * 1024)?;
    let mut langs: Vec<_> = listing
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|lang| valid_code(lang))
        .map(str::to_owned)
        .collect();
    langs.sort_unstable();
    langs.dedup();
    if langs.is_empty() {
        return Err(unavailable());
    }
    Ok(langs)
}

fn acquire() -> Result<std::sync::MutexGuard<'static, ()>> {
    ENGINE
        .try_lock()
        .map_err(|_| Error::Invalid("OCR 正在运行，请稍后重试"))
}

pub fn languages() -> Result<Vec<String>> {
    let _guard = acquire()?;
    installed()
}

pub fn recognize(data: &[u8], language: &str) -> Result<String> {
    let _guard = acquire()?;
    let codes = requested(language)?;
    let data = image(data)?;
    let available = installed()?;
    if codes
        .iter()
        .any(|code| !available.iter().any(|lang| lang == code))
    {
        return Err(Error::Invalid("未安装所选 OCR 语言包"));
    }
    let text = run(
        &["stdin", "stdout", "-l", language, "-c", "stream_filelist=0"],
        &data,
        TIMEOUT,
        MAX_OUTPUT,
    )?;
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Invalid("图片中未识别到文字"));
    }
    Ok(text.replace("\r\n", "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    // One white pixel, generated without external files or metadata.
    const PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAMAAAAoyzS7AAAAA1BMVEX///+nxBvIAAAACklEQVQI12NgAAAAAgAB4iG8MwAAAABJRU5ErkJggg==";
    const PIXEL_JPG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";

    #[test]
    fn only_complete_single_images_reach_the_engine() {
        for fixture in [PIXEL_PNG, PIXEL_JPG] {
            let mut data = STANDARD.decode(fixture).unwrap();
            assert_eq!(image(&data).unwrap().as_ref(), data);
            for n in 0..data.len() {
                assert!(image(&data[..n]).is_err());
            }
            data.extend_from_slice(b"\nother.png\n");
            assert!(image(&data).is_err());
        }
        for prefix in [b"".as_slice(), PNG, &[0xff, 0xd8, 0xff], b"GIF89a", b"P6\n"] {
            assert!(image(&[prefix, b"file.png\nanother.jpeg\n"].concat()).is_err());
        }
        assert!(image(&vec![0; MAX_INPUT + 1]).is_err());
    }

    #[test]
    fn bounds_dimensions_and_strips_compressed_metadata() {
        let mut png = STANDARD.decode(PIXEL_PNG).unwrap();
        let original = png.clone();
        png.splice(33..33, b"\x00\x00\x00\x04zTXtabcd0000".iter().copied());
        assert_eq!(image(&png).unwrap().as_ref(), original);
        png[37..41].copy_from_slice(b"acTL");
        assert!(image(&png).is_err());
        for width in [0, 8193, u32::MAX] {
            let mut data = original.clone();
            data[16..20].copy_from_slice(&width.to_be_bytes());
            assert!(image(&data).is_err());
        }
        let mut jpg = STANDARD.decode(PIXEL_JPG).unwrap();
        let frame = jpg.windows(2).position(|s| s == [0xff, 0xc0]).unwrap();
        jpg[frame + 5..frame + 9].copy_from_slice(&[0x10, 0, 0x10, 0]);
        assert!(image(&jpg).is_err());
        jpg[frame + 5..frame + 9].copy_from_slice(&[0, 1, 0, 1]);
        jpg.splice(jpg.len() - 2..jpg.len() - 2, [0xff, 0xdc, 0, 4, 0xff, 0xff]);
        assert!(image(&jpg).is_err());
    }

    #[test]
    fn language_codes_are_bounded_and_cannot_supply_options_or_paths() {
        assert_eq!(
            requested("chi_sim+eng+jpn").unwrap(),
            ["chi_sim", "eng", "jpn"]
        );
        for bad in [
            "",
            "eng+",
            "eng++jpn",
            "osd",
            "equ",
            "eng+eng",
            "eng+fra+deu+ita",
            "--help",
            "../eng",
            "script/Latin",
            "eng;id",
            "eng\0",
            "eng x",
            "中文",
        ] {
            assert!(requested(bad).is_err());
        }
        assert!(requested(&"a".repeat(33)).is_err());
    }

    #[test]
    #[ignore = "requires Tesseract 5, eng and an OBOBSANG 90731 test image"]
    fn tesseract_english_stdin_timeout_and_output_limit() {
        let data = include_bytes!("../tests/fixtures/ocr-eng.png");
        {
            let _guard = acquire().unwrap();
            assert!(languages().is_err());
            assert!(recognize(data, "eng").is_err());
            let start = Instant::now();
            let timeout = run(
                &["stdin", "stdout", "-l", "eng"],
                &vec![0; MAX_INPUT],
                Duration::ZERO,
                MAX_OUTPUT,
            );
            assert!(matches!(timeout, Err(Error::Invalid("Tesseract 识别超时"))));
            assert!(start.elapsed() < Duration::from_secs(2));
            assert!(matches!(
                run(&["--version"], &[], TIMEOUT, 1),
                Err(Error::Invalid("Tesseract 输出过长"))
            ));
        }
        let langs = languages().unwrap();
        assert!(langs.iter().any(|code| code == "eng"));
        assert!(!langs.iter().any(|code| code == "osd"));
        assert!(recognize(data, "eng+missing_language").is_err());
        assert_eq!(recognize(data, "eng").unwrap(), "OBOBSANG 90731");
    }
}
