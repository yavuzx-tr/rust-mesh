//! The RustMesh logo (vector) plus the pixel sprites used for reactions and hidden extras.
//!
//! Everything is drawn from tiny text grids at runtime, so the app icon, window icon,
//! `.desktop` icons (PNG + SVG) and in-app art all come from one embedded source.

use image::{Rgba, RgbaImage};

/// Clawd, 12×8.
pub const CLAWD: &[&str] =
    &["..BBBBBBBB..", "..BEEBBEEB..", "..BEEBBEEB..", "BBBBBBBBBBBB", "BBBBBBBBBBBB", "..BBBBBBBB..", "..B.B..B.B..", "..B.B..B.B.."];

/// Clawd blinking.
pub const CLAWD_BLINK: &[&str] =
    &["..BBBBBBBB..", "..BBBBBBBB..", "..BEEBBEEB..", "BBBBBBBBBBBB", "BBBBBBBBBBBB", "..BBBBBBBB..", "..B.B..B.B..", "..B.B..B.B.."];

/// Clawd waving one arm.
pub const CLAWD_WAVE: &[&str] =
    &["..BBBBBBBB.B", "..BEEBBEEB.B", "..BEEBBEEBB.", "BBBBBBBBBBB.", "BBBBBBBBBB..", "..BBBBBBBB..", "..B.B..B.B..", "..B.B..B.B.."];

/// Clawd in a party hat (Konami code).
pub const CLAWD_PARTY: &[&str] = &[
    ".....Y......",
    "....PYP.....",
    "...PPLPP....",
    "..BBBBBBBB..",
    "..BEEBBEEB..",
    "..BEEBBEEB..",
    "BBBBBBBBBBBB",
    "BBBBBBBBBBBB",
    "..BBBBBBBB..",
    "..B.B..B.B..",
];

/// Clawd wearing sunglasses (About page outfit #2).
pub const CLAWD_COOL: &[&str] =
    &["..BBBBBBBB..", ".EEEEBBEEEE.", "..EEBBBBEE..", "BBBBBBBBBBBB", "BBBBBBBBBBBB", "..BBBBBBBB..", "..B.B..B.B..", "..B.B..B.B.."];

// Pixel emoji (8×8) used for reactions and the picker. Unicode stays the wire format;
// these sprites only replace the glyphs at render time, independent of system fonts.
pub const E_HEART: &[&str] = &[".RR..RR.", "RRRRRRRR", "RRRWRRRR", "RRRRRRRR", ".RRRRRR.", "..RRRR..", "...RR...", "........"];
pub const E_THUMBS: &[&str] = &["...YY...", "...YY...", "..YYY...", "YYYYYYY.", "YYYYYYK.", "YYYYYYY.", "YYYYYYK.", ".YYYYY.."];
pub const E_JOY: &[&str] = &["..YYYY..", ".YYYYYY.", "YKKYYKKY", "PYYYYYYP", "YKKKKKKY", "YYKRRKYY", ".YYKKYY.", "..YYYY.."];
pub const E_WOW: &[&str] = &["..YYYY..", ".YYYYYY.", "YYKYYKYY", "YYKYYKYY", "YYYYYYYY", "YYYKKYYY", ".YYKKYY.", "..YYYY.."];
pub const E_SAD: &[&str] = &["..YYYY..", ".YYYYYY.", "YKKYYKKY", "YYKYYKYY", "YPYYYYYY", "YPYKKYYY", ".YYKYKY.", "..YYYY.."];
pub const E_FIRE: &[&str] = &["...R....", "..RR..R.", "..RRR.R.", ".RRORRR.", ".ROOORR.", "RROYYORR", ".ROYYOR.", "..RRRR.."];
pub const E_PARTY: &[&str] = &["P..Y..V.", "..R...Y.", "V....P..", "...YY..R", "..YOY...", ".YOOY.P.", "YOOY....", "OYY....."];
pub const E_CHECK: &[&str] = &["GGGGGGGG", "GGGGGGWG", "GGGGGWWG", "GWGGWWGG", "GWWWWGGG", "GGWWGGGG", "GGGGGGGG", "GGGGGGGG"];
pub const E_CRAB: &[&str] = &["B......B", "BB....BB", ".B....B.", "..BBBB..", ".BEBBEB.", "BBBBBBBB", ".BBBBBB.", "B.B..B.B"];
pub const E_STAR: &[&str] = &["...YY...", "...YY...", "YYYYYYYY", ".YYYYYY.", "..YYYY..", ".YYYYYY.", ".YY..YY.", "YY....YY"];
pub const E_ZAP: &[&str] = &["....YYY.", "...YYY..", "..YYY...", ".YYYYYY.", "...YYY..", "..YYY...", ".YY.....", "Y......."];
pub const E_COFFEE: &[&str] = &["..W.W...", ".W.W....", "WWWWWW..", "WCCCCWWW", "WCCCCW.W", "WWWWWWWW", ".WWWWW..", "........"];

/// Pixel sprite for a known emoji.
pub fn emoji_art(e: &str) -> Option<&'static [&'static str]> {
    Some(match e.trim_end_matches('\u{fe0f}') {
        "❤" | "♥" => E_HEART,
        "👍" => E_THUMBS,
        "😂" => E_JOY,
        "😮" => E_WOW,
        "😢" => E_SAD,
        "🔥" => E_FIRE,
        "🎉" => E_PARTY,
        "✅" => E_CHECK,
        "🦀" => E_CRAB,
        "⭐" => E_STAR,
        "⚡" => E_ZAP,
        "☕" => E_COFFEE,
        _ => return None,
    })
}

