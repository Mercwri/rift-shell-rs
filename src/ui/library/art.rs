//! Card art: rendering cached images, and fetching missing art from the URL
//! in the card data (Riot's CDN).
//!
//! Terminals that speak the kitty graphics protocol (Ghostty, kitty) get the
//! art at full resolution; everywhere else it's drawn with half-block
//! characters. Text laid over the art always uses half-blocks, since it
//! needs the art's colours in each cell.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use image::{DynamicImage, RgbaImage, imageops::FilterType};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect, Size};
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};

use crate::ui::theme;

/// The terminal's image support, found once at startup by [`init_graphics`].
/// Unset (tests, `RIFT_GRAPHICS=off`, or no kitty graphics) means half-blocks.
static GRAPHICS: OnceLock<Picker> = OnceLock::new();

/// Asks the terminal whether it can show images. Call after entering raw
/// mode and before reading any events: the answer comes back on stdin.
///
/// Only the kitty protocol is used. Its images sit in the cells as Unicode
/// placeholders, so floats drawn over the art and redraws behave like text;
/// sixel and iTerm2 images don't survive ratatui's partial redraws.
/// `RIFT_GRAPHICS=off` keeps half-blocks.
pub fn init_graphics() {
    if std::env::var("RIFT_GRAPHICS")
        .is_ok_and(|v| matches!(v.as_str(), "off" | "0" | "halfblocks"))
    {
        return;
    }
    if let Ok(picker) = Picker::from_query_stdio()
        && picker.protocol_type() == ProtocolType::Kitty
    {
        let _ = GRAPHICS.set(picker);
    }
}

/// A cell's height over its width: 2 for half-blocks' square sub-pixels,
/// or the font's real shape when images are shown.
fn cell_aspect() -> f64 {
    GRAPHICS.get().map_or(2.0, |p| {
        let f = p.font_size();
        if f.width == 0 {
            2.0
        } else {
            f64::from(f.height) / f64::from(f.width)
        }
    })
}

/// The character dimensions of the art frame.
///
/// A trading card is 63×88 mm. In half-block terminal coordinates each cell
/// holds 2 square sub-pixels, giving H/W ≈ 0.698 (with images shown, the
/// font's own cell shape is used). The art fills `frame_w` and derives its
/// height from the ratio; if that exceeds `max_h` both axes shrink
/// proportionally so the card shape is preserved. Landscape cards
/// (battlefields) are 88×63.
pub fn art_dims(frame_w: i32, max_h: i32, landscape: bool) -> (i32, i32) {
    dims_for(frame_w, max_h, landscape, cell_aspect())
}

fn dims_for(frame_w: i32, max_h: i32, landscape: bool, aspect: f64) -> (i32, i32) {
    let (w_mm, h_mm) = if landscape {
        (88.0, 63.0)
    } else {
        (63.0, 88.0)
    };
    let mut art_w = frame_w;
    let mut art_h = ((f64::from(art_w) * h_mm / w_mm / aspect + 0.5) as i32).max(1);
    if max_h > 0 && art_h > max_h {
        art_h = max_h;
        art_w = ((f64::from(art_h) * w_mm / h_mm * aspect + 0.5) as i32).max(1);
    }
    (art_w, art_h)
}

/// Decoded+resized images keyed by "path:WxH". Only successful loads are
/// stored, so art that arrives on disk later is picked up on the next render.
static ART_CACHE: LazyLock<Mutex<HashMap<String, Arc<RgbaImage>>>> =
    LazyLock::new(Default::default);

/// Decodes any supported image at `path`, sniffing the format from its
/// contents rather than trusting the file name.
pub fn decode_image(path: &Path) -> Option<DynamicImage> {
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
}

fn resized_art(path: &Path, w: u32, h: u32) -> Option<Arc<RgbaImage>> {
    let key = format!("{}:{w}x{h}", path.display());
    let mut cache = ART_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(img) = cache.get(&key) {
        return Some(img.clone());
    }
    let src = decode_image(path)?;
    let img = Arc::new(image::imageops::resize(
        &src.to_rgba8(),
        w,
        h,
        FilterType::Triangle,
    ));
    cache.insert(key, img.clone());
    Some(img)
}

/// Encoded images keyed like [`ART_CACHE`]. Each holds the image ready to
/// send, which is sent to the terminal on its first draw only.
static GRAPHIC_CACHE: LazyLock<Mutex<HashMap<String, Arc<Protocol>>>> =
    LazyLock::new(Default::default);

