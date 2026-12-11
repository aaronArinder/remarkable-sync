//! Draws strokes over the PDF page they were written on.
use crate::ink::Stroke;
use anyhow::{bail, Context, Result};
use std::{path::Path, process::Command};
use tiny_skia::*;

// reMarkable 2 screen, in pixels.
const W: u32 = 1404;
const H: u32 = 1872;

fn background(pdf: Option<(&Path, usize)>, scratch: &Path) -> Result<Pixmap> {
    let Some((pdf, index)) = pdf else {
        let mut blank = Pixmap::new(W, H).context("pixmap")?;
        blank.fill(Color::WHITE);
        return Ok(blank);
    };
    let n = (index + 1).to_string();
    let status = Command::new("pdftoppm")
        .args(["-png", "-singlefile", "-f", &n, "-l", &n])
        // Ink over a PDF is stored in 226 dpi units of the PDF page.
        .args(["-r", "226"])
        .arg(pdf)
        .arg(scratch)
        .status()
        .context("running pdftoppm (install poppler)")?;
    if !status.success() {
        bail!("pdftoppm failed on {}", pdf.display());
    }
    let png = scratch.with_extension("png");
    let rendered = Pixmap::load_png(&png)?;
    std::fs::remove_file(png)?;
    Ok(rendered)
}

pub fn page(strokes: &[Stroke], pdf: Option<(&Path, usize)>, out: &Path) -> Result<()> {
    let mut canvas = background(pdf, &out.with_file_name("background"))?;
    for stroke in strokes {
        // Tools 6 and 8 are erasers; 5 and 18 are highlighters.
        if matches!(stroke.tool, 6 | 8) {
            continue;
        }
        let highlight = matches!(stroke.tool, 5 | 18);
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        match (highlight, stroke.color) {
            (true, _) => paint.set_color_rgba8(255, 220, 0, 90),
            (_, 2) => paint.set_color_rgba8(255, 255, 255, 255),
            (_, 6) => paint.set_color_rgba8(0, 70, 200, 255),
            (_, 7) => paint.set_color_rgba8(200, 20, 20, 255),
            _ => paint.set_color_rgba8(20, 20, 20, 255),
        }
        let Some(&(x0, y0, _)) = stroke.points.first() else { continue };
        let mut path = PathBuilder::new();
        path.move_to(x0, y0);
        for &(x, y, _) in &stroke.points {
            path.line_to(x, y);
        }
        let mean = stroke.points.iter().map(|p| p.2).sum::<f32>() / stroke.points.len() as f32;
        let line = tiny_skia::Stroke {
            width: if highlight { 30.0 } else { mean.clamp(1.5, 12.0) },
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        if let Some(path) = path.finish() {
            let centred = Transform::from_translate(canvas.width() as f32 / 2.0, 0.0);
            canvas.stroke_path(&path, &paint, &line, centred, None);
        }
    }
    canvas.save_png(out)?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/render.rs"]
mod tests;
