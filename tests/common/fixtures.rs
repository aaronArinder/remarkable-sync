//! Builders for synthetic input files, shared by unit and integration tests.
#![allow(dead_code)]

pub const RM_MAGIC: &[u8; 43] = b"reMarkable .lines file, version=6          ";

pub const LINE_BLOCK: u8 = 0x05;

pub fn varuint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn tag(out: &mut Vec<u8>, index: u64, kind: u64) {
    out.extend(varuint(index << 4 | kind));
}

fn sub(out: &mut Vec<u8>, index: u64, body: &[u8]) {
    tag(out, index, 0xC);
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
}

/// A block with its length and header. `version` selects the point layout.
pub fn block(version: u8, kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend([0, 1, version, kind]);
    out.extend(body);
    out
}

/// The fields every line block starts with, before the optional value.
pub fn line_prefix() -> Vec<u8> {
    let mut out = Vec::new();
    for field in 1..=4 {
        tag(&mut out, field, 0xF);
        out.push(1);
        out.extend(varuint(300));
    }
    tag(&mut out, 5, 0x4);
    out.extend(0u32.to_le_bytes());
    out
}

/// A stroke block. Points are (x, y, width).
pub fn line(version: u8, tool: u32, color: u32, points: &[(f32, f32, f32)]) -> Vec<u8> {
    let mut raw = Vec::new();
    for &(x, y, width) in points {
        raw.extend(x.to_le_bytes());
        raw.extend(y.to_le_bytes());
        if version >= 2 {
            raw.extend(7u16.to_le_bytes()); // speed
            raw.extend(((width * 4.0) as u16).to_le_bytes());
            raw.extend([9, 9]); // direction, pressure
        } else {
            raw.extend(7f32.to_le_bytes()); // speed
            raw.extend(8f32.to_le_bytes()); // direction
            raw.extend(width.to_le_bytes());
            raw.extend(9f32.to_le_bytes()); // pressure
        }
    }
    let mut value = vec![3]; // item type
    tag(&mut value, 1, 0x4);
    value.extend(tool.to_le_bytes());
    tag(&mut value, 2, 0x4);
    value.extend(color.to_le_bytes());
    tag(&mut value, 3, 0x8);
    value.extend(1f64.to_le_bytes());
    tag(&mut value, 4, 0x4);
    value.extend(0f32.to_le_bytes());
    sub(&mut value, 5, &raw);

    let mut body = line_prefix();
    sub(&mut body, 6, &value);
    block(version, LINE_BLOCK, &body)
}

/// A line block left behind by erasing a stroke: no value.
pub fn erased_line() -> Vec<u8> {
    block(2, LINE_BLOCK, &line_prefix())
}

pub fn rm_file(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = RM_MAGIC.to_vec();
    for b in blocks {
        out.extend(b);
    }
    out
}

/// A file with one black pen stroke across the top of the page.
pub fn rm_with_ink() -> Vec<u8> {
    rm_file(&[line(2, 15, 0, &[(-100.0, 50.0, 4.0), (100.0, 50.0, 4.0)])])
}

/// A valid PDF with one page per colour, each `w` x `h` points and filled
/// with that RGB colour (components 0 or 1).
pub fn pdf(w: u32, h: u32, colors: &[(u8, u8, u8)]) -> Vec<u8> {
    let kids: Vec<String> = (0..colors.len()).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), colors.len()),
    ];
    for (i, (r, g, b)) in colors.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R >>",
            4 + i * 2
        ));
        let draw = format!("{r} {g} {b} rg 0 0 {w} {h} re f");
        objects.push(format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    ));
    out.into_bytes()
}