fn color(ch: char) -> Option<[u8; 4]> {
    Some(match ch {
        'B' => [0xD9, 0x77, 0x57, 0xFF],
        'L' => [0xEE, 0x9B, 0x7C, 0xFF],
        'D' => [0xA8, 0x51, 0x36, 0xFF],
        'E' => [0x1A, 0x19, 0x18, 0xFF],
        'W' => [0xF5, 0xF4, 0xEE, 0xFF],
        'P' => [0x7F, 0xB2, 0xE5, 0xFF],
        'Y' => [0xF0, 0xB2, 0x32, 0xFF],
        'R' => [0xF2, 0x3F, 0x43, 0xFF],
        'O' => [0xF0, 0x83, 0x2E, 0xFF],
        'G' => [0x23, 0xA5, 0x5A, 0xFF],
        'K' => [0x3A, 0x26, 0x1C, 0xFF],
        'C' => [0x6F, 0x4B, 0x2E, 0xFF],
        'V' => [0xC9, 0x7F, 0xC2, 0xFF],
        _ => return None,
    })
}

/// Grid dimensions (width, height).
pub fn dims(art: &[&str]) -> (u32, u32) {
    (art.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u32, art.len() as u32)
}

/// Render pixel art at an integer scale onto a transparent canvas.
pub fn render(art: &[&str], scale: u32) -> RgbaImage {
    let (w, h) = dims(art);
    let mut img = RgbaImage::new(w * scale, h * scale);
    for (y, row) in art.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            if let Some(c) = color(ch) {
                for dy in 0..scale {
                    for dx in 0..scale {
                        img.put_pixel(x as u32 * scale + dx, y as u32 * scale + dy, Rgba(c));
                    }
                }
            }
        }
    }
    img
}

/// The RustMesh crab logo (vector, no background).
pub const LOGO_SVG: &str = include_str!("logo.svg");

/// Rasterize the logo to a square RGBA image (straight alpha).
pub fn app_icon(size: u32) -> RgbaImage {
    let tree = resvg::usvg::Tree::from_str(LOGO_SVG, &resvg::usvg::Options::default()).expect("embedded logo parses");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).expect("non-zero size");
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let mut img = RgbaImage::new(size, size);
    for (dst, src) in img.pixels_mut().zip(pixmap.pixels()) {
        let c = src.demultiply();
        *dst = Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    img
}

/// PNG bytes of the app icon.
pub fn app_icon_png(size: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    app_icon(size).write_to(&mut out, image::ImageFormat::Png).expect("png encode");
    out.into_inner()
}

/// Scalable SVG version of the app icon.
pub fn app_icon_svg() -> String {
    LOGO_SVG.to_string()
}

/// iced SVG handle of the logo (cached).
pub fn logo() -> iced::widget::svg::Handle {
    use std::sync::OnceLock;
    static H: OnceLock<iced::widget::svg::Handle> = OnceLock::new();
    H.get_or_init(|| iced::widget::svg::Handle::from_memory(LOGO_SVG.as_bytes())).clone()
}

/// The logo as a terminal half-block image (`--version`, `--install`, `--self-check`).
pub fn ansi_logo() -> String {
    let img = app_icon(28);
    let px = |x: u32, y: u32| {
        let p = img.get_pixel(x, y).0;
        (p[3] > 110).then_some(p)
    };
    let mut out = String::new();
    for y in (2..26).step_by(2) {
        out.push_str("  ");
        for x in 0..28 {
            match (px(x, y), px(x, y + 1)) {
                (Some(t), Some(b)) => {
                    out.push_str(&format!("\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m▀\x1b[0m", t[0], t[1], t[2], b[0], b[1], b[2]))
                }
                (Some(t), None) => out.push_str(&format!("\x1b[38;2;{};{};{}m▀\x1b[0m", t[0], t[1], t[2])),
                (None, Some(b)) => out.push_str(&format!("\x1b[38;2;{};{};{}m▄\x1b[0m", b[0], b[1], b[2])),
                (None, None) => out.push(' '),
            }
        }
        out.push('\n');
    }
    out
}

/// iced image handle for pixel art at a scale (cached per art+scale).
pub fn handle(art: &'static [&'static str], scale: u32) -> iced::widget::image::Handle {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(usize, u32), iced::widget::image::Handle>>> = OnceLock::new();
    let key = (art.as_ptr() as usize, scale);
    let mut map = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    map.entry(key)
        .or_insert_with(|| {
            let img = render(art, scale);
            iced::widget::image::Handle::from_rgba(img.width(), img.height(), img.into_raw())
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_are_rectangular() {
        for art in [
            CLAWD,
            CLAWD_BLINK,
            CLAWD_WAVE,
            CLAWD_PARTY,
            CLAWD_COOL,
            E_HEART,
            E_THUMBS,
            E_JOY,
            E_WOW,
            E_SAD,
            E_FIRE,
            E_PARTY,
            E_CHECK,
            E_CRAB,
            E_STAR,
            E_ZAP,
            E_COFFEE,
        ] {
            let w = art[0].chars().count();
            assert!(art.iter().all(|r| r.chars().count() == w), "ragged grid");
        }
    }

    #[test]
    fn icon_renders() {
        let png = app_icon_png(256);
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (256, 256));
        assert!(app_icon(64).pixels().any(|p| p.0[3] == 255), "logo must rasterize");
        assert_eq!(app_icon(64).get_pixel(0, 0).0[3], 0, "no background tile");
        assert!(ansi_logo().contains('▀'));
    }
}
