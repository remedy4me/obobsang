// Small, fully local, generated fixture. CropBox differs from MediaBox and
// the second page has a clockwise quarter turn.
pub fn fixture() -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    let mut object = |body: String| {
        offsets.push(bytes.len());
        bytes.extend(format!("{} 0 obj\n{body}\nendobj\n", offsets.len()).bytes());
    };
    object("<< /Type /Catalog /Pages 2 0 R >>".into());
    object("<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>".into());
    object("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    for (content, rotation, text) in [(5, 0, "Rust book"), (7, 90, "Rotated page")] {
        object(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 360 440] /CropBox [30 40 330 400] /Rotate {rotation} /Resources << /Font << /F1 3 0 R >> >> /Contents {content} 0 R >>"
        ));
        let stream = format!("BT /F1 18 Tf 60 310 Td ({text}) Tj ET\n");
        object(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    let start = bytes.len();
    bytes.extend(b"xref\n0 8\n0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    bytes
        .extend(format!("trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").bytes());
    bytes
}
