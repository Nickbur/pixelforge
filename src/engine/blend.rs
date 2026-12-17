//! How a layer's colours meet those under it (spec LY-03). The formulas are
//! those of the W3C compositing text, which Photoshop's modes of the same
//! names agree with.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColourBurn,
    Lighten,
    Screen,
    ColourDodge,
    Add,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Hue,
    Saturation,
    Colour,
    Luminosity,
}

impl Blend {
    /// In the order the interface lists them.
    pub const ALL: [Blend; 16] = [
        Blend::Normal,
        Blend::Darken,
        Blend::Multiply,
        Blend::ColourBurn,
        Blend::Lighten,
        Blend::Screen,
        Blend::ColourDodge,
        Blend::Add,
        Blend::Overlay,
        Blend::SoftLight,
        Blend::HardLight,
        Blend::Difference,
        Blend::Hue,
        Blend::Saturation,
        Blend::Colour,
        Blend::Luminosity,
    ];

    /// The four letters a PSD names the mode with.
    pub fn key(self) -> [u8; 4] {
        *match self {
            Blend::Normal => b"norm",
            Blend::Darken => b"dark",
            Blend::Multiply => b"mul ",
            Blend::ColourBurn => b"idiv",
            Blend::Lighten => b"lite",
            Blend::Screen => b"scrn",
            Blend::ColourDodge => b"div ",
            Blend::Add => b"lddg",
            Blend::Overlay => b"over",
            Blend::SoftLight => b"sLit",
            Blend::HardLight => b"hLit",
            Blend::Difference => b"diff",
            Blend::Hue => b"hue ",
            Blend::Saturation => b"sat ",
            Blend::Colour => b"colr",
            Blend::Luminosity => b"lum ",
        }
    }

    pub fn of_key(key: &[u8]) -> Option<Blend> {
        Blend::ALL.into_iter().find(|blend| blend.key() == key)
    }

    /// The colour the two make where both are opaque; every channel goes from
    /// 0 to 1.
    fn mix(self, under: [f32; 3], over: [f32; 3]) -> [f32; 3] {
        let each = |make: fn(f32, f32) -> f32| [0, 1, 2].map(|i| make(under[i], over[i]));
        match self {
            Blend::Normal => over,
            Blend::Darken => each(f32::min),
            Blend::Multiply => each(|a, b| a * b),
            Blend::ColourBurn => each(burn),
            Blend::Lighten => each(f32::max),
            Blend::Screen => each(screen),
            Blend::ColourDodge => each(dodge),
            Blend::Add => each(|a, b| (a + b).min(1.)),
            Blend::Overlay => each(|a, b| hard(b, a)),
            Blend::SoftLight => each(soft),
            Blend::HardLight => each(hard),
            Blend::Difference => each(|a, b| (a - b).abs()),
            Blend::Hue => with_light(with_spread(over, spread(under)), light(under)),
            Blend::Saturation => with_light(with_spread(under, spread(over)), light(under)),
            Blend::Colour => with_light(over, light(under)),
            Blend::Luminosity => with_light(under, light(over)),
        }
    }
}

fn screen(a: f32, b: f32) -> f32 {
    a + b - a * b
}

fn burn(under: f32, over: f32) -> f32 {
    if under >= 1. {
        1.
    } else if over <= 0. {
        0.
    } else {
        1. - ((1. - under) / over).min(1.)
    }
}

fn dodge(under: f32, over: f32) -> f32 {
    if under <= 0. {
        0.
    } else if over >= 1. {
        1.
    } else {
        (under / (1. - over)).min(1.)
    }
}

fn hard(under: f32, over: f32) -> f32 {
    if over <= 0.5 {
        under * 2. * over
    } else {
        screen(under, 2. * over - 1.)
    }
}

fn soft(under: f32, over: f32) -> f32 {
    if over <= 0.5 {
        return under - (1. - 2. * over) * under * (1. - under);
    }
    let curve = if under <= 0.25 {
        ((16. * under - 12.) * under + 4.) * under
    } else {
        under.sqrt()
    };
    under + (2. * over - 1.) * (curve - under)
}

fn light([r, g, b]: [f32; 3]) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

/// Move a colour to this lightness; what leaves the range is drawn back to
/// grey.
fn with_light(colour: [f32; 3], wanted: f32) -> [f32; 3] {
    let shift = wanted - light(colour);
    let moved = colour.map(|channel| channel + shift);
    let grey = light(moved);
    let least = moved[0].min(moved[1]).min(moved[2]);
    let most = moved[0].max(moved[1]).max(moved[2]);
    let mut out = moved;
    if least < 0. {
        out = out.map(|channel| grey + (channel - grey) * grey / (grey - least));
    }
    if most > 1. {
        out = out.map(|channel| grey + (channel - grey) * (1. - grey) / (most - grey));
    }
    out
}

/// How far the strongest channel is from the weakest.
fn spread([r, g, b]: [f32; 3]) -> f32 {
    r.max(g).max(b) - r.min(g).min(b)
}

fn with_spread(colour: [f32; 3], wanted: f32) -> [f32; 3] {
    let least = colour[0].min(colour[1]).min(colour[2]);
    let now = spread(colour);
    if now <= 0. {
        return [0.; 3];
    }
    colour.map(|channel| (channel - least) * wanted / now)
}

/// A pixel being built up: the colour with its alpha multiplied in, from 0 to
/// 255, and the alpha from 0 to 1.
pub type Sum = [f32; 4];