/// Encoded images kept before the cache starts over; each is a few MB.
const GRAPHIC_CACHE_MAX: usize = 48;

/// The art at `path` encoded to fill `w`×`h` cells, or `None` when the
/// terminal shows no images or the art isn't on disk.
fn graphic(path: &Path, w: u16, h: u16) -> Option<Arc<Protocol>> {
    let picker = GRAPHICS.get()?;
    let key = format!("{}:{w}x{h}", path.display());
    let mut cache = GRAPHIC_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = cache.get(&key) {
        return Some(p.clone());
    }
    let src = decode_image(path)?;
    // Scale here with a smooth filter, to the largest size that fits the
    // cells, so the protocol has nothing left to resize.
    let font = picker.font_size();
    let (max_w, max_h) = (
        u32::from(w) * u32::from(font.width),
        u32::from(h) * u32::from(font.height),
    );
    let scale =
        (f64::from(max_w) / f64::from(src.width())).min(f64::from(max_h) / f64::from(src.height()));
    let (pw, ph) = (
        ((f64::from(src.width()) * scale) as u32).clamp(1, max_w.max(1)),
        ((f64::from(src.height()) * scale) as u32).clamp(1, max_h.max(1)),
    );
    let img = src.resize_exact(pw, ph, FilterType::Triangle);
    let proto = picker
        .new_protocol(img, Size::new(w, h), Resize::Fit(None))
        .ok()?;
    if cache.len() >= GRAPHIC_CACHE_MAX {
        cache.clear();
    }
    let proto = Arc::new(proto);
    cache.insert(key, proto.clone());
    Some(proto)
}

/// Draws the card art at the top-left of `area`, `frame_w` cells wide and at
/// most `max_h` rows tall (0 = no cap), as an image where the terminal
/// shows them. Falls back to a placeholder box when the image is absent.
/// Returns the rows used.
pub fn render_art_frame(
    frame: &mut Frame,
    area: Rect,
    image_path: Option<&Path>,
    frame_w: i32,
    max_h: i32,
    landscape: bool,
) -> u16 {
    let (art_w, art_h) = art_dims(frame_w, max_h, landscape);
    let rect = Rect::new(area.x, area.y, art_w as u16, art_h as u16).intersection(area);
    if let Some(proto) = image_path.and_then(|p| graphic(p, rect.width, rect.height)) {
        frame.render_widget(Image::new(&proto).allow_clipping(true), rect);
        return art_h as u16;
    }
    render_halfblocks(frame, rect, image_path, (art_w, art_h))
}

/// Like [`render_art_frame`], but always in half-blocks, for art that text
/// is laid over with [`scrim`] and [`overlay_line`].
pub fn render_art_cells(
    frame: &mut Frame,
    area: Rect,
    image_path: Option<&Path>,
    frame_w: i32,
    max_h: i32,
    landscape: bool,
) -> u16 {
    let (art_w, art_h) = art_dims(frame_w, max_h, landscape);
    let rect = Rect::new(area.x, area.y, art_w as u16, art_h as u16).intersection(area);
    render_halfblocks(frame, rect, image_path, (art_w, art_h))
}

fn render_halfblocks(
    frame: &mut Frame,
    rect: Rect,
    image_path: Option<&Path>,
    (art_w, art_h): (i32, i32),
) -> u16 {
    // Half-blocks: 2 sub-pixel rows per character cell.
    let img = image_path.and_then(|p| resized_art(p, art_w as u32, art_h as u32 * 2));
    match img {
        Some(img) => {
            let buf = frame.buffer_mut();
            for row in 0..rect.height {
                for col in 0..rect.width {
                    let top = pixel(&img, col.into(), u32::from(row) * 2);
                    let bottom = pixel(&img, col.into(), u32::from(row) * 2 + 1);
                    buf[(rect.x + col, rect.y + row)]
                        .set_char('▀')
                        .set_fg(top)
                        .set_bg(bottom);
                }
            }
        }
        None => render_placeholder(frame, rect),
    }
    art_h as u16
}

/// A pixel's colour premultiplied by its alpha (transparent → black).
fn pixel(img: &RgbaImage, x: u32, y: u32) -> Color {
    let [r, g, b, a] = img.get_pixel(x, y).0;
    let premul = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
    Color::Rgb(premul(r), premul(g), premul(b))
}

/// How much of the art's brightness shows through behind overlaid text.
const SCRIM: f32 = 0.28;

