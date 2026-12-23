//! The open picture: its pixels, its frames or pages, and what is known about
//! the file. Nothing here touches the window.

pub mod colour;
#[cfg(test)]
mod damaged_tests;
pub mod decode;
pub mod details;
pub mod edit;
pub mod encode;
pub mod exif;
pub mod folder;
pub mod heif;
pub mod jpeg_xl;
pub mod lossless;
pub mod native;
pub mod old;
pub mod packet;
pub mod psd;
pub mod psd_layers;
pub mod raw;
pub mod stats;
pub mod tags;
pub mod tiles;

use crate::engine::layers::Stack;
use colour::Profile;
use details::Details;
use encode::Stamp;
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What several frames in one file mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Still,
    /// GIF, APNG or WebP, played in time (spec VW-06).
    Animation,
    /// A TIFF with pages, turned by hand (spec VW-07).
    Pages,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub pixels: Arc<RgbaImage>,
    /// How long an animation holds this frame.
    pub delay: Duration,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub path: PathBuf,
    /// The format's name as people write it: "JPEG", "WebP".
    pub format: &'static str,
    pub kind: Kind,
    pub frames: Vec<Frame>,
    /// The layers of a PSD, when they look like the picture next to them.
    pub layers: Option<Stack>,
    /// The file holds more about its layers than is kept here: groups, masks,
    /// effects, or layers that can't be shown at all. Saving over it loses
    /// that.
    pub simplified: bool,
    /// The file's colours are deeper than the 8 bits a channel kept here, in
    /// printing inks or Lab, or come with saved selections: saving over it
    /// keeps only what is shown.
    pub reduced: bool,
    pub file_size: u64,
    pub has_alpha: bool,
    /// What the file says about the picture, to go into the saved one.
    pub details: Details,
    /// The colours the pixels are kept in, when they are not sRGB.
    pub profile: Option<Arc<Profile>>,
    /// The file as it was read.
    pub stamp: Option<Stamp>,
    /// The sides of a JPEG's blocks.
    pub block: Option<(u32, u32)>,
}

impl Picture {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// What the Info panel lists: the camera's fields, then those people fill
    /// in, where EXIF didn't have them.
    pub fn rows(&self) -> Vec<(String, String)> {
        let mut rows = self
            .details
            .exif
            .as_deref()
            .map(exif::rows)
            .unwrap_or_default();
        for row in self.details.rows() {
            if !rows.iter().any(|(name, _)| *name == row.0) {
                rows.push(row);
            }
        }
        rows
    }
}

/// A file size the way file managers write it.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_sizes_read_like_a_file_manager() {
        assert_eq!(human_size(900), "900 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(25_794_970), "24.6 MB");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
