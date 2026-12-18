//! The histogram (spec VW-08): the channels over each other or one by one, and
//! in numbers what the pointer rests on.

use super::controls::plain;
use super::theme::{hsla, palette, tabular_numbers};
use super::tools::HISTOGRAM;
use super::{Track, Workbench};
use crate::picture::stats::{self, Histogram};
use gpui_kit::*;

const BARS: usize = 64;

/// How many values of a channel a bar stands for.
const VALUES: usize = 256 / BARS;

const CHANNELS: [(&str, u32); 3] = [("R", 0xE0604F), ("G", 0x62A85A), ("B", 0x4F8FCB)];

/// A share of the pixels as written: what is there at all is never "0.0%".
fn percent(share: f64) -> String {
    if share > 0. && share < 0.1 {
        "<0.1%".to_string()
    } else {
        format!("{share:.1}%")
    }
}

/// The line under the graph. `only` is a place in the choice of the channel, 0
/// for all; `bar` is the one under the pointer.
fn words(histogram: &Histogram, only: usize, bar: Option<usize>) -> String {
    let channels = histogram.channels();
    let each = |number: &dyn Fn(&[u32; 256]) -> String| {
        let parts = CHANNELS.iter().zip(channels);
        let parts = parts.map(|((name, _), channel)| format!("{name} {}", number(channel)));
        parts.collect::<Vec<_>>().join(", ")
    };
    let Some((mean, median)) = stats::middle(channels[only.saturating_sub(1)]) else {
        return "No visible pixels".to_string();
    };
    let Some(bar) = bar else {
        return match only {
            0 => {
                let mean = |channel: &[u32; 256]| {
                    let middle = stats::middle(channel);
                    middle.map_or(String::new(), |(mean, _)| format!("{mean:.0}"))
                };
                format!("Mean: {}", each(&mean))
            }
            _ => format!("Mean {mean:.0}, median {median}"),
        };
    };
    let (low, high) = (bar * VALUES, bar * VALUES + VALUES - 1);
    let share = |channel: &[u32; 256]| percent(stats::share(channel, low..=high));
    match only {
        0 => format!("{low}-{high}: {}", each(&share)),
        one => format!("{low}-{high}: {} of the pixels", share(channels[one - 1])),
    }
}

impl Workbench {
    /// The channels as bars over each other, from dark to light, or `only` one
    /// of them; `marked` is the bar under the pointer.
    pub(super) fn histogram(
        &self,
        height: f32,
        only: usize,
        marked: Option<usize>,
        cx: &App,
    ) -> Div {
        let p = palette(cx);
        let channels = self.document().map(|document| {
            // Levels change the active layer, so they show what it has.
            let own = document.layer_histogram.as_ref().filter(|_| !self.info);
            let channels = own.unwrap_or(&document.histogram).channels();
            let drawn = channels.into_iter().zip(CHANNELS).enumerate();
            drawn
                .filter(|(index, _)| only == 0 || only == index + 1)
                .map(|(_, (channel, (_, colour)))| (Histogram::bars(channel, BARS), colour))
                .collect::<Vec<_>>()
        });
        div()
            .w_full()
            .h(px(height))
            .bg(hsla(p.display))
            .border_1()
            .border_color(hsla(p.line))
            .children(channels.map(|channels| {
                canvas(
                    |_, _, _| {},
                    move |area, _, window, _| {
                        let width = area.size.width / BARS as f32;
                        let bar = |index: usize, tall: Pixels| {
                            Bounds::new(
                                point(area.left() + width * index as f32, area.bottom() - tall),
                                size(width, tall),
                            )
                        };
                        if let Some(index) = marked {
                            let column = bar(index, area.size.height);
                            window.paint_quad(fill(column, hsla(p.selected)));
                        }
                        for (bars, colour) in &channels {
                            for (index, level) in bars.iter().enumerate() {
                                let tall = area.size.height * *level;
                                window
                                    .paint_quad(fill(bar(index, tall), hsla(*colour).opacity(0.5)));
                            }
                        }
                    },
                )
                .size_full()
            }))
    }

    /// The histogram of Info, with its choice of the channel and the numbers.
    pub(super) fn histogram_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let only = self.values.index("info.channel");
        let numbers = self
            .document()
            .map(|document| words(&document.histogram, only, self.bar));
        let view = cx.entity();
        let place = canvas(
            |_, _, _| {},
            move |area, _, _, cx| {
                view.update(cx, |this, _| {
                    let track = Track {
                        bounds: area,
                        scale: plain(0., 1., ""),
                    };
                    this.tracks.insert("histogram", track);
                });
            },
        );
        let graph = div()
            .id("histogram")
            .debug_selector(|| "histogram".to_string())
            .relative()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let bar = this.bar_at(event.position);
                if this.bar != bar {
                    this.bar = bar;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !*inside && this.bar.take().is_some() {
                    cx.notify();
                }
            }))
            .child(self.histogram(72., only, self.bar, cx))
            .child(place.absolute().size_full());
        self.section(&HISTOGRAM, window, cx)
            .child(graph)
            .children(numbers.map(|numbers| {
                div()
                    .text_size(px(11.))
                    .text_color(hsla(p.muted))
                    .font_features(tabular_numbers())
                    .child(numbers)
            }))
    }

    fn bar_at(&self, position: Point<Pixels>) -> Option<usize> {
        let area = self.tracks.get("histogram")?.bounds;
        let part = (position.x - area.left()) / area.size.width;
        (0. ..1.)
            .contains(&part)
            .then_some((part * BARS as f32) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::words;
    use crate::picture::stats::Histogram;
    use image::{Rgba, RgbaImage};

    #[test]
    fn the_numbers_are_of_the_channel_and_the_bar() {
        let mut pixels = RgbaImage::from_pixel(100, 30, Rgba([200, 10, 0, 255]));
        pixels.put_pixel(0, 0, Rgba([97, 10, 0, 255]));
        let histogram = Histogram::of(&pixels);
        assert_eq!(words(&histogram, 0, None), "Mean: R 200, G 10, B 0");
        assert_eq!(words(&histogram, 1, None), "Mean 200, median 200");
        assert_eq!(
            words(&histogram, 0, Some(2)),
            "8-11: R 0.0%, G 100.0%, B 0.0%"
        );
        assert_eq!(words(&histogram, 1, Some(24)), "96-99: <0.1% of the pixels");
        let clear = Histogram::of(&RgbaImage::new(4, 4));
        assert_eq!(words(&clear, 0, Some(3)), "No visible pixels");
    }
}
