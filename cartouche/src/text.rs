//! Letters as signed distance fields in one texture, and the shaping of labels.

use std::collections::HashMap;

/// The font size letters are drawn into the atlas at, in pixels.
const RASTER: f32 = 48.0;
/// How far from a letter's edge its distance field reaches, in atlas pixels.
pub(crate) const SPREAD: f32 = 8.0;
pub(crate) const ATLAS: u32 = 2048;
const LINE_HEIGHT: f32 = 1.2;

/// Screen pixels of distance per unit of atlas value, for type `size` pixels high.
pub(crate) fn distance_scale(size: f32) -> f32 {
    2.0 * SPREAD * size / RASTER
}

#[derive(Clone, Copy)]
pub(crate) struct Glyph {
    /// Left, top, right and bottom of the letter's quad in ems, from its origin on the baseline,
    /// with y down.
    pub quad: [f32; 4],
    pub uv: [f32; 4],
}

pub(crate) struct ShapedGlyph {
    pub character: char,
    /// The glyph's origin in ems from the label's centre, with y down.
    pub origin: [f32; 2],
    pub advance: f32,
}

pub(crate) struct Shaped {
    pub glyphs: Vec<ShapedGlyph>,
    /// The size of the whole block of text, in ems.
    pub size: [f32; 2],
}

pub(crate) struct Glyphs {
    font: fontdue::Font,
    glyphs: HashMap<char, Option<Glyph>>,
    pub pixels: Vec<u8>,
    /// Where the next letter goes: the shelf's left end, its top and its height.
    cursor: [u32; 3],
    /// The rows changed since the texture was last uploaded.
    pub dirty: Option<[u32; 2]>,
}

/// Squared distances to the nearest zero along a row, by Felzenszwalb and Huttenlocher.
fn distances(f: &[f32], out: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let mut k = 0;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..f.len() {
        loop {
            let p = v[k];
            let s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2 * (q - p)) as f32;
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
    }
    k = 0;
    for (q, out) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        *out = (q as f32 - p as f32).powi(2) + f[p];
    }
}

/// The distance from every pixel to the nearest one where `inside` is true.
fn distance_field(inside: &[bool], width: usize, height: usize) -> Vec<f32> {
    const FAR: f32 = 1e12;
    let longest = width.max(height);
    let mut field: Vec<f32> = inside.iter().map(|&b| if b { 0.0 } else { FAR }).collect();
    let (mut f, mut out) = (vec![0.0; longest], vec![0.0; longest]);
    let (mut v, mut z) = (vec![0; longest], vec![0.0; longest + 1]);
    for x in 0..width {
        for y in 0..height {
            f[y] = field[y * width + x];
        }
        distances(&f[..height], &mut out[..height], &mut v, &mut z);
        for y in 0..height {
            field[y * width + x] = out[y];
        }
    }
    for row in field.chunks_exact_mut(width) {
        f[..width].copy_from_slice(row);
        distances(&f[..width], &mut out[..width], &mut v, &mut z);
        row.copy_from_slice(&out[..width]);
    }
    field.iter_mut().for_each(|d| *d = d.sqrt());
    field
}

