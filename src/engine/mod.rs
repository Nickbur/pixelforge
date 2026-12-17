//! What changes pixels: selections, painting, filters, warps and the history
//! that takes changes back. Nothing here touches the window.

pub mod ai;
pub mod blend;
pub mod fill;
pub mod filter;
pub mod float;
pub mod history;
pub mod job;
pub mod layers;
pub mod mask;
pub mod original;
pub mod paint;
pub mod palette;
pub mod plane;
pub mod recipe;
pub mod sample;
pub mod shapes;
pub mod tone;
pub mod warp;

pub use job::Cancelled;

/// A rectangle of whole pixels inside a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn whole(width: u32, height: u32) -> Area {
        Area {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// The part of a rectangle that lies inside a picture of `size`; `None`
    /// when they don't meet.
    pub fn clipped(left: i64, top: i64, right: i64, bottom: i64, size: (u32, u32)) -> Option<Area> {
        let left = left.clamp(0, i64::from(size.0));
        let right = right.clamp(0, i64::from(size.0));
        let top = top.clamp(0, i64::from(size.1));
        let bottom = bottom.clamp(0, i64::from(size.1));
        (left < right && top < bottom).then(|| Area {
            x: left as u32,
            y: top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        })
    }

    pub fn right(&self) -> u32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> u32 {
        self.y + self.height
    }

    /// The same place on the picture halved `times` over.
    pub fn halved(&self, times: usize) -> Area {
        let (x, y) = (self.x >> times, self.y >> times);
        let end = |end: u32| end.div_ceil(1 << times);
        Area {
            x,
            y,
            width: end(self.right()) - x,
            height: end(self.bottom()) - y,
        }
    }

    /// What both cover.
    pub fn shared(self, other: Area) -> Option<Area> {
        let (left, top) = (self.x.max(other.x), self.y.max(other.y));
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (left < right && top < bottom).then(|| Area {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// The smallest rectangle that holds both.
    pub fn union(self, other: Area) -> Area {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Area {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Area;

    #[test]
    fn areas_are_clipped_to_the_picture_and_joined() {
        let area = Area::clipped(-5, 2, 4, 50, (10, 20)).unwrap();
        assert_eq!((area.x, area.y, area.right(), area.bottom()), (0, 2, 4, 20));
        assert_eq!(Area::clipped(12, 0, 15, 5, (10, 20)), None);
        let other = Area::clipped(6, 0, 8, 3, (10, 20)).unwrap();
        let both = area.union(other);
        assert_eq!((both.x, both.y, both.width, both.height), (0, 0, 8, 20));
        assert_eq!(area.shared(other), None);
        assert_eq!(both.shared(other), Some(other));
        let half = other.halved(1);
        assert_eq!((half.x, half.y, half.width, half.height), (3, 0, 1, 2));
        assert_eq!(
            Area::whole(3, 4).union(Area::whole(3, 4)),
            Area::whole(3, 4)
        );
    }
}
