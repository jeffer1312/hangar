//! Diferença entre dois prints: pixels que mudaram, regiões em volta deles e a imagem que mostra as duas coisas.
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    fn right(&self) -> u32 { self.x.saturating_add(self.w) }

    fn bottom(&self) -> u32 { self.y.saturating_add(self.h) }

    pub(crate) fn near(&self, other: &Rect, gap: u32) -> bool {
        self.x <= other.right().saturating_add(gap) && other.x <= self.right().saturating_add(gap)
            && self.y <= other.bottom().saturating_add(gap) && other.y <= self.bottom().saturating_add(gap)
    }

    pub(crate) fn union(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Maior diferença de canal (0–255) que ainda conta como igual: serrilhado e subpixel do texto ficam abaixo.
    pub threshold: u8,
    /// Lado da célula que junta pixels vizinhos numa região.
    pub cell: u32,
    /// Regiões mais perto que isso viram uma só.
    pub gap: u32,
    /// Região com menos pixels mudados que isso é ruído (cursor piscando, um pixel de borda).
    pub min_pixels: u32,
}

impl Default for Options {
    fn default() -> Self { Self { threshold: 24, cell: 8, gap: 40, min_pixels: 16 } }
}

pub struct Comparison {
    /// Fração da tela fora das máscaras que mudou, de 0 a 1.
    pub changed: f64,
    pub regions: Vec<Rect>,
    pub width: u32,
    pub height: u32,
    pub image: RgbaImage,
}

const CHANGED: Rgba<u8> = Rgba([255, 40, 160, 255]);
const BOX: Rgba<u8> = Rgba([255, 77, 109, 255]);
const MASK: [u8; 3] = [240, 201, 107];

fn pixel(img: &RgbaImage, x: u32, y: u32) -> Option<Rgba<u8>> {
    (x < img.width() && y < img.height()).then(|| *img.get_pixel(x, y))
}

fn delta(a: Rgba<u8>, b: Rgba<u8>) -> u8 {
    a.0.iter().zip(b.0.iter()).map(|(p, q)| p.abs_diff(*q)).max().unwrap_or(0)
}

struct Region {
    rect: Rect,
    pixels: u64,
}

/// Prints de tamanhos diferentes comparam na área maior: o que só um deles tem conta como mudado; o canto que
/// nenhum dos dois tem, não.
pub fn compare(before: &RgbaImage, after: &RgbaImage, masks: &[Rect], opts: &Options) -> Comparison {
    let (w, h) = (before.width().max(after.width()), before.height().max(after.height()));
    let cell = opts.cell.max(1);
    let (cw, ch) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut changed = vec![false; (w as usize) * (h as usize)];
    let mut per_cell = vec![0u32; (cw as usize) * (ch as usize)];
    let masked = raster(masks, (w, h));
    let mut counted = 0u64;
    for y in 0..h {
        for x in 0..w {
            if masked[(y * w + x) as usize] { continue }
            counted += 1;
            let differs = match (pixel(before, x, y), pixel(after, x, y)) {
                (Some(a), Some(b)) => delta(a, b) > opts.threshold,
                (None, None) => false,
                _ => true,
            };
            if differs {
                changed[(y * w + x) as usize] = true;
                per_cell[((y / cell) * cw + x / cell) as usize] += 1;
            }
        }
    }
    let regions = regions(&changed, &per_cell, (w, h), (cw, ch), cell, opts);
    let changed_pixels: u64 = regions.iter().map(|r| r.pixels).sum();
    let regions: Vec<Rect> = regions.into_iter().map(|r| r.rect).collect();
    let image = paint(before, after, &changed, &raster(&regions, (w, h)), &masked, &regions, (w, h));
    let ratio = if counted == 0 { 0.0 } else { changed_pixels as f64 / counted as f64 };
    Comparison { changed: ratio, regions, width: w, height: h, image }
}

