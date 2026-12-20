//! How far the mouse wheel was turned, in notches. The window tells it in
//! lines, and how many of those make a notch is a setting of the system.

/// Thirds of a notch add up to a little less than a whole one.
const ROUNDING: f32 = 0.01;

/// Adds up the parts of a notch that fine wheels and the touchpads of Windows
/// send.
#[derive(Default)]
pub(super) struct Notches {
    rest: f32,
}

impl Notches {
    /// The whole notches that `lines` completes: up is above zero.
    pub fn turn(&mut self, lines: f32) -> i32 {
        self.add(in_notches(lines))
    }

    fn add(&mut self, turned: f32) -> i32 {
        // A wheel turned back begins anew.
        if self.rest * turned < 0. {
            self.rest = 0.;
        }
        self.rest += turned;
        let whole = (self.rest + self.rest.signum() * ROUNDING).trunc();
        self.rest -= whole;
        whole as i32
    }
}

#[cfg(windows)]
pub(super) fn in_notches(lines: f32) -> f32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
    };

    let mut notch = 3_u32;
    // SAFETY: the answer to this question is one number.
    unsafe {
        SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut notch).cast(), 0);
    }
    lines / notch.max(1) as f32
}

/// macOS counts lines by the speed of the wheel, from a tenth to many for the
/// same notch, so each of its events is one.
#[cfg(not(windows))]
pub(super) fn in_notches(lines: f32) -> f32 {
    if lines == 0. { 0. } else { lines.signum() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_notch_add_up_to_whole_ones() {
        let mut notches = Notches::default();
        let turned = |notches: &mut Notches, parts: &[f32]| {
            parts.iter().map(|part| notches.add(*part)).sum::<i32>()
        };
        assert_eq!(turned(&mut notches, &[1., 1., -1.]), 1);
        assert_eq!(turned(&mut notches, &[3.]), 3, "a fast spin");
        assert_eq!(turned(&mut notches, &[0.125; 7]), 0);
        assert_eq!(turned(&mut notches, &[0.125]), 1);
        assert_eq!(turned(&mut notches, &[-1. / 3.; 6]), -2);
        assert_eq!(turned(&mut notches, &[0.9, -0.2, -0.7]), 0, "turned back");
        assert_eq!(turned(&mut notches, &[-0.1, 0.]), -1);
    }

    #[test]
    fn a_notch_of_the_system_is_one() {
        let notch = 1. / in_notches(1.);
        assert_eq!(Notches::default().turn(notch), 1);
        assert_eq!(Notches::default().turn(-notch), -1);
        assert_eq!(Notches::default().turn(0.), 0);
    }
}
