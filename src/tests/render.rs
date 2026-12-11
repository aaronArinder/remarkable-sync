//! The tests with a PDF underneath need `pdftoppm`, so run them in `nix develop`.
use super::*;
use crate::fixtures::pdf;
use tempfile::TempDir;

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [20, 20, 20];

fn stroke(tool: u32, color: u32, width: f32, points: &[(f32, f32)]) -> Stroke {
    Stroke { tool, color, points: points.iter().map(|&(x, y)| (x, y, width)).collect() }
}

/// A horizontal stroke through the page centre column at `y`.
fn bar(tool: u32, color: u32, width: f32, y: f32) -> Stroke {
    stroke(tool, color, width, &[(-100.0, y), (100.0, y)])
}

fn draw(strokes: &[Stroke]) -> Pixmap {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("page.png");
    page(strokes, None, &out).unwrap();
    Pixmap::load_png(&out).unwrap()
}

fn rgb(image: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let p = image.pixel(x, y).unwrap();
    [p.red(), p.green(), p.blue()]
}

/// How many pixels down the centre column are not white.
fn thickness(image: &Pixmap) -> usize {
    (0..image.height()).filter(|&y| rgb(image, image.width() / 2, y) != WHITE).count()
}

#[test]
fn blank_page_is_white_and_screen_sized() {
    let image = draw(&[]);
    assert_eq!((image.width(), image.height()), (W, H));
    assert!(image.pixels().iter().all(|p| (p.red(), p.green(), p.blue()) == (255, 255, 255)));
}

#[test]
fn x_is_measured_from_the_centre_and_y_from_the_top() {
    let image = draw(&[stroke(15, 0, 8.0, &[(200.0, 300.0), (260.0, 300.0)])]);
    assert_eq!(rgb(&image, W / 2 + 230, 300), BLACK);
    assert_eq!(rgb(&image, 230, 300), WHITE);
    assert_eq!(rgb(&image, W / 2 - 230, 300), WHITE);
}

#[test]
fn pen_colours() {
    for (code, expected) in [(0, BLACK), (6, [0, 70, 200]), (7, [200, 20, 20]), (99, BLACK)] {
        let image = draw(&[bar(15, code, 8.0, 100.0)]);
        assert_eq!(rgb(&image, W / 2, 100), expected, "colour {code}");
    }
}

#[test]
fn white_ink_covers_earlier_ink() {
    let image = draw(&[bar(15, 0, 6.0, 100.0), bar(15, 2, 12.0, 100.0)]);
    assert_eq!(rgb(&image, W / 2, 100), WHITE);
}

#[test]
fn eraser_tools_draw_nothing() {
    for tool in [6, 8] {
        assert_eq!(thickness(&draw(&[bar(tool, 0, 8.0, 100.0)])), 0, "tool {tool}");
    }
}

#[test]
fn highlighters_are_wide_and_translucent_yellow_whatever_their_colour() {
    for tool in [5, 18] {
        let image = draw(&[bar(tool, 7, 2.0, 100.0)]);
        let [r, g, b] = rgb(&image, W / 2, 100);
        assert!(r == 255 && g > 220 && b > 100 && b < 220, "tool {tool}: {r},{g},{b}");
        assert!((29..=32).contains(&thickness(&image)), "tool {tool}");
    }
}

#[test]
fn pen_width_is_clamped() {
    let thin = thickness(&draw(&[bar(15, 0, 0.0, 100.0)]));
    let thick = thickness(&draw(&[bar(15, 0, 500.0, 100.0)]));
    assert!((1..=3).contains(&thin), "{thin}");
    assert!((11..=14).contains(&thick), "{thick}");
}

#[test]
fn pen_width_is_the_mean_of_its_points() {
    let varying = Stroke { tool: 15, color: 0, points: vec![(-100.0, 100.0, 2.0), (100.0, 100.0, 10.0)] };
    let width = thickness(&draw(&[varying]));
    assert!((5..=8).contains(&width), "{width}");
}

#[test]
fn empty_and_off_page_strokes_are_harmless() {
    let image = draw(&[
        stroke(15, 0, 4.0, &[]),
        stroke(15, 0, 4.0, &[(-9000.0, -9000.0), (-8000.0, -8000.0)]),
        bar(15, 0, 4.0, 100.0),
    ]);
    assert_eq!(rgb(&image, W / 2, 100), BLACK);
}

#[test]
fn draws_over_the_requested_pdf_page_at_226_dpi() {
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("doc.pdf");
    std::fs::write(&source, pdf(72, 144, &[(1, 0, 0), (0, 0, 1)])).unwrap();
    for (index, fill) in [(0, [255, 0, 0]), (1, [0, 0, 255])] {
        let out = dir.path().join("page.png");
        page(&[bar(15, 2, 8.0, 100.0)], Some((&source, index)), &out).unwrap();
        let image = Pixmap::load_png(&out).unwrap();
        assert_eq!((image.width(), image.height()), (226, 452));
        assert_eq!(rgb(&image, 113, 300), fill);
        assert_eq!(rgb(&image, 113, 100), WHITE);
    }
    assert!(!dir.path().join("background.png").exists(), "scratch file left behind");
}

#[test]
fn unreadable_pdf_is_an_error() {
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("doc.pdf");
    std::fs::write(&source, b"%PDF-1.4 and then nonsense").unwrap();
    let out = dir.path().join("page.png");
    let error = page(&[], Some((&source, 0)), &out).unwrap_err();
    assert!(format!("{error:#}").contains("pdftoppm"), "{error:#}");
    assert!(!out.exists());
}