fn regions(changed: &[bool], per_cell: &[u32], (w, h): (u32, u32), (cw, ch): (u32, u32), cell: u32, opts: &Options) -> Vec<Region> {
    let mut seen = vec![false; per_cell.len()];
    let mut found: Vec<Region> = Vec::new();
    for start in 0..per_cell.len() {
        if seen[start] || per_cell[start] == 0 { continue }
        seen[start] = true;
        let mut stack = vec![start];
        let (mut x0, mut y0, mut x1, mut y1, mut pixels) = (u32::MAX, u32::MAX, 0, 0, 0u64);
        while let Some(i) = stack.pop() {
            let (cx, cy) = (i as u32 % cw, i as u32 / cw);
            pixels += u64::from(per_cell[i]);
            (x0, y0, x1, y1) = (x0.min(cx), y0.min(cy), x1.max(cx), y1.max(cy));
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (i64::from(cx) + dx, i64::from(cy) + dy);
                    if nx < 0 || ny < 0 || nx >= i64::from(cw) || ny >= i64::from(ch) { continue }
                    let n = (ny as u32 * cw + nx as u32) as usize;
                    if !seen[n] && per_cell[n] > 0 { seen[n] = true; stack.push(n); }
                }
            }
        }
        let cells = Rect { x: x0 * cell, y: y0 * cell, w: ((x1 + 1) * cell).min(w) - x0 * cell, h: ((y1 + 1) * cell).min(h) - y0 * cell };
        found.push(Region { rect: tight(changed, w, cells), pixels });
    }
    // Juntar até estabilizar: a união de duas pode ficar perto de uma terceira.
    loop {
        let mut merged = false;
        'outer: for i in 0..found.len() {
            for j in i + 1..found.len() {
                if found[i].rect.near(&found[j].rect, opts.gap) {
                    let other = found.swap_remove(j);
                    found[i].rect = found[i].rect.union(&other.rect);
                    found[i].pixels += other.pixels;
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged { break }
    }
    found.retain(|r| r.pixels >= u64::from(opts.min_pixels));
    found.sort_by_key(|r| (r.rect.y, r.rect.x));
    found
}

/// A caixa justa dos pixels mudados dentro das células de uma região.
fn tight(changed: &[bool], w: u32, cells: Rect) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in cells.y..cells.bottom() {
        for x in cells.x..cells.right() {
            if changed[(y * w + x) as usize] { (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y)); }
        }
    }
    if x0 == u32::MAX { return cells }
    Rect { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 }
}

/// O depois em cinza escuro, os pixels mudados em rosa, as máscaras listradas e uma caixa em volta de cada região.
/// Os retângulos como uma grade de pixels: o teste por pixel não percorre a lista a cada pixel.
fn raster(rects: &[Rect], (w, h): (u32, u32)) -> Vec<bool> {
    let mut grid = vec![false; (w as usize) * (h as usize)];
    for r in rects {
        for y in r.y.min(h)..r.bottom().min(h) {
            let row = (y * w) as usize;
            grid[row + r.x.min(w) as usize..row + r.right().min(w) as usize].fill(true);
        }
    }
    grid
}

fn paint(before: &RgbaImage, after: &RgbaImage, changed: &[bool], inside: &[bool], masked: &[bool], regions: &[Rect], (w, h): (u32, u32)) -> RgbaImage {
    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let base = pixel(after, x, y).or_else(|| pixel(before, x, y)).unwrap_or(Rgba([0, 0, 0, 255]));
            let luma = 0.299 * f32::from(base[0]) + 0.587 * f32::from(base[1]) + 0.114 * f32::from(base[2]);
            let gray = (luma * 0.35 + 18.0).min(255.0) as u8;
            let mut color = Rgba([gray, gray, gray, 255]);
            let i = (y * w + x) as usize;
            if masked[i] {
                if (x + y) / 6 % 2 == 0 { color = Rgba([blend(gray, MASK[0]), blend(gray, MASK[1]), blend(gray, MASK[2]), 255]); }
            } else if changed[i] && inside[i] {
                color = CHANGED;
            }
            out.put_pixel(x, y, color);
        }
    }
    for r in regions { outline(&mut out, r); }
    out
}

fn blend(a: u8, b: u8) -> u8 { ((u16::from(a) * 2 + u16::from(b)) / 3) as u8 }

