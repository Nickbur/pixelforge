//! Changes that look at one pixel at a time (spec AD-01 to AD-10, AD-14,
//! AD-17): light, colour, levels, curves and the simple effects. A change is
//! prepared once, with its tables, and then goes over every pixel.

use super::job::{Cancelled, Job};
use image::RgbaImage;
use rayon::prelude::*;

/// Settings of the Light and colour panel; every field's zero changes
/// nothing, and so does a gamma of 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    pub brightness: f32,
    pub contrast: f32,
    pub exposure: f32,
    pub gamma: f32,
    pub temperature: f32,
    pub tint: f32,
    /// 0 for all colours, then reds, yellows, greens, cyans, blues, magentas.
    pub range: usize,
    pub hue: f32,
    pub saturation: f32,
    pub lightness: f32,
    /// Shadows, midtones, highlights; red, green and blue in each.
    pub balance: [[f32; 3]; 3],
}

impl Default for Light {
    fn default() -> Self {
        Light {
            brightness: 0.,
            contrast: 0.,
            exposure: 0.,
            gamma: 1.,
            temperature: 0.,
            tint: 0.,
            range: 0,
            hue: 0.,
            saturation: 0.,
            lightness: 0.,
            balance: [[0.; 3]; 3],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub black: f32,
    pub middle: f32,
    pub white: f32,
    pub low: f32,
    pub high: f32,
}

impl Default for Levels {
    fn default() -> Self {
        Levels {
            black: 0.,
            middle: 1.,
            white: 255.,
            low: 0.,
            high: 255.,
        }
    }
}

impl Levels {
    fn at(&self, value: f32) -> f32 {
        let range = (self.white - self.black).max(1.);
        let place = ((value - self.black) / range).clamp(0., 1.);
        self.low + (self.high - self.low) * place.powf(1. / self.middle.max(0.01))
    }
}

/// A new value for every value of a channel.
pub type Table = [u8; 256];

pub fn table(change: impl Fn(f32) -> f32) -> Table {
    std::array::from_fn(|value| change(value as f32).round().clamp(0., 255.) as u8)
}

/// First the tables of each channel, then the one for all three.
#[derive(Clone, Debug, PartialEq)]
pub struct Tables(pub [Table; 3]);

impl Tables {
    pub fn same() -> Tables {
        Tables([table(|value| value); 3])
    }

    /// `all` after `each` of red, green and blue.
    pub fn joined(all: Table, each: [Table; 3]) -> Tables {
        Tables(each.map(|one| one.map(|value| all[value as usize])))
    }

    /// Levels: the setting for all channels and the one for each.
    pub fn levels(all: Levels, each: [Levels; 3]) -> Tables {
        Tables::joined(
            table(|value| all.at(value)),
            each.map(|levels| table(|value| levels.at(value))),
        )
    }

    pub fn apply(&self, pixel: [u8; 4]) -> [u8; 4] {
        let [r, g, b, a] = pixel;
        [
            self.0[0][r as usize],
            self.0[1][g as usize],
            self.0[2][b as usize],
            a,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Nothing,
    Sepia,
    Greyscale,
    Invert,
    Threshold,
    Posterize,
    Solarize,
    ReplaceHue,
}

impl Effect {
    pub const ALL: [Effect; 8] = [
        Effect::Nothing,
        Effect::Sepia,
        Effect::Greyscale,
        Effect::Invert,
        Effect::Threshold,
        Effect::Posterize,
        Effect::Solarize,
        Effect::ReplaceHue,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effects {
    pub effect: Effect,
    /// From 0 to 1.
    pub strength: f32,
    /// The hue of Replace hue, in degrees.
    pub hue: f32,
    /// How much of red, green and blue makes the grey, when it is mixed.
    pub mono: Option<[f32; 3]>,
    /// From -1, light corners, to 1, dark ones, and where they start.
    pub vignette: f32,
    pub radius: f32,
}

/// Where a part of the picture lies in the whole: a vignette on a preview has
/// to be the one the picture gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub whole: (f32, f32),
    pub corner: (f32, f32),
    /// Pixels of the picture for one of the part.
    pub step: f32,
}

impl Place {
    pub fn whole(width: u32, height: u32) -> Place {
        Place {
            whole: (width as f32, height as f32),
            corner: (0., 0.),
            step: 1.,
        }
    }
}

/// Change every pixel, told where it is.
pub fn each_pixel(
    pixels: &RgbaImage,
    job: &Job,
    change: impl Fn([u8; 4], u32, u32) -> [u8; 4] + Sync,
) -> Result<RgbaImage, Cancelled> {
    let mut out = pixels.clone();
    let width = out.width().max(1) as usize;
    out.par_chunks_mut(width * 4)
        .enumerate()
        .try_for_each(|(y, row)| {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *pixel = change(*pixel, x as u32, y as u32);
            }
            job.check()
        })?;
    Ok(out)
}

pub fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// Hue in degrees, saturation and lightness from 0 to 1.
pub fn to_hsl([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (r / 255., g / 255., b / 255.);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let range = high - low;
    let lightness = (high + low) / 2.;
    if range <= f32::EPSILON {
        return (0., 0., lightness);
    }
    let saturation = range / (1. - (2. * lightness - 1.).abs()).max(1e-6);
    let hue = if high == r {
        ((g - b) / range).rem_euclid(6.)
    } else if high == g {
        (b - r) / range + 2.
    } else {
        (r - g) / range + 4.
    };
    (hue * 60., saturation, lightness)
}

pub fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let spread = saturation * lightness.min(1. - lightness);
    [0., 8., 4.].map(|offset| {
        let k = (offset + hue / 30.).rem_euclid(12.);
        (lightness - spread * (k - 3.).min(9. - k).clamp(-1., 1.)) * 255.
    })
}

impl Light {
    /// The change as a function of a pixel, its tables made once.
    pub fn prepare(&self) -> impl Fn([u8; 4]) -> [u8; 4] + Sync + use<> {
        let light = self.clone();
        let contrast = if light.contrast >= 0. {
            1. + light.contrast / 100. * 3.
        } else {
            1. + light.contrast / 100.
        };
        let gain = 2f32.powf(light.exposure);
        let tone = move |value: f32| {
            let value = value * gain + light.brightness * 1.275;
            let value = (value - 127.5) * contrast + 127.5;
            let value = (value / 255.)
                .clamp(0., 1.)
                .powf(1. / light.gamma.max(0.01));
            value * 255.
        };
        // Warm light has more red and less blue, as in a photo at dusk.
        let warm = light.temperature / 100. * 0.35;
        let green = light.tint / 100. * 0.25;
        let gains = [1. + warm, 1. - green, 1. - warm];
        let tables = gains.map(|gain| -> [f32; 256] {
            std::array::from_fn(|value| tone(value as f32 * gain).clamp(0., 255.))
        });
        let balance = light.balance;
        let balanced = balance != [[0.; 3]; 3];
        let coloured = light.hue != 0. || light.saturation != 0. || light.lightness != 0.;
        move |[r, g, b, a]| {
            let mut colour = [
                tables[0][r as usize],
                tables[1][g as usize],
                tables[2][b as usize],
            ];
            if balanced {
                colour = balance_tones(colour, &balance);
            }
            if coloured {
                colour = light.shift(colour);
            }
            let [r, g, b] = colour.map(|value| value.round().clamp(0., 255.) as u8);
            [r, g, b, a]
        }
    }

    /// Hue, saturation and lightness, all colours or those near one hue.
    fn shift(&self, colour: [f32; 3]) -> [f32; 3] {
        let (hue, saturation, lightness) = to_hsl(colour);
        let part = match self.range {
            0 => 1.,
            range => {
                // A range is 60 degrees wide and fades out over 30 more; a
                // grey has no hue and belongs to none.
                let middle = (range - 1) as f32 * 60.;
                let away = (hue - middle + 180.).rem_euclid(360.) - 180.;
                let near = (1. - (away.abs() - 30.) / 30.).clamp(0., 1.);
                near * (saturation * 4.).min(1.)
            }
        };
        if part <= 0. {
            return colour;
        }
        let moved = self.saturation / 100. * part;
        let saturation = if moved >= 0. {
            // Strong colours gain less, so they don't clip.
            saturation + (1. - saturation) * saturation * moved * 2.
        } else {
            saturation * (1. + moved)
        };
        let moved = self.lightness / 100. * part;
        let lightness = if moved >= 0. {
            lightness + (1. - lightness) * moved
        } else {
            lightness * (1. + moved)
        };
        from_hsl(hue + self.hue * part, saturation.min(1.), lightness)
    }
}

fn balance_tones(colour: [f32; 3], balance: &[[f32; 3]; 3]) -> [f32; 3] {
    let light = luma(colour) / 255.;
    let shadows = (1. - light * 2.).clamp(0., 1.);
    let highlights = (light * 2. - 1.).clamp(0., 1.);
    let parts = [shadows, 1. - shadows - highlights, highlights];
    let moved: [f32; 3] = std::array::from_fn(|channel| {
        let shift: f32 = (0..3)
            .map(|tone| balance[tone][channel] * parts[tone])
            .sum();
        colour[channel] + shift * 0.6
    });
    // The picture keeps its light: only the colour was asked to move.
    let change = luma(colour) - luma(moved);
    moved.map(|value| value + change)
}

impl Effects {
    pub fn apply(
        &self,
        pixels: &RgbaImage,
        place: Place,
        job: &Job,
    ) -> Result<RgbaImage, Cancelled> {
        let settings = *self;
        let (across, down) = (place.whole.0 / 2., place.whole.1 / 2.);
        each_pixel(pixels, job, move |[r, g, b, a], x, y| {
            let mut colour = [r, g, b].map(f32::from);
            if let Some(parts) = settings.mono {
                let grey: f32 = colour.iter().zip(parts).map(|(c, part)| c * part).sum();
                colour = [grey.clamp(0., 255.); 3];
            }
            let changed = settings.changed(colour);
            for (old, new) in colour.iter_mut().zip(changed) {
                *old += (new - *old) * settings.strength;
            }
            if settings.vignette != 0. {
                let dx = (place.corner.0 + (x as f32 + 0.5) * place.step - across) / across;
                let dy = (place.corner.1 + (y as f32 + 0.5) * place.step - down) / down;
                let away = dx.hypot(dy) / std::f32::consts::SQRT_2;
                let part =
                    ((away - settings.radius) / (1. - settings.radius).max(0.05)).clamp(0., 1.);
                let part = part * part * (3. - 2. * part) * settings.vignette.abs();
                let corner = if settings.vignette > 0. { 0. } else { 255. };
                colour = colour.map(|value| value + (corner - value) * part);
            }
            let [r, g, b] = colour.map(|value| value.round().clamp(0., 255.) as u8);
            [r, g, b, a]
        })
    }

    fn changed(&self, colour: [f32; 3]) -> [f32; 3] {
        let [r, g, b] = colour;
        match self.effect {
            Effect::Nothing => colour,
            Effect::Sepia => [
                0.393 * r + 0.769 * g + 0.189 * b,
                0.349 * r + 0.686 * g + 0.168 * b,
                0.272 * r + 0.534 * g + 0.131 * b,
            ]
            .map(|value| value.min(255.)),
            Effect::Greyscale => [luma(colour); 3],
            Effect::Invert => colour.map(|value| 255. - value),
            Effect::Threshold => [if luma(colour) >= 128. { 255. } else { 0. }; 3],
            Effect::Posterize => colour.map(|value| (value / 255. * 4.).round() / 4. * 255.),
            Effect::Solarize => colour.map(|value| if value > 128. { 255. - value } else { value }),
            Effect::ReplaceHue => {
                let (_, saturation, lightness) = to_hsl(colour);
                from_hsl(self.hue, saturation, lightness)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auto {
    /// Each channel stretched by itself; takes a colour cast away.
    Levels,
    /// All channels stretched together; colours stay.
    Contrast,
    /// The cast removed by the greys, then the contrast.
    Colour,
}

/// The tables of an automatic correction (spec AD-10).
pub fn auto(pixels: &RgbaImage, how: Auto) -> Tables {
    let histogram = crate::picture::stats::Histogram::of(pixels);
    let channels = [&histogram.red, &histogram.green, &histogram.blue];
    // A few stray pixels must not hold the ends.
    let ends = |counts: &[u32; 256]| -> (f32, f32) {
        let total: u64 = counts.iter().map(|count| u64::from(*count)).sum();
        let stray = total / 200;
        let end = |values: &mut dyn Iterator<Item = usize>| {
            let mut seen = 0;
            for value in values {
                seen += u64::from(counts[value]);
                if seen > stray {
                    return value as f32;
                }
            }
            0.
        };
        (end(&mut (0..256)), end(&mut (0..256).rev()))
    };
    // One level has nothing to stretch between.
    let stretch = |(low, high): (f32, f32)| {
        if high <= low {
            return Tables::same().0[0];
        }
        table(|value| (value - low) / (high - low) * 255.)
    };
    let together = |tables: [Table; 3]| {
        let mut low = 255f32;
        let mut high = 0f32;
        for (counts, table) in channels.iter().zip(&tables) {
            let (a, b) = ends(counts);
            low = low.min(f32::from(table[a as usize]));
            high = high.max(f32::from(table[b as usize]));
        }
        (low, high)
    };
    match how {
        Auto::Levels => Tables(channels.map(|counts| stretch(ends(counts)))),
        Auto::Contrast => {
            let same = Tables::same().0;
            Tables([stretch(together(same)); 3])
        }
        Auto::Colour => {
            let mean = |counts: &[u32; 256]| {
                let total: f64 = counts.iter().map(|c| f64::from(*c)).sum();
                let sum: f64 = counts
                    .iter()
                    .enumerate()
                    .map(|(value, count)| value as f64 * f64::from(*count))
                    .sum();
                (sum / total.max(1.)) as f32
            };
            let means = channels.map(mean);
            let grey = means.iter().sum::<f32>() / 3.;
            // A strongly coloured subject is no cast: the gain is held.
            let even = means.map(|mean| {
                let gain = (grey / mean.max(1.)).clamp(0.7, 1.4);
                table(|value| value * gain)
            });
            Tables::joined(stretch(together(even)), even)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const ORANGE: [u8; 4] = [200, 120, 40, 255];

    fn lit(change: impl Fn(&mut Light)) -> [u8; 4] {
        let mut light = Light::default();
        change(&mut light);
        light.prepare()(ORANGE)
    }

    #[test]
    fn untouched_settings_change_nothing() {
        for value in 0..=255u8 {
            let pixel = [value, 255 - value, value / 2, 77];
            assert_eq!(Light::default().prepare()(pixel), pixel);
        }
        let same = Tables::levels(Levels::default(), [Levels::default(); 3]);
        assert_eq!(same, Tables::same());
        assert_eq!(same.apply(ORANGE), ORANGE);
    }

    #[test]
    fn light_moves_every_channel_the_way_it_says() {
        assert_eq!(lit(|l| l.brightness = 20.), [226, 146, 66, 255]);
        let strong = lit(|l| l.contrast = 50.);
        assert!(strong[0] > 250 && strong[2] < 5);
        assert_eq!(lit(|l| l.contrast = -100.), [128, 128, 128, 255]);
        assert_eq!(lit(|l| l.exposure = 1.)[2], 80);
        assert!(lit(|l| l.gamma = 2.)[1] > 150);
        let warm = lit(|l| l.temperature = 40.);
        assert!(warm[0] > 200 && warm[2] < 40);
        assert!(lit(|l| l.tint = 50.)[1] < 120);
    }

    #[test]
    fn colour_changes_reach_only_their_range() {
        assert_eq!(lit(|l| l.saturation = -100.), [120, 120, 120, 255]);
        let blue = |l: &mut Light| {
            l.range = 5;
            l.saturation = -100.;
        };
        assert_eq!(lit(blue), ORANGE, "orange is no blue");
        let yellow = |l: &mut Light| {
            l.range = 2;
            l.hue = 60.;
        };
        assert!(lit(yellow)[1] > lit(yellow)[0], "orange turned to green");
        assert!(lit(|l| l.lightness = 100.) == [255, 255, 255, 255]);
        assert!(lit(|l| l.lightness = -100.) == [0, 0, 0, 255]);
        let mut balance = Light::default();
        balance.balance[1][2] = 100.;
        let moved = balance.prepare()([128, 128, 128, 255]);
        assert!(moved[2] > 160 && moved[0] < 128);
        assert!(
            luma([moved[0], moved[1], moved[2]].map(f32::from)).round() as i32 - 128 <= 1,
            "as light as before"
        );
    }

    #[test]
    fn hsl_goes_both_ways() {
        for colour in [
            [200., 120., 40.],
            [10., 200., 190.],
            [90., 90., 90.],
            [255., 0., 127.],
        ] {
            let (h, s, l) = to_hsl(colour);
            let back = from_hsl(h, s, l);
            for (a, b) in colour.iter().zip(back) {
                assert!((a - b).abs() < 0.01, "{colour:?} {back:?}");
            }
        }
    }

    #[test]
    fn levels_stretch_between_their_points() {
        let levels = Levels {
            black: 50.,
            white: 150.,
            low: 10.,
            high: 210.,
            ..Levels::default()
        };
        let all = Tables::levels(levels, [Levels::default(); 3]);
        assert_eq!(all.apply([50, 100, 150, 9]), [10, 110, 210, 9]);
        let red = Tables::levels(
            Levels::default(),
            [levels, Levels::default(), Levels::default()],
        );
        assert_eq!(red.apply([100, 100, 100, 255]), [110, 100, 100, 255]);
    }

    fn effects(effect: Effect) -> Effects {
        Effects {
            effect,
            strength: 1.,
            hue: 240.,
            mono: None,
            vignette: 0.,
            radius: 0.7,
        }
    }

    #[test]
    fn effects_do_what_their_names_say() {
        let picture = RgbaImage::from_pixel(1, 1, Rgba(ORANGE));
        let one = |effects: Effects| {
            effects
                .apply(&picture, Place::whole(1, 1), &Job::default())
                .unwrap()
                .get_pixel(0, 0)
                .0
        };
        assert_eq!(one(effects(Effect::Nothing)), ORANGE);
        assert_eq!(one(effects(Effect::Greyscale)), [135, 135, 135, 255]);
        assert_eq!(one(effects(Effect::Invert)), [55, 135, 215, 255]);
        assert_eq!(one(effects(Effect::Threshold)), [255, 255, 255, 255]);
        assert_eq!(one(effects(Effect::Posterize)), [191, 128, 64, 255]);
        assert_eq!(one(effects(Effect::Solarize)), [55, 120, 40, 255]);
        let blue = one(effects(Effect::ReplaceHue));
        assert!(blue[2] > blue[0] && blue[2] > blue[1]);
        let sepia = one(effects(Effect::Sepia));
        assert!(sepia[0] > sepia[1] && sepia[1] > sepia[2]);
        let half = Effects {
            strength: 0.5,
            ..effects(Effect::Invert)
        };
        assert_eq!(one(half), [128, 128, 128, 255]);
        let red = Effects {
            mono: Some([1., 0., 0.]),
            ..effects(Effect::Nothing)
        };
        assert_eq!(one(red), [200, 200, 200, 255]);
    }

    #[test]
    fn a_vignette_is_the_same_on_a_part_as_on_the_whole() {
        let picture = RgbaImage::from_pixel(80, 60, Rgba(ORANGE));
        let dark = Effects {
            vignette: 1.,
            ..effects(Effect::Nothing)
        };
        let job = Job::default();
        let whole = dark.apply(&picture, Place::whole(80, 60), &job).unwrap();
        assert_eq!(whole.get_pixel(40, 30).0, ORANGE);
        assert!(whole.get_pixel(0, 0).0[0] < 10);
        let part = RgbaImage::from_pixel(20, 20, Rgba(ORANGE));
        let place = Place {
            whole: (80., 60.),
            corner: (60., 40.),
            step: 1.,
        };
        let part = dark.apply(&part, place, &job).unwrap();
        assert_eq!(part.get_pixel(19, 19), whole.get_pixel(79, 59));
        let light = Effects {
            vignette: -1.,
            ..dark
        };
        assert!(
            light
                .apply(&picture, Place::whole(80, 60), &job)
                .unwrap()
                .get_pixel(0, 0)
                .0[2]
                > 240
        );
    }

    #[test]
    fn automatic_corrections_stretch_and_take_a_cast_away() {
        let dull = RgbaImage::from_fn(100, 10, |x, _| {
            let level = 80 + x as u8 / 2;
            Rgba([level + 40, level, level, 255])
        });
        let range = |tables: &Tables, channel: usize| {
            let first = tables.apply(dull.get_pixel(0, 0).0)[channel];
            let last = tables.apply(dull.get_pixel(99, 0).0)[channel];
            (first, last)
        };
        let levels = auto(&dull, Auto::Levels);
        for channel in 0..3 {
            let (low, high) = range(&levels, channel);
            assert!(low < 8 && high > 247, "{channel}: {low} {high}");
        }
        let contrast = auto(&dull, Auto::Contrast);
        assert!(
            range(&contrast, 0).0 > range(&contrast, 1).0 + 60,
            "the cast stays"
        );
        let colour = auto(&dull, Auto::Colour);
        assert!(range(&colour, 0).0.abs_diff(range(&colour, 1).0) < 60);
        let flat = RgbaImage::from_pixel(4, 4, Rgba([90, 90, 90, 255]));
        assert_eq!(auto(&flat, Auto::Contrast), Tables::same());
    }
}
