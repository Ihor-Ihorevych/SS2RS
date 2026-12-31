//! Text drawing with `glyphon` and the embedded Inter font.

use glyphon::cosmic_text::{Align, fontdb};
use glyphon::{
    Attrs, Buffer, Cache, Color as GlyphColor, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};
use ss2_ui::{Canvas, Color, TextAlign, TextRun};

use crate::{PixelRect, RenderError};

const INTER: &[u8] = include_bytes!("../assets/Inter-Regular.ttf");

/// Wide enough that placeholder labels never wrap.
const BOX_WIDTH: f32 = 1400.0;

/// The width of the box a run is laid out in, canvas units.
fn box_width(run: &TextRun) -> f32 {
    run.wrap.unwrap_or(BOX_WIDTH)
}

fn glyph_color(color: Color) -> GlyphColor {
    let [r, g, b, a] = color.0.map(|c| (c * 255.0).round() as u8);
    GlyphColor::rgba(r, g, b, a)
}

/// The embedded font and nothing else: no system font scan, so output is the same on every machine.
fn fonts() -> FontSystem {
    let mut db = fontdb::Database::new();
    db.load_font_data(INTER.to_vec());
    FontSystem::new_with_locale_and_db("en-US".to_string(), db)
}

/// Pixels per canvas unit of `run`'s box: a line that is not wrapped has room for letters lifted to `min_px`; a
/// wrapped one keeps the width it was given.
fn fit(run: &TextRun, scale: f32, min_px: f32) -> f32 {
    if run.wrap.is_none() && run.size > 0.0 {
        scale.max(min_px / run.size)
    } else {
        scale
    }
}

/// `run` shaped at `scale` pixels per canvas unit: its box, its wrapping and the colours of its spans.
fn lay_out(font_system: &mut FontSystem, run: &TextRun, scale: f32, min_px: f32) -> Buffer {
    let attrs = Attrs::new().family(Family::Name("Inter"));
    let px = (run.size * scale).max(min_px);
    let mut buffer = Buffer::new(font_system, Metrics::new(px, px * 1.25));
    // A wrapped run takes as many lines as it needs.
    let height = run.wrap.is_none().then_some(px * 2.0);
    buffer.set_size(Some(box_width(run) * fit(run, scale, min_px)), height);
    let align = match run.align {
        TextAlign::Left => None,
        TextAlign::Center => Some(Align::Center),
        TextAlign::Right => Some(Align::Right),
    };
    if run.spans.is_empty() {
        buffer.set_text(&run.text, &attrs, Shaping::Advanced, align);
    } else {
        let pieces = run
            .pieces()
            .map(|(text, color)| (text, attrs.clone().color(glyph_color(color))));
        buffer.set_rich_text(pieces, &attrs, Shaping::Advanced, align);
    }
    buffer.shape_until_scroll(font_system, false);
    buffer
}

/// How wide `text` is drawn in a run of `size`, in canvas units: its longest line, not wrapped (T10-203). It loads the font each
/// time: for a test or a tool, not for a frame.
#[must_use]
pub fn text_width(text: &str, size: f32) -> f32 {
    let mut font_system = fonts();
    let attrs = Attrs::new().family(Family::Name("Inter"));
    let mut buffer = Buffer::new(&mut font_system, Metrics::new(size, size * 1.25));
    buffer.set_size(None, None);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut font_system, false);
    let lines = buffer.layout_runs().map(|run| run.line_w);
    lines.fold(0.0, f32::max)
}

/// Draws text with glyphon. Each batch of text of a frame has its own `TextRenderer` (glyphon draws everything a
/// renderer has prepared in one call, so text between two other draws needs a renderer of its own); they share
/// one glyph atlas.
pub(crate) struct TextPainter {
    font_system: FontSystem,
    swash: SwashCache,
    viewport: Viewport,
    atlas: TextAtlas,
    renderers: Vec<TextRenderer>,
    /// The lowest line of text, pixels (T10-057b); 0 is none.
    pub(crate) min_px: f32,
}