fn outline(img: &mut RgbaImage, r: &Rect) {
    let (w, h) = (img.width(), img.height());
    let (x0, y0) = (r.x.saturating_sub(3), r.y.saturating_sub(3));
    let (x1, y1) = ((r.right() + 2).min(w - 1), (r.bottom() + 2).min(h - 1));
    for t in 0..2 {
        for x in x0..=x1 {
            img.put_pixel(x, (y0 + t).min(h - 1), BOX);
            img.put_pixel(x, y1.saturating_sub(t), BOX);
        }
        for y in y0..=y1 {
            img.put_pixel((x0 + t).min(w - 1), y, BOX);
            img.put_pixel(x1.saturating_sub(t), y, BOX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);

    fn page(w: u32, h: u32) -> RgbaImage { RgbaImage::from_pixel(w, h, WHITE) }

    fn fill(img: &mut RgbaImage, r: Rect, color: Rgba<u8>) {
        for y in r.y..r.bottom() { for x in r.x..r.right() { img.put_pixel(x, y, color); } }
    }

    #[test]
    fn same_screens_change_nothing() {
        let c = compare(&page(200, 100), &page(200, 100), &[], &Options::default());
        assert_eq!(c.changed, 0.0);
        assert!(c.regions.is_empty());
    }

    #[test]
    fn a_changed_button_is_one_region_with_its_share_of_the_screen() {
        let before = page(200, 100);
        let mut after = page(200, 100);
        fill(&mut after, Rect { x: 20, y: 10, w: 40, h: 20 }, Rgba([31, 138, 76, 255]));
        let c = compare(&before, &after, &[], &Options::default());
        assert_eq!(c.regions, vec![Rect { x: 20, y: 10, w: 40, h: 20 }]);
        assert!((c.changed - 0.04).abs() < 1e-9, "{}", c.changed);
    }

    #[test]
    fn far_apart_changes_are_separate_regions() {
        let mut after = page(300, 200);
        fill(&mut after, Rect { x: 10, y: 10, w: 20, h: 20 }, Rgba([0, 0, 0, 255]));
        fill(&mut after, Rect { x: 200, y: 150, w: 30, h: 10 }, Rgba([0, 0, 0, 255]));
        let c = compare(&page(300, 200), &after, &[], &Options::default());
        assert_eq!(c.regions.len(), 2);
    }

    #[test]
    fn small_color_noise_and_tiny_spots_are_ignored() {
        let mut after = page(200, 100);
        fill(&mut after, Rect { x: 0, y: 0, w: 200, h: 100 }, Rgba([245, 245, 245, 255]));
        fill(&mut after, Rect { x: 100, y: 50, w: 2, h: 2 }, Rgba([0, 0, 0, 255]));
        let c = compare(&page(200, 100), &after, &[], &Options::default());
        assert!(c.regions.is_empty());
        assert_eq!(c.changed, 0.0);
    }

    #[test]
    fn a_masked_clock_does_not_count() {
        let mut after = page(200, 100);
        let clock = Rect { x: 150, y: 5, w: 40, h: 12 };
        fill(&mut after, clock, Rgba([0, 0, 0, 255]));
        let c = compare(&page(200, 100), &after, &[clock], &Options::default());
        assert!(c.regions.is_empty());
        assert_eq!(c.changed, 0.0);
    }

    #[test]
    fn a_taller_after_counts_the_new_rows_as_changed() {
        let c = compare(&page(100, 50), &page(100, 60), &[], &Options::default());
        assert_eq!(c.regions, vec![Rect { x: 0, y: 50, w: 100, h: 10 }]);
        assert_eq!((c.width, c.height), (100, 60));
    }

    #[test]
    fn the_corner_missing_from_both_screens_is_not_changed() {
        let c = compare(&page(100, 50), &page(50, 100), &[], &Options::default());
        assert_eq!((c.width, c.height), (100, 100));
        assert!((c.changed - 0.5).abs() < 1e-9, "{}", c.changed);
        assert_ne!(*c.image.get_pixel(75, 75), CHANGED);
        assert_eq!(*c.image.get_pixel(75, 25), CHANGED);
        assert_eq!(*c.image.get_pixel(25, 75), CHANGED);
    }

    #[test]
    fn a_huge_gap_does_not_overflow() {
        let (a, b) = (Rect { x: 0, y: 0, w: 1, h: 1 }, Rect { x: u32::MAX - 1, y: u32::MAX - 1, w: 1, h: 1 });
        assert!(a.near(&b, u32::MAX) && b.near(&a, u32::MAX));
        assert!(!a.near(&b, Options::default().gap));
    }

    #[test]
    fn the_diff_image_paints_changed_pixels_and_boxes() {
        let mut after = page(100, 100);
        fill(&mut after, Rect { x: 40, y: 40, w: 10, h: 10 }, Rgba([0, 0, 255, 255]));
        let c = compare(&page(100, 100), &after, &[], &Options::default());
        assert_eq!(*c.image.get_pixel(45, 45), CHANGED);
        assert_eq!(*c.image.get_pixel(37, 45), BOX);
        assert_ne!(*c.image.get_pixel(5, 5), CHANGED);
    }
}
