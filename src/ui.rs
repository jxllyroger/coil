use fontdue::{Font, FontSettings, Metrics};
use std::{collections::HashMap, fs};

pub type GlyphCache = HashMap<(char, u32), (Metrics, Vec<u8>)>;

pub fn load_fonts() -> Vec<Font> {
    let defaults = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
    ];
    let mut fonts = Vec::new();
    for path in defaults {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                fonts.push(font);
                break;
            }
        }
    }
    if fonts.is_empty() {
        const EMBEDDED_FONT: &[u8] = include_bytes!("../assets/fallback.ttf");
        if let Ok(font) = Font::from_bytes(EMBEDDED_FONT, FontSettings::default()) {
            fonts.push(font);
        }
    }
    let fallbacks = [
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for path in fallbacks {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                fonts.push(font);
            }
        }
    }
    fonts
}

pub fn blend(bg: u32, fg: u32, a: u32) -> u32 {
    let inv = 255 - a;
    let r = (((fg >> 16) & 0xff) * a + ((bg >> 16) & 0xff) * inv) / 255;
    let g = (((fg >> 8) & 0xff) * a + ((bg >> 8) & 0xff) * inv) / 255;
    let b = ((fg & 0xff) * a + (bg & 0xff) * inv) / 255;
    (r << 16) | (g << 8) | b
}

pub fn fill_rect(buf: &mut [u32], w: usize, h: usize, x: usize, y: usize, rw: usize, rh: usize, col: u32) {
    let x1 = (x + rw).min(w);
    let y1 = (y + rh).min(h);
    for py in y..y1 {
        let row_off = py * w;
        for px in x..x1 {
            buf[row_off + px] = col;
        }
    }
}

pub fn stroke_rect(buf: &mut [u32], w: usize, h: usize, x: usize, y: usize, rw: usize, rh: usize, col: u32) {
    if rw == 0 || rh == 0 { return; }
    fill_rect(buf, w, h, x, y, rw, 1, col);
    fill_rect(buf, w, h, x, y + rh - 1, rw, 1, col);
    fill_rect(buf, w, h, x, y, 1, rh, col);
    fill_rect(buf, w, h, x + rw - 1, y, 1, rh, col);
}

pub fn draw_text(
    buf: &mut [u32],
    w: usize,
    h: usize,
    fonts: &[Font],
    cache: &mut GlyphCache,
    mut x: usize,
    baseline_y: usize,
    max_x: usize,
    size: f32,
    col: u32,
    text: &str,
) {
    let adv = (size * 0.6).ceil() as usize;
    let bits = size.to_bits();
    for ch in text.chars() {
        if x + adv > max_x {
            break;
        }
        if ch != ' ' {
            let (met, bmp) = cache.entry((ch, bits)).or_insert_with(|| {
                for f in fonts {
                    if f.lookup_glyph_index(ch) != 0 {
                        return f.rasterize(ch, size);
                    }
                }
                fonts[0].rasterize(ch, size)
            });
            let gx = x as i32 + met.xmin;
            let gy = baseline_y as i32 - met.height as i32 - met.ymin;
            for by in 0..met.height {
                let ty = gy + by as i32;
                if ty < 0 || (ty as usize) >= h { continue; }
                let row_off = (ty as usize) * w;
                for bx in 0..met.width {
                    let tx = gx + bx as i32;
                    if tx < 0 || (tx as usize) >= w || (tx as usize) >= max_x { continue; }
                    let a = bmp[by * met.width + bx] as u32;
                    if a > 0 {
                        let idx = row_off + (tx as usize);
                        buf[idx] = blend(buf[idx], col, a);
                    }
                }
            }
        }
        x += adv;
    }
}

pub fn hit(px: usize, py: usize, x: usize, y: usize, w: usize, h: usize) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}
