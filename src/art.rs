// Draws the Discord-style voice circle: the avatar, the ring (green when speaking, red when muted)
// and a badge cut into the corner for muted / deafened. Same shapes and sizes as MicRing 1.x.

use crate::gdip::{Bitmap, Canvas, Graphics, PathF, Pen, argb, rgb};

pub const GREEN: u32 = rgb(59, 165, 93);
pub const RED: u32 = rgb(242, 63, 67);
pub const AMBER: u32 = rgb(240, 178, 50);
pub const GREY: u32 = rgb(128, 132, 142);
pub const GREY_GLYPH: u32 = rgb(62, 65, 72);
pub const BLURPLE: u32 = rgb(88, 101, 242);
pub const INK: u32 = rgb(30, 31, 34);
pub const WHITE: u32 = rgb(255, 255, 255);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub offline: bool,  // Discord closed or not connected: grey disc
    pub warning: bool,  // setup or authorization needed: amber "!" on the grey disc
    pub in_voice: bool, // false = faded avatar
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
}

impl std::fmt::Display for Look {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "offline={} warn={} voice={} mute={} deaf={} speak={}",
            b(self.offline), b(self.warning), b(self.in_voice), b(self.muted), b(self.deafened), b(self.speaking)
        )
    }
}

fn b(v: bool) -> &'static str {
    if v { "True" } else { "False" }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Badge {
    None,
    Muted,
    Deafened,
    Warning,
}

pub fn padding(diameter: i32) -> i32 {
    (diameter as f64 * 0.14).ceil() as i32
}

/// Side of the square picture for a circle of this diameter (room for the badge).
pub fn side(diameter: i32) -> i32 {
    diameter + 2 * padding(diameter)
}

pub fn render(look: Look, diameter: i32, avatar: Option<&Bitmap>) -> Canvas {
    let d = diameter.max(12);
    let sd = side(d);
    let mut canvas = Canvas::new(sd, sd);
    let c = sd as f32 / 2.0;
    let r = d as f32 / 2.0;
    let df = d as f32;
    let ring_width = (df * 0.085).max(2.0);
    let gap = (df * 0.05).max(1.0);

    canvas.draw(|g| {
        g.prepare();
        if look.offline {
            g.fill_ellipse(GREY, c - r, c - r, df, df);
            draw_mic(g, c, c + df * 0.02, df * 0.56, GREY_GLYPH, false, GREY);
        } else {
            let ring = look.in_voice && (look.muted || look.deafened || look.speaking);
            let avatar_radius = if ring { r - ring_width - gap } else { r };
            draw_avatar(g, avatar, c, c, avatar_radius, !look.in_voice);
            if ring {
                let color = if look.muted || look.deafened { RED } else { GREEN };
                let pen = Pen::new(color, ring_width);
                let inset = ring_width / 2.0;
                g.draw_ellipse(&pen, c - r + inset, c - r + inset, df - ring_width, df - ring_width);
            }
        }
    });

    let badge = badge_for(look);
    if badge != Badge::None {
        let br = df * 0.31;
        let bx = (c + r * 0.64).round();
        let by = bx;
        let cut = (df * 0.055).max(1.2);
        cut_circle(&mut canvas, bx, by, br + cut);
        canvas.draw(|g| {
            g.prepare();
            draw_badge(g, badge, bx, by, br);
        });
    }
    canvas
}

fn badge_for(look: Look) -> Badge {
    if look.offline {
        return if look.warning { Badge::Warning } else { Badge::None };
    }
    if look.deafened {
        Badge::Deafened
    } else if look.muted {
        Badge::Muted
    } else {
        Badge::None
    }
}

fn draw_badge(g: &Graphics, badge: Badge, x: f32, y: f32, radius: f32) {
    let fill = if badge == Badge::Warning { AMBER } else { RED };
    g.fill_ellipse(fill, x - radius, y - radius, radius * 2.0, radius * 2.0);
    let glyph = radius * 1.5;
    match badge {
        Badge::Muted => draw_mic(g, x, y, glyph, WHITE, true, fill),
        Badge::Deafened => draw_headphones(g, x, y, glyph, WHITE, fill),
        Badge::Warning => draw_exclamation(g, x, y, glyph, INK),
        Badge::None => {}
    }
}