/// Lay a row of a layer over what is there.
pub fn lay(row: &mut [Sum], over: &[[u8; 4]], blend: Blend, opacity: f32) {
    for (under, over) in row.iter_mut().zip(over) {
        if over[3] == 0 {
            continue;
        }
        let alpha = f32::from(over[3]) / 255. * opacity;
        let rest = 1. - alpha;
        let colour = [over[0], over[1], over[2]].map(f32::from);
        let colour = if blend == Blend::Normal || under[3] <= 0. {
            colour
        } else {
            let back = under[3];
            let below = [0, 1, 2].map(|i| (under[i] / back / 255.).min(1.));
            let above = colour.map(|channel| channel / 255.);
            let mixed = blend.mix(below, above);
            // Over a clear part a layer keeps its own colour.
            [0, 1, 2].map(|i| 255. * (above[i] * (1. - back) + mixed[i] * back))
        };
        for (under, channel) in under.iter_mut().zip(colour) {
            *under = channel * alpha + *under * rest;
        }
        under[3] = alpha + under[3] * rest;
    }
}

/// The finished pixel.
pub fn finished([r, g, b, alpha]: Sum) -> [u8; 4] {
    if alpha <= 0. {
        return [0; 4];
    }
    let channel = |value: f32| (value / alpha).round().clamp(0., 255.) as u8;
    [
        channel(r),
        channel(g),
        channel(b),
        (alpha * 255.).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both colours opaque.
    fn met(blend: Blend, under: [u8; 3], over: [u8; 3]) -> [u8; 3] {
        let full = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let mut row = [[0.; 4]];
        lay(&mut row, &[full(under)], Blend::Normal, 1.);
        lay(&mut row, &[full(over)], blend, 1.);
        let [r, g, b, a] = finished(row[0]);
        assert_eq!(a, 255);
        [r, g, b]
    }

    #[test]
    fn each_mode_makes_the_colour_its_formula_says() {
        let (under, over) = ([200, 100, 0], [50, 100, 255]);
        for (blend, wanted) in [
            (Blend::Normal, [50, 100, 255]),
            (Blend::Darken, [50, 100, 0]),
            (Blend::Multiply, [39, 39, 0]),
            (Blend::ColourBurn, [0, 0, 0]),
            (Blend::Lighten, [200, 100, 255]),
            (Blend::Screen, [211, 161, 255]),
            (Blend::ColourDodge, [249, 165, 0]),
            (Blend::Add, [250, 200, 255]),
            (Blend::Overlay, [167, 78, 0]),
            (Blend::HardLight, [78, 78, 255]),
            (Blend::Difference, [150, 0, 255]),
        ] {
            assert_eq!(met(blend, under, over), wanted, "{blend:?}");
        }
        // Half grey changes nothing in soft light, black darkens, white lights.
        let soft = |over| met(Blend::SoftLight, [100; 3], [over; 3])[0];
        assert!(soft(0) < 60 && soft(127).abs_diff(100) <= 1 && soft(255) > 140);
        assert!(met(Blend::SoftLight, [30; 3], [255; 3])[0] > 60);
    }

    #[test]
    fn the_modes_of_colour_take_their_part_of_it() {
        let (under, over) = ([180, 90, 60], [40, 80, 200]);
        let lightness = |[r, g, b]: [u8; 3]| light([r, g, b].map(|c| f32::from(c) / 255.));
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        for blend in [Blend::Hue, Blend::Saturation, Blend::Colour] {
            assert!(
                near(lightness(met(blend, under, over)), lightness(under)),
                "{blend:?} keeps the lightness"
            );
        }
        let lit = met(Blend::Luminosity, under, over);
        assert!(near(lightness(lit), lightness(over)) && lit[0] > lit[2]);
        assert!(met(Blend::Colour, under, over)[2] > met(Blend::Colour, under, over)[0]);
        let grey = met(Blend::Saturation, under, [90; 3]);
        assert!(
            grey[0] == grey[1] && grey[1] == grey[2],
            "no colour to take"
        );
        assert_eq!(met(Blend::Hue, under, [90; 3])[0], grey[0]);
        // A colour too strong for the lightness is drawn back into the range.
        assert_eq!(met(Blend::Colour, [255; 3], [0, 0, 255]), [255; 3]);
        assert_eq!(met(Blend::Colour, [0; 3], [255, 0, 0]), [0; 3]);
    }

    #[test]
    fn alpha_and_opacity_share_the_pixel() {
        let mut row = [[0.; 4]; 3];
        let red = [255, 0, 0, 255];
        lay(&mut row, &[red, [0, 0, 0, 0], red], Blend::Normal, 1.);
        let half = [0, 0, 255, 128];
        lay(&mut row, &[half; 3], Blend::Multiply, 1.);
        assert_eq!(finished(row[0]), [127, 0, 0, 255], "over an opaque pixel");
        assert_eq!(
            finished(row[1]),
            half,
            "over a clear one it keeps its colour"
        );
        lay(&mut row[2..], &[[0, 255, 0, 255]], Blend::Normal, 0.);
        assert_eq!(finished(row[2]), [127, 0, 0, 255], "no opacity, no change");
        assert_eq!(finished([0.; 4]), [0; 4]);
    }

    #[test]
    fn every_mode_has_letters_of_its_own() {
        for blend in Blend::ALL {
            assert_eq!(Blend::of_key(&blend.key()), Some(blend));
        }
        assert_eq!(Blend::of_key(b"diss"), None);
    }
}
