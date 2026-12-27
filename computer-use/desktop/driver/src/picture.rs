//! Cuts the picture of the desktop down to what the agent may see.
use crate::desk::{cross, empty, Area, Image};

/// Models shrink large pictures without saying so, which moves every coordinate. So send one that fits all of them, with its size.
const LONGEST: f64 = 1280.0;
/// `region` of the desktop, whose area is `desk`. Only what lies in `shown` is there, the rest is black: a list of areas from the bottom to the top, each shown or not. None shows everything.
pub fn cut(p: &Image, desk: &Area, region: &Area, shown: Option<&[(Area, bool)]>) -> Image { cut_to(p, desk, region, shown, LONGEST) }
/// The same, with the longest side at most `most`.
pub fn cut_to(p: &Image, desk: &Area, region: &Area, shown: Option<&[(Area, bool)]>, most: f64) -> Image {
    let (dw, dh) = ((desk[2] - desk[0]).max(1) as f64, (desk[3] - desk[1]).max(1) as f64); let (sx, sy) = (p.width as f64 / dw, p.height as f64 / dh);
    let (w, h) = ((region[2] - region[0]).max(1) as f64, (region[3] - region[1]).max(1) as f64); let f = (most / w.max(h)).min(if most > LONGEST { sx.max(sy).max(1.0) } else { 1.0 }); let (tw, th) = ((w * f).round().max(1.0) as usize, (h * f).round().max(1.0) as usize);
    let mut seen = vec![shown.is_none(); tw * th];
    for (a, on) in shown.unwrap_or_default() {
        let a = cross(a, region); if empty(&a) { continue; }
        // A pixel that is only partly inside is not shown, and it is hidden when any of it is.
        let (lo, hi) = (|v: f64| if *on { v.ceil() } else { v.floor() } as usize, |v: f64| if *on { v.floor() } else { v.ceil() } as usize); let at = |v: i32, from: i32| (v - from) as f64 * f;
        let whole = |v: usize, max: usize, end: bool| if end { v.min(max) } else { v }; let (x0, x1) = (lo(at(a[0], region[0])), whole(hi(at(a[2], region[0])), tw, true)); let (y0, y1) = (lo(at(a[1], region[1])), whole(hi(at(a[3], region[1])), th, true));
        for y in y0..y1 { for x in x0..x1 { seen[y * tw + x] = *on; } }
    }
    let mut out = vec![0; tw * th * 4]; let (kx, ky) = (sx / f, sy / f); let (ox, oy) = ((region[0] - desk[0]) as f64 * sx, (region[1] - desk[1]) as f64 * sy);
    for y in 0..th { for x in 0..tw {
        let o = (y * tw + x) * 4; out[o + 3] = 255; if !seen[y * tw + x] { continue; }
        // The mean of all pixels that fall together, so small writing stays readable.
        let span = |v: usize, k: f64, from: f64, max: usize| { let a = (from + v as f64 * k).floor().max(0.0) as usize; let b = ((from + (v + 1) as f64 * k).ceil().max(0.0) as usize).max(a + 1); (a.min(max), b.min(max)) };
        let ((x0, x1), (y0, y1)) = (span(x, kx, ox, p.width), span(y, ky, oy, p.height)); let mut sum = [0u32; 3]; let mut n = 0;
        for yy in y0..y1 { for xx in x0..x1 { let q = (yy * p.width + xx) * 4; for (s, v) in sum.iter_mut().zip(&p.rgba[q..q + 3]) { *s += *v as u32; } n += 1; } }
        for (k, s) in sum.iter().enumerate() { out[o + k] = s.checked_div(n).unwrap_or(0) as u8; }
    } }
    Image { width: tw, height: th, rgba: out }
}
pub fn jpeg(i: &Image) -> Result<Vec<u8>, String> {
    let mut o = vec![]; jpeg_encoder::Encoder::new(&mut o, 80).encode(&i.rgba, i.width as u16, i.height as u16, jpeg_encoder::ColorType::Rgba).map_err(|e| e.to_string())?; Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every pixel says where it is.
    fn map(w: usize, h: usize) -> Image { Image { width: w, height: h, rgba: (0..w * h).flat_map(|k| [(k % w) as u8, (k / w) as u8, 7, 255]).collect() } }
    fn at(i: &Image, x: usize, y: usize) -> [u8; 3] { i.rgba[(y * i.width + x) * 4..][..3].try_into().unwrap() }
    #[test] fn a_part_keeps_its_place() { let p = cut(&map(100, 80), &[0, 0, 100, 80], &[10, 20, 60, 50], None); assert_eq!((p.width, p.height), (50, 30)); assert_eq!(at(&p, 0, 0), [10, 20, 7]); assert_eq!(at(&p, 49, 29), [59, 49, 7]); }
    #[test] fn other_windows_are_black_even_when_they_lie_on_top() {
        let p = cut(&map(100, 80), &[0, 0, 100, 80], &[0, 0, 100, 80], Some(&[([10, 10, 50, 50], true), ([20, 20, 30, 30], false), ([25, 25, 27, 27], true)]));
        assert_eq!(at(&p, 5, 5), [0; 3]); assert_eq!(at(&p, 10, 10), [10, 10, 7]); assert_eq!(at(&p, 49, 49), [49, 49, 7]); assert_eq!(at(&p, 50, 50), [0; 3]); assert_eq!(at(&p, 22, 22), [0; 3]); assert_eq!(at(&p, 26, 26), [26, 26, 7]); assert_eq!(at(&p, 28, 28), [0; 3]);
    }
    #[test] fn fine_screens_are_brought_to_the_units_of_a_click() { let p = cut(&map(200, 160), &[0, 0, 100, 80], &[10, 10, 20, 20], None); assert_eq!((p.width, p.height), (10, 10)); assert_eq!(at(&p, 0, 0), [20, 20, 7]); }
    #[test] fn a_large_window_is_made_smaller() { let p = cut(&Image { width: 2560, height: 100, rgba: vec![200; 2560 * 400] }, &[0, 0, 2560, 100], &[0, 0, 2560, 100], Some(&[([1, 0, 2559, 100], true)])); assert_eq!((p.width, p.height), (1280, 50)); assert_eq!(at(&p, 0, 0), [0; 3], "half outside is outside"); assert_eq!(at(&p, 1, 1), [200; 3]); }
    #[test] fn parts_beyond_the_desktop_are_black() { let p = cut(&map(100, 80), &[0, 0, 100, 80], &[90, 70, 110, 90], None); assert_eq!(at(&p, 5, 5), [95, 75, 7]); assert_eq!(at(&p, 15, 15), [0; 3]); let p = cut(&map(100, 80), &[0, 0, 100, 80], &[-10, 0, 10, 10], None); assert_eq!(at(&p, 15, 5), [5, 5, 7]); }
    #[test] fn it_is_a_jpeg() { let j = jpeg(&map(20, 10)).unwrap(); assert_eq!(&j[..3], [0xff, 0xd8, 0xff]); }
}