fn draw_avatar(g: &Graphics, avatar: Option<&Bitmap>, cx: f32, cy: f32, radius: f32, faded: bool) {
    let size = (radius * 2.0).ceil() as i32 + 2;
    let scaled = scale_avatar(avatar, size, faded);
    let half = size as f32 / 2.0;
    g.fill_ellipse_with(&scaled, cx - half, cy - half, cx - radius, cy - radius, radius * 2.0, radius * 2.0);
}

fn scale_avatar(avatar: Option<&Bitmap>, size: i32, faded: bool) -> Bitmap {
    let result = Bitmap::new(size, size);
    {
        let g = result.graphics();
        g.prepare();
        g.clear(0);
        match avatar {
            None => draw_placeholder(&g, size),
            Some(a) => g.draw_image(a, 0, 0, size, size, None, true),
        }
    }
    if !faded {
        return result;
    }
    // Greyscale at 42 % opacity, for "not in a voice channel".
    let dim = Bitmap::new(size, size);
    {
        let g = dim.graphics();
        g.clear(0);
        #[rustfmt::skip]
        let m = [
            0.299, 0.299, 0.299, 0.0, 0.0,
            0.587, 0.587, 0.587, 0.0, 0.0,
            0.114, 0.114, 0.114, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.42, 0.0,
            0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        g.draw_image(&result, 0, 0, size, size, Some(&m), false);
    }
    dim
}

/// Used until the real avatar arrives: a blurple disc with a person.
fn draw_placeholder(g: &Graphics, size: i32) {
    let s = size as f32;
    g.fill_rect(BLURPLE, 0.0, 0.0, s, s);
    let white = argb(235, 255, 255, 255);
    g.fill_ellipse(white, s * 0.36, s * 0.2, s * 0.28, s * 0.28);
    g.fill_ellipse(white, s * 0.22, s * 0.54, s * 0.56, s * 0.5);
}

/// Stroke width for a glyph of this size: thin at 100 % so the small shapes stay apart.
fn stroke(size: f32) -> f32 {
    if size < 20.0 { 1.5 } else { (size * 0.12).round() }
}

fn gap(size: f32) -> f32 {
    (size * 0.09).max(1.25)
}

fn px(v: f32) -> f32 {
    v.round()
}

/// Microphone, optionally struck through, in a box of `size` around (x, y).
pub fn draw_mic(g: &Graphics, x: f32, y: f32, size: f32, color: u32, slash: bool, background: u32) {
    let (x, y) = (px(x), px(y));
    let st = stroke(size);
    let gp = gap(size);
    let cap_half = px(size * 0.15).max(1.5);
    let cap_top = y - px(size * 0.46);
    let cap_bottom = y + px(size * 0.06);
    let arc_r = cap_half + gp + st / 2.0;
    let arc_cy = cap_bottom - cap_half;
    let stem_bottom = y + px(size * 0.46);
    let capsule = PathF::rounded(x - cap_half, cap_top, cap_half * 2.0, cap_bottom - cap_top, cap_half);
    g.fill_path(color, &capsule);
    let pen = Pen::new(color, st);
    pen.caps(true, true);
    let arm = px(size * 0.08);
    g.draw_line(&pen, x - arc_r, arc_cy - arm, x - arc_r, arc_cy);
    g.draw_line(&pen, x + arc_r, arc_cy - arm, x + arc_r, arc_cy);
    g.draw_arc(&pen, x - arc_r, arc_cy - arc_r, arc_r * 2.0, arc_r * 2.0, 0.0, 180.0);
    pen.caps(false, true);
    g.draw_line(&pen, x, arc_cy + arc_r, x, stem_bottom);
    if slash {
        draw_slash(g, x, y, size, st, gp, color, background);
    }
}

fn draw_headphones(g: &Graphics, x: f32, y: f32, size: f32, color: u32, background: u32) {
    let (x, y) = (px(x), px(y));
    let st = stroke(size);
    let gp = gap(size);
    let band_r = px(size * 0.36);
    let band_cy = y + px(size * 0.06);
    let cup_w = (st + 1.5).max(px(size * 0.2));
    let cup_top = band_cy - st / 2.0;
    let cup_bottom = y + px(size * 0.44);
    let outer = band_r + st / 2.0;
    let pen = Pen::new(color, st);
    g.draw_arc(&pen, x - band_r, band_cy - band_r, band_r * 2.0, band_r * 2.0, 180.0, 180.0);
    let left = PathF::rounded(x - outer, cup_top, cup_w, cup_bottom - cup_top, cup_w * 0.4);
    let right = PathF::rounded(x + outer - cup_w, cup_top, cup_w, cup_bottom - cup_top, cup_w * 0.4);
    g.fill_path(color, &left);
    g.fill_path(color, &right);
    draw_slash(g, x, y, size, st, gp, color, background);
}

fn draw_exclamation(g: &Graphics, x: f32, y: f32, size: f32, color: u32) {
    let (x, y) = (px(x), px(y));
    let st = px(size * 0.18).max(2.0);
    let pen = Pen::new(color, st);
    pen.caps(true, true);
    g.draw_line(&pen, x, y - px(size * 0.34), x, y + px(size * 0.06));
    let dot = st * 0.62;
    let dot_y = y + px(size * 0.32);
    g.fill_ellipse(color, x - dot, dot_y - dot, dot * 2.0, dot * 2.0);
}

/// A diagonal line with a gap around it in the background colour, as on Discord's icons.
fn draw_slash(g: &Graphics, x: f32, y: f32, size: f32, st: f32, gp: f32, color: u32, background: u32) {
    let a = px(size * 0.4);
    let gap_pen = Pen::new(background, st + 2.0 * gp);
    gap_pen.caps(false, false);
    let pen = Pen::new(color, st);
    pen.caps(true, true);
    g.draw_line(&gap_pen, x - a, y - a, x + a, y + a);
    g.draw_line(&pen, x - a, y - a, x + a, y + a);
}

/// Makes a soft-edged round hole, so the badge sits in its own cut-out like Discord's status dots.
fn cut_circle(canvas: &mut Canvas, cx: f32, cy: f32, radius: f32) {
    let (w, h) = (canvas.w, canvas.h);
    let x0 = ((cx - radius - 1.0).floor() as i32).max(0);
    let x1 = ((cx + radius + 1.0).ceil() as i32).min(w - 1);
    let y0 = ((cy - radius - 1.0).floor() as i32).max(0);
    let y1 = ((cy + radius + 1.0).ceil() as i32).min(h - 1);
    for py in y0..=y1 {
        for pxl in x0..=x1 {
            let dx = pxl as f64 + 0.5 - cx as f64;
            let dy = py as f64 + 0.5 - cy as f64;
            let mut keep = (dx * dx + dy * dy).sqrt() - radius as f64 + 0.5;
            if keep >= 1.0 {
                continue;
            }
            if keep < 0.0 {
                keep = 0.0;
            }
            let i = ((py * w + pxl) * 4) as usize;
            for k in 0..4 {
                canvas.px[i + k] = (canvas.px[i + k] as f64 * keep).round() as u8;
            }
        }
    }
}

/// The app icon: a white microphone on a blurple disc inside a green speaking ring (for the test sheet).
pub fn icon(size: i32) -> Canvas {
    let mut canvas = Canvas::new(size, size);
    let s = size as f32;
    canvas.draw(|g| {
        g.prepare();
        let ring = (s * 0.09).max(1.5);
        let gp = (s * 0.05).max(1.0);
        let pen = Pen::new(GREEN, ring);
        g.draw_ellipse(&pen, ring / 2.0, ring / 2.0, s - ring, s - ring);
        let inner = ring + gp;
        g.fill_ellipse(BLURPLE, inner, inner, s - 2.0 * inner, s - 2.0 * inner);
        draw_mic(g, s / 2.0, s / 2.0 + s * 0.02, (s - 2.0 * inner) * 0.62, WHITE, false, BLURPLE);
    });
    canvas
}
