//! Reads pen strokes from reMarkable version 6 `.rm` files.
use anyhow::{bail, Context, Result};

pub struct Stroke {
    pub tool: u32,
    pub color: u32,
    /// (x, y, width). x is relative to the page centre, y to the page top.
    pub points: Vec<(f32, f32, f32)>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.0.len() {
            bail!("truncated .rm file");
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn varuint(&mut self) -> Result<u64> {
        let mut out = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            out |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(out);
            }
        }
        bail!("bad varuint")
    }
    fn tag(&mut self, index: u64, kind: u64) -> Result<()> {
        let got = self.varuint()?;
        if got != (index << 4 | kind) {
            bail!("unexpected tag {got:#x}, wanted field {index}");
        }
        Ok(())
    }
    fn id(&mut self, index: u64) -> Result<()> {
        self.tag(index, 0xF)?;
        self.u8()?;
        self.varuint()?;
        Ok(())
    }
    fn sub(&mut self, index: u64) -> Result<Reader<'a>> {
        self.tag(index, 0xC)?;
        let len = self.u32()? as usize;
        Ok(Reader(self.take(len)?))
    }
}

const LINE_BLOCK: u8 = 0x05;

pub fn parse(data: &[u8]) -> Result<Vec<Stroke>> {
    let mut file = Reader(data);
    if !file.take(43)?.starts_with(b"reMarkable .lines file, version=6") {
        bail!("not a version 6 .rm file");
    }
    let mut strokes = Vec::new();
    while !file.0.is_empty() {
        let len = file.u32()? as usize;
        let header = file.take(4)?;
        let (version, kind) = (header[2], header[3]);
        let mut block = Reader(file.take(len)?);
        if kind != LINE_BLOCK {
            continue;
        }
        for field in 1..=4 {
            block.id(field)?;
        }
        block.tag(5, 0x4)?;
        block.u32()?;
        // Erased strokes keep their block but carry no value.
        if block.0.is_empty() {
            continue;
        }
        let mut value = block.sub(6).context("line value")?;
        value.u8()?;
        value.tag(1, 0x4)?;
        let tool = value.u32()?;
        value.tag(2, 0x4)?;
        let color = value.u32()?;
        value.tag(3, 0x8)?;
        value.take(8)?;
        value.tag(4, 0x4)?;
        value.take(4)?;
        let mut raw = value.sub(5)?;
        let mut points = Vec::new();
        while !raw.0.is_empty() {
            let (x, y) = (raw.f32()?, raw.f32()?);
            let width = if version >= 2 {
                raw.u16()?;
                let w = f32::from(raw.u16()?) / 4.0;
                raw.take(2)?;
                w
            } else {
                raw.f32()?;
                raw.f32()?;
                let w = raw.f32()?;
                raw.f32()?;
                w
            };
            points.push((x, y, width));
        }
        strokes.push(Stroke { tool, color, points });
    }
    Ok(strokes)
}

#[cfg(test)]
#[path = "tests/ink.rs"]
mod tests;