impl Glyphs {
    pub fn new(font: &[u8]) -> Result<Glyphs, &'static str> {
        Ok(Glyphs {
            font: fontdue::Font::from_bytes(font, fontdue::FontSettings::default())?,
            glyphs: HashMap::new(),
            pixels: vec![0; (ATLAS * ATLAS) as usize],
            cursor: [0; 3],
            dirty: None,
        })
    }

    /// The letter's place in the atlas, drawing it there first if it is new. `None` for a letter
    /// with nothing to show, or one the font lacks.
    pub fn glyph(&mut self, character: char) -> Option<Glyph> {
        if let Some(known) = self.glyphs.get(&character) {
            return *known;
        }
        let glyph = self.draw(character);
        self.glyphs.insert(character, glyph);
        glyph
    }

    fn draw(&mut self, character: char) -> Option<Glyph> {
        if self.font.lookup_glyph_index(character) == 0 {
            return None;
        }
        // Drawn at twice the size and halved, so the field is exact to half a pixel.
        let (metrics, coverage) = self.font.rasterize(character, RASTER * 2.0);
        if metrics.width == 0 || metrics.height == 0 {
            return None;
        }
        let pad = SPREAD as usize * 2;
        let (wide, high) = (metrics.width + pad * 2, metrics.height + pad * 2);
        let mut inside = vec![false; wide * high];
        for y in 0..metrics.height {
            for x in 0..metrics.width {
                inside[(y + pad) * wide + x + pad] = coverage[y * metrics.width + x] >= 128;
            }
        }
        let to_ink = distance_field(&inside, wide, high);
        inside.iter_mut().for_each(|b| *b = !*b);
        let to_paper = distance_field(&inside, wide, high);

        let (width, height) = ((wide / 2) as u32, (high / 2) as u32);
        if self.cursor[0] + width > ATLAS {
            self.cursor = [0, self.cursor[1] + self.cursor[2], 0];
        }
        let [left, top, _] = self.cursor;
        if top + height > ATLAS {
            return None;
        }
        for y in 0..height {
            for x in 0..width {
                let i = (y * 2) as usize * wide + (x * 2) as usize;
                // Positive inside the letter, in atlas pixels.
                let distance = (to_paper[i] - to_ink[i]) / 2.0;
                let value = 0.5 + distance / (2.0 * SPREAD);
                self.pixels[((top + y) * ATLAS + left + x) as usize] =
                    (value.clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
        self.cursor = [left + width, top, self.cursor[2].max(height)];
        let rows = self.dirty.unwrap_or([top, top + height]);
        self.dirty = Some([rows[0].min(top), rows[1].max(top + height)]);

        let x = metrics.xmin as f32 / 2.0 - SPREAD;
        let y = -(metrics.ymin as f32 + metrics.height as f32) / 2.0 - SPREAD;
        let atlas = ATLAS as f32;
        Some(Glyph {
            quad: [x, y, x + width as f32, y + height as f32].map(|v| v / RASTER),
            uv: [
                left as f32 / atlas,
                top as f32 / atlas,
                (left + width) as f32 / atlas,
                (top + height) as f32 / atlas,
            ],
        })
    }

    /// Sets text as centred lines, wrapped at spaces once a line passes `wrap` ems.
    pub fn shape(&self, text: &str, spacing: f32, wrap: f32) -> Shaped {
        let advance = |c: char| self.font.metrics(c, 1.0).advance_width + spacing;
        let mut lines: Vec<(String, f32)> = Vec::new();
        for word in text.split_whitespace() {
            let width: f32 = word.chars().map(advance).sum();
            match lines.last_mut() {
                Some((line, length)) if wrap <= 0.0 || *length + advance(' ') + width <= wrap => {
                    line.push(' ');
                    line.push_str(word);
                    *length += advance(' ') + width;
                }
                _ => lines.push((word.to_owned(), width)),
            }
        }
        let mut shaped = Shaped {
            glyphs: Vec::new(),
            size: [0.0, lines.len() as f32 * LINE_HEIGHT],
        };
        for (row, (line, width)) in lines.iter().enumerate() {
            shaped.size[0] = shaped.size[0].max(*width);
            // The baseline sits under the middle of the line by about half a capital's height.
            let y = (row as f32 - (lines.len() as f32 - 1.0) / 2.0) * LINE_HEIGHT + 0.36;
            let mut x = -width / 2.0;
            let mut previous = None;
            for character in line.chars() {
                if let Some(kern) =
                    previous.and_then(|p| self.font.horizontal_kern(p, character, 1.0))
                {
                    x += kern;
                }
                shaped.glyphs.push(ShapedGlyph {
                    character,
                    origin: [x, y],
                    advance: advance(character),
                });
                x += advance(character);
                previous = Some(character);
            }
        }
        shaped
    }
}