/// Darkens the art in `rect` so text laid over it reads, keeping the
/// half-block detail.
pub fn scrim(buf: &mut Buffer, rect: Rect) {
    let rect = rect.intersection(buf.area);
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            let cell = &mut buf[(x, y)];
            let (fg, bg) = (darken(cell.fg), darken(cell.bg));
            cell.set_fg(fg).set_bg(bg);
        }
    }
}

/// Writes `line` over the art at `x, y`, at most `max_w` cells wide. Each
/// cell it covers is first flattened to the darkened average of its two
/// half-pixels, so the glyphs sit on the art's own colours. Cells already
/// under a [`scrim`] are averaged without darkening again.
pub fn overlay_line(buf: &mut Buffer, x: u16, y: u16, max_w: u16, line: &Line, scrimmed: bool) {
    let w = (line.width() as u16).min(max_w);
    let rect = Rect::new(x, y, w, 1).intersection(buf.area);
    for cx in rect.left()..rect.right() {
        let cell = &mut buf[(cx, y)];
        let mut bg = average(cell.fg, cell.bg);
        if !scrimmed {
            bg = darken(bg);
        }
        cell.set_symbol(" ").set_bg(bg);
    }
    if !rect.is_empty() {
        buf.set_line(rect.x, rect.y, line, rect.width);
    }
}

fn rgb(c: Color) -> (f32, f32, f32) {
    match c {
        Color::Rgb(r, g, b) => (f32::from(r), f32::from(g), f32::from(b)),
        _ => rgb(theme::BG_DARK),
    }
}

fn darken(c: Color) -> Color {
    let (r, g, b) = rgb(c);
    Color::Rgb((r * SCRIM) as u8, (g * SCRIM) as u8, (b * SCRIM) as u8)
}

fn average(a: Color, b: Color) -> Color {
    let ((r1, g1, b1), (r2, g2, b2)) = (rgb(a), rgb(b));
    Color::Rgb(
        ((r1 + r2) / 2.0) as u8,
        ((g1 + g2) / 2.0) as u8,
        ((b1 + b2) / 2.0) as u8,
    )
}

/// A bordered box the size of the art frame.
fn render_placeholder(frame: &mut Frame, rect: Rect) {
    let block = Block::bordered()
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::new().fg(theme::FG_GUTTER))
        .style(Style::new().fg(theme::COMMENT));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height > 0 {
        let mid = Rect::new(inner.x, inner.y + (inner.height - 1) / 2, inner.width, 1);
        frame.render_widget(Paragraph::new("no image").alignment(Alignment::Center), mid);
    }
}

/// The file name a card's art is cached under: the last segment of its
/// image URL, without the query, e.g. "15ed…b81-744x1039.png". Riot names
/// images by content hash, so new art gets a new name.
pub fn local_name(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let name = path.rsplit('/').next()?;
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then(|| name.to_string())
}

/// Fetches `url` and writes it atomically to `local_path`, creating the
/// images directory if needed.
pub fn download_art(local_path: &Path, url: &str) -> Result<()> {
    let dir = local_path
        .parent()
        .context("image path has no parent directory")?;
    std::fs::create_dir_all(dir)?;

    let resp = ureq::get(url)
        .call()
        .with_context(|| format!("fetch {url}"))?;
    if resp.status() != 200 {
        bail!("HTTP {} for {url}", resp.status().as_u16());
    }

    // Write to a temp file then rename so we never leave a partial file.
    let tmp = dir.join(format!("art-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        std::io::copy(&mut resp.into_body().into_reader(), &mut file)?;
        file.flush()?;
        drop(file);
        std::fs::rename(&tmp, local_path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_names() {
        assert_eq!(
            local_name(
                "https://cmsassets.rgpub.io/sanity/images/dsfx7636/game_data_live/15ed971e-744x1039.png?accountingTag=RB"
            )
            .as_deref(),
            Some("15ed971e-744x1039.png")
        );
        assert_eq!(local_name("https://example.invalid/dir/").as_deref(), None);
        assert_eq!(local_name("https://example.invalid/..").as_deref(), None);
        assert_eq!(
            local_name("https://example.invalid/a b.png").as_deref(),
            None
        );
    }

    #[test]
    fn dims_keep_card_ratio() {
        assert_eq!(dims_for(40, 0, false, 2.0), (40, 28));
        assert_eq!(dims_for(40, 14, false, 2.0), (20, 14));
        assert_eq!(dims_for(40, 0, true, 2.0), (40, 14));
        // A taller font needs fewer rows for the same width.
        assert_eq!(dims_for(40, 0, false, 2.5), (40, 22));
    }
}
