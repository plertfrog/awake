//! The Awake icon, drawn in code: an eye that is open or closed.
//!
//! Rendering at the exact size keeps the tray icon sharp at every scale and
//! lets it follow the taskbar colour. `build.rs` uses the same function for
//! the program icon, so there are no image files to maintain.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Nothing holds the PC awake.
    Closed,
    /// Awake holds the PC awake.
    Open,
}

pub type Rgb = [u8; 3];
pub const AMBER: Rgb = [0xF5, 0x9E, 0x0B];
const ALERT: Rgb = [0xE8, 0x3A, 0x3A];
const SS: u32 = 5; // supersampling per axis

/// Returns `size * size` RGBA pixels with straight alpha.
pub fn render(size: u32, look: Look, ink: Rgb, alert: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    // Thin strokes vanish at tray size, so weight them up there.
    let stroke = if size <= 24 { 0.060 } else { 0.045 };
    for y in 0..size {
        for x in 0..size {
            let (mut rgb, mut hits) = ([0u32; 3], 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let at = |p: u32, s: u32| (p as f32 + (s as f32 + 0.5) / SS as f32) / size as f32;
                    if let Some(c) = sample(at(x, sx), at(y, sy), look, ink, alert, stroke) {
                        for k in 0..3 {
                            rgb[k] += c[k] as u32;
                        }
                        hits += 1;
                    }
                }
            }
            let n = hits.max(1);
            out.extend(rgb.map(|v| (v / n) as u8));
            out.push((hits * 255 / (SS * SS)) as u8);
        }
    }
    out
}

fn sample(x: f32, y: f32, look: Look, ink: Rgb, alert: bool, stroke: f32) -> Option<Rgb> {
    let dist = |cx: f32, cy: f32| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    if alert {
        let d = dist(0.80, 0.80);
        if d < 0.17 {
            return Some(ALERT);
        }
        if d < 0.23 {
            return None; // gap, so the dot reads on any background
        }
    }
    let hit = match look {
        Look::Open => {
            // Two circles crossing at the corners of the eye.
            let (r, off) = (0.56, 0.27);
            let edge = r - dist(0.5, 0.5 + off).max(dist(0.5, 0.5 - off));
            let iris = dist(0.5, 0.5);
            (edge > 0.0 && edge < stroke * 1.7) || (edge > 0.0 && iris < 0.155)
        }
        Look::Closed => {
            // The lower lid, with three lashes.
            let (cy, r) = (0.17, 0.52);
            let d = dist(0.5, cy);
            let lid = (d - r).abs() < stroke && y > 0.44;
            let lash = |deg: f32| {
                let (s, c) = deg.to_radians().sin_cos();
                let (px, py) = (x - 0.5, y - cy);
                let along = px * s + py * c;
                let across = (px * c - py * s).abs();
                across < stroke && along > r && along < r + 0.17
            };
            lid || lash(0.0) || lash(32.0) || lash(-32.0)
        }
    };
    hit.then_some(ink)
}

/// A multi-size `.ico` with 32-bit images.
pub fn ico(sizes: &[u32], look: Look, ink: Rgb) -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = sizes.iter().map(|s| (*s, dib(*s, look, ink))).collect();
    let mut out = vec![0, 0, 1, 0, images.len() as u8, 0];
    let mut offset = 6 + 16 * images.len();
    for (s, d) in &images {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        out.extend([b, b, 0, 0, 1, 0, 32, 0]);
        out.extend((d.len() as u32).to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        offset += d.len();
    }
    for (_, d) in images {
        out.extend(d);
    }
    out
}

fn dib(size: u32, look: Look, ink: Rgb) -> Vec<u8> {
    let px = render(size, look, ink, false);
    let mut out = Vec::new();
    for v in [40, size, size * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    for row in px.chunks((size * 4) as usize).rev() {
        for p in row.chunks(4) {
            out.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    // The legacy mask. Zero everywhere means "use alpha".
    out.extend(std::iter::repeat_n(0u8, (size.div_ceil(32) * 4 * size) as usize));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_differ_and_have_clean_corners() {
        for s in [16, 20, 32, 48] {
            let open = render(s, Look::Open, AMBER, false);
            let closed = render(s, Look::Closed, AMBER, false);
            assert_eq!(open.len(), (s * s * 4) as usize);
            assert_ne!(open, closed);
            assert_ne!(open, render(s, Look::Open, AMBER, true));
            assert_eq!(open[3], 0);
            assert!(open.chunks(4).any(|p| p[3] == 255) && closed.chunks(4).any(|p| p[3] > 200));
        }
    }

    #[test]
    fn ico_header_points_at_the_images() {
        let i = ico(&[16, 32], Look::Open, AMBER);
        assert_eq!(&i[..6], &[0, 0, 1, 0, 2, 0]);
        let at = |o: usize| u32::from_le_bytes(i[o..o + 4].try_into().unwrap()) as usize;
        assert_eq!(at(18), 6 + 32);
        assert_eq!(at(34) + at(30), i.len());
    }
}
