//! Grows a theme's hand-picked user colors into a long sequence. Users take colors
//! in order and keep them, so each new color is the readable one farthest from all
//! colors before it.

use super::{PICKED_USER_COLORS, Palette};

/// Grays would blend with muted text.
const MIN_CHROMA: f32 = 0.05;
const WCAG_AA: f32 = 4.5;

pub(super) fn fill_users(p: &mut Palette) {
    let surfaces = [p.bg, p.title, p.panel, p.raised, p.highlight].map(luminance);
    // 16 levels per channel are steps of about 0.03, finer than any gap worth keeping.
    let candidates: Vec<(u32, [f32; 3])> = (0..0x1000u32)
        .map(|i| (i >> 8 & 15) << 16 | (i >> 4 & 15) << 8 | (i & 15))
        .map(|c| c * 0x11)
        .filter(|&c| {
            let lum = luminance(c);
            surfaces.iter().all(|&s| ratio(lum, s) >= WCAG_AA)
        })
        .map(|c| (c, oklab(c)))
        .filter(|(_, [_, a, b])| a.hypot(*b) >= MIN_CHROMA)
        .collect();
    let mut nearest: Vec<f32> = candidates
        .iter()
        .map(|(_, lab)| {
            p.users[..PICKED_USER_COLORS]
                .iter()
                .chain([&p.mine])
                .map(|&taken| oklab_distance(*lab, oklab(taken)))
                .fold(f32::INFINITY, f32::min)
        })
        .collect();
    for slot in PICKED_USER_COLORS..p.users.len() {
        let Some((best, _)) = nearest.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else {
            return;
        };
        let (color, lab) = candidates[best];
        p.users[slot] = color;
        for (near, (_, other)) in nearest.iter_mut().zip(&candidates) {
            *near = near.min(oklab_distance(lab, *other));
        }
    }
}

/// Perceptual distance in OKLab, where about 0.02 is the smallest visible step.
#[cfg(test)]
pub(super) fn distance(a: u32, b: u32) -> f32 {
    oklab_distance(oklab(a), oklab(b))
}

fn oklab_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f32>()
        .sqrt()
}

#[cfg(test)]
pub(super) fn contrast(a: u32, b: u32) -> f32 {
    ratio(luminance(a), luminance(b))
}

fn ratio(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(super) fn luminance(rgb: u32) -> f32 {
    let [r, g, b] = linear(rgb);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn linear(rgb: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| {
        let c = (rgb >> shift & 255) as f32 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn oklab(rgb: u32) -> [f32; 3] {
    let [r, g, b] = linear(rgb);
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}
