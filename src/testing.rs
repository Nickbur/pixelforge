//! Helpers the tests share.

use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A folder of one test, deleted at the end.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("pixelforge-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp folder");
        Folder(dir)
    }

    /// A picture whose every pixel tells its own place, saved as `name`.
    pub fn picture(&self, name: &str, width: u32, height: u32) -> PathBuf {
        let path = self.0.join(name);
        save(&path, &coordinates(width, height));
        path
    }

    /// Wait until the folder holds `count` files. The look that finds them
    /// decides: files come and go on threads of their own, and a second look
    /// could meet one that is about to be deleted.
    #[track_caller]
    pub fn wait_for(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let there = std::fs::read_dir(&self.0).map_or(0, Iterator::count);
            if there == count {
                return;
            }
            assert!(Instant::now() < deadline, "{there} files, not {count}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Red counts columns and green counts rows, so a test can tell where a
/// pixel came from.
pub fn coordinates(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 0, 255]))
}

fn save(path: &Path, pixels: &RgbaImage) {
    let opaque = matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("jpg" | "ppm")
    );
    if opaque {
        image::DynamicImage::ImageRgba8(pixels.clone())
            .to_rgb8()
            .save(path)
            .expect("a test picture");
    } else {
        pixels.save(path).expect("a test picture");
    }
}

/// A face with two red pupils and, aside from it, a red berry.
pub fn portrait() -> RgbaImage {
    RgbaImage::from_fn(300, 200, |x, y| {
        let near = |cx: f32, cy: f32, r: f32| (x as f32 - cx).hypot(y as f32 - cy) < r;
        if near(70., 80., 6.) || near(130., 80., 6.) {
            Rgba([190, 40, 45, 255])
        } else if near(250., 60., 6.) {
            Rgba([200, 30, 40, 255])
        } else if near(100., 100., 80.) {
            Rgba([214, 164, 138, 255])
        } else {
            Rgba([60, 110, 60, 255])
        }
    })
}

/// A DNG as small as one can be: even light on a sensor with the usual
/// pattern of red, green and blue.
pub fn dng(width: u16, height: u16) -> Vec<u8> {
    let long = |tag: u16, value: u32| (tag, 4u16, 1u32, value.to_le_bytes());
    let short = |tag: u16, value: u16| {
        let [a, b] = value.to_le_bytes();
        (tag, 3u16, 1u32, [a, b, 0, 0])
    };
    const ENTRIES: u32 = 18;
    let data = 8 + 2 + ENTRIES * 12 + 4;
    let (matrix, neutral, name) = (data, data + 72, data + 96);
    let strip = data + 96 + 16;
    let bytes = u32::from(width) * u32::from(height) * 2;
    let entries = [
        long(254, 0),
        short(256, width),
        short(257, height),
        short(258, 16),
        short(259, 1),
        short(262, 32803),
        (271, 2, 16, name.to_le_bytes()),
        (272, 2, 16, name.to_le_bytes()),
        long(273, strip),
        short(274, 1),
        short(277, 1),
        short(278, height),
        long(279, bytes),
        (33421, 3, 2, [2, 0, 2, 0]),
        (33422, 1, 4, [0, 1, 1, 2]),
        (50706, 1, 4, [1, 4, 0, 0]),
        (50721, 10, 9, matrix.to_le_bytes()),
        (50728, 5, 3, neutral.to_le_bytes()),
    ];
    assert_eq!(entries.len() as u32, ENTRIES);
    let mut out = b"II*\0\x08\0\0\0".to_vec();
    out.extend((ENTRIES as u16).to_le_bytes());
    for (tag, kind, count, value) in entries {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value);
    }
    out.extend([0; 4]);
    for index in 0..9 {
        let one = if index % 4 == 0 { 1u32 } else { 0 };
        out.extend(one.to_le_bytes());
        out.extend(1u32.to_le_bytes());
    }
    out.extend([1u32, 1].map(u32::to_le_bytes).concat().repeat(3));
    out.extend(b"Pixelforge test\0");
    let light = 20_000u16.to_le_bytes();
    out.extend(light.repeat(usize::from(width) * usize::from(height)));
    out
}