impl TextPainter {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let font_system = fonts();
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let atlas = TextAtlas::new(device, queue, &cache, format);
        Self {
            font_system,
            swash: SwashCache::new(),
            viewport,
            atlas,
            renderers: Vec::new(),
            min_px: 0.0,
        }
    }

    /// Tell glyphon how large the target of the coming batches is.
    pub(crate) fn begin(&mut self, queue: &wgpu::Queue, size: (u32, u32)) {
        self.viewport.update(
            queue,
            Resolution {
                width: size.0,
                height: size.1,
            },
        );
    }

    /// Lay out `texts` and put their glyphs on the renderer number `slot` (made when it is first used).
    /// Glyphs outside `clip` (a pixel rectangle; the whole target when `None`) are not drawn.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        slot: usize,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        canvas: &Canvas,
        texts: &[&TextRun],
        clip: Option<PixelRect>,
    ) -> Result<(), RenderError> {
        while self.renderers.len() <= slot {
            self.renderers.push(TextRenderer::new(
                &mut self.atlas,
                device,
                wgpu::MultisampleState::default(),
                None,
            ));
        }
        let bounds = match clip {
            Some(r) => TextBounds {
                left: r.x as i32,
                top: r.y as i32,
                right: (r.x + r.w) as i32,
                bottom: (r.y + r.h) as i32,
            },
            None => TextBounds {
                left: 0,
                top: 0,
                right: size.0 as i32,
                bottom: size.1 as i32,
            },
        };
        let scale = canvas.scale;
        let min_px = self.min_px;
        let mut buffers = Vec::with_capacity(texts.len());
        for run in texts {
            buffers.push(lay_out(&mut self.font_system, run, scale, min_px));
        }
        let areas: Vec<TextArea<'_>> = buffers
            .iter()
            .zip(texts)
            .map(|(buffer, run)| {
                let p = canvas.to_screen(run.pos);
                let width = box_width(run) * fit(run, scale, min_px);
                let left = match run.align {
                    TextAlign::Left => p.x,
                    TextAlign::Center => p.x - width / 2.0,
                    TextAlign::Right => p.x - width,
                };
                TextArea {
                    buffer,
                    left,
                    top: p.y,
                    scale: 1.0,
                    bounds,
                    default_color: glyph_color(run.color),
                    custom_glyphs: &[],
                }
            })
            .collect();
        self.renderers[slot]
            .prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                areas,
                &mut self.swash,
            )
            .map_err(|e| RenderError::Device(format!("text prepare: {e}")))
    }

    /// Draw what renderer `slot` prepared.
    pub(crate) fn render<'pass>(
        &'pass self,
        slot: usize,
        pass: &mut wgpu::RenderPass<'pass>,
    ) -> Result<(), RenderError> {
        self.renderers[slot]
            .render(&self.atlas, &self.viewport, pass)
            .map_err(|e| RenderError::Device(format!("text render: {e}")))
    }

    pub(crate) fn trim(&mut self) {
        self.atlas.trim();
    }
}

#[cfg(test)]
mod tests {
    use ss2_ui::{TextSpan, Vec2};

    use super::*;

    fn run(text: &str, wrap: Option<f32>) -> TextRun {
        TextRun {
            pos: Vec2 { x: 0.0, y: 0.0 },
            text: text.to_owned().into(),
            size: 20.0,
            color: Color([1.0; 4]),
            align: TextAlign::Left,
            wrap,
            spans: Vec::new(),
        }
    }

    #[test]
    fn small_text_is_lifted_to_the_floor_and_its_line_gets_the_room() {
        let lifted = lay_out(&mut fonts(), &run("Loading", None), 0.5, 24.0);
        assert_eq!(lifted.metrics().font_size, 24.0);
        assert_eq!(lifted.layout_runs().count(), 1);
        let plain = lay_out(&mut fonts(), &run("Loading", None), 0.5, 0.0);
        assert_eq!(plain.metrics().font_size, 10.0);
    }

    /// The width of every line, in the order they stand.
    fn lines(run: &TextRun) -> Vec<f32> {
        let buffer = lay_out(&mut fonts(), run, 1.0, 0.0);
        buffer.layout_runs().map(|line| line.line_w).collect()
    }

    #[test]
    fn a_wrapped_run_breaks_into_lines_no_wider_than_asked_and_an_unwrapped_one_does_not() {
        let text = "one two three four five six seven eight nine ten eleven twelve";
        assert_eq!(lines(&run(text, None)).len(), 1);
        let wrapped = lines(&run(text, Some(120.0)));
        assert!(wrapped.len() > 3, "lines are kept: {wrapped:?}");
        assert!(wrapped.iter().all(|&w| w <= 120.0), "{wrapped:?}");
    }

    #[test]
    fn a_span_colours_its_glyphs_and_no_others() {
        let red = Color([1.0, 0.0, 0.0, 1.0]);
        let mut run = run("ab cd", None);
        run.spans = vec![TextSpan {
            range: 3..5,
            color: red,
        }];
        let buffer = lay_out(&mut fonts(), &run, 1.0, 0.0);
        for line in buffer.layout_runs() {
            for g in line.glyphs {
                let own = if g.start >= 3 { red } else { run.color };
                assert_eq!(g.color_opt, Some(glyph_color(own)), "byte {}", g.start);
            }
        }
    }

    #[test]
    fn the_embedded_font_has_cyrillic_and_the_accented_latin_letters() {
        let letters: String = ('А'..='я')
            .chain("ЁёҐґЄєІіЇїЎў".chars())
            .chain("ÀÂÄÇÉÈÊËÎÏÔÖÙÛÜŸŒÆØÅàâäçéèêëîïôöùûüÿœæøåß".chars())
            .chain("ÁÍÑÓÚáíñóúÃÕãõÌÒìò¿¡".chars())
            .chain("ĄĆĘŁŃŚŹŻąćęłńśźżČĎĚŇŘŠŤŮŽčďěňřšťůžŐŰőűĞİŞğışÝý".chars())
            .chain("«»„“”‘’–—…№€".chars())
            .collect();
        let buffer = lay_out(&mut fonts(), &run(&letters, Some(400.0)), 1.0, 0.0);
        for line in buffer.layout_runs() {
            for g in line.glyphs {
                let letter = &line.text[g.start..g.end];
                assert_ne!(g.glyph_id, 0, "no glyph for {letter:?}");
            }
        }
    }
}
