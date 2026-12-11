//! [`crate::html`] belge modelini egui ile çizer (kilit ekranı ve paneldeki önizleme aynı kodu kullanır).
//!
//! Her şey editör sayfasının genişliğine ([`crate::html::PAGE_WIDTH`]) göre ölçeklenir: tahtada
//! duyuru editörde göründüğü oranlarla, ekranın genişliğini dolduracak kadar büyük çizilir.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Color32, ColorImage, FontFamily, FontId, Galley, Rect, Shape, Stroke, StrokeKind,
    TextFormat, TextureHandle, TextureOptions, Ui, UiBuilder,
};

use crate::html::{Align, Block, Family, Rgba, Run, TextKind};

const HAS_BOLD: u8 = 1;
const HAS_SERIF: u8 = 2;
const HAS_SERIF_BOLD: u8 = 4;
static FONTS: AtomicU8 = AtomicU8::new(0);

const BOLD: &str = "lk-bold";
const SERIF: &str = "lk-serif";
const SERIF_BOLD: &str = "lk-serif-bold";
/// Sistemin normal yazı tipi: egui'nin yazı tipinde olmayan karakterler (→, ✓, ≤ …) bundan çizilir.
const FALLBACK: &str = "lk-yedek";

fn font_candidates(kind: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        let names: &[&str] = match kind {
            BOLD => &["segoeuib.ttf", "arialbd.ttf", "tahomabd.ttf"],
            FALLBACK => &["segoeui.ttf", "arial.ttf", "tahoma.ttf"],
            SERIF => &["times.ttf", "georgia.ttf"],
            _ => &["timesbd.ttf", "georgiab.ttf"],
        };
        out.extend(names.iter().map(|n| dir.join(n)));
    }
    #[cfg(not(windows))]
    {
        let names: &[&str] = match kind {
            BOLD => &[
                "truetype/dejavu/DejaVuSans-Bold.ttf",
                "truetype/noto/NotoSans-Bold.ttf",
                "opentype/noto/NotoSans-Bold.ttf",
                "truetype/liberation2/LiberationSans-Bold.ttf",
                "truetype/liberation/LiberationSans-Bold.ttf",
                "truetype/ubuntu/Ubuntu-B.ttf",
                "TTF/DejaVuSans-Bold.ttf",
            ],
            FALLBACK => &[
                "truetype/dejavu/DejaVuSans.ttf",
                "truetype/noto/NotoSans-Regular.ttf",
                "opentype/noto/NotoSans-Regular.ttf",
                "truetype/liberation2/LiberationSans-Regular.ttf",
                "truetype/liberation/LiberationSans-Regular.ttf",
                "TTF/DejaVuSans.ttf",
            ],
            SERIF => &[
                "truetype/dejavu/DejaVuSerif.ttf",
                "truetype/liberation2/LiberationSerif-Regular.ttf",
                "truetype/liberation/LiberationSerif-Regular.ttf",
                "truetype/noto/NotoSerif-Regular.ttf",
                "TTF/DejaVuSerif.ttf",
            ],
            _ => &[
                "truetype/dejavu/DejaVuSerif-Bold.ttf",
                "truetype/liberation2/LiberationSerif-Bold.ttf",
                "truetype/liberation/LiberationSerif-Bold.ttf",
                "truetype/noto/NotoSerif-Bold.ttf",
                "TTF/DejaVuSerif-Bold.ttf",
            ],
        };
        for base in ["/usr/share/fonts", "/usr/local/share/fonts"] {
            out.extend(names.iter().map(|n| std::path::Path::new(base).join(n)));
        }
    }
    out
}

/// Sistemdeki kalın yazı tipinin baytları (ör. QR kod resimlerine ad yazmak için).
pub fn bold_font_bytes() -> Option<Vec<u8>> {
    font_candidates(BOLD).into_iter().find_map(|p| std::fs::read(p).ok())
}

/// Kalın ve tırnaklı (serif) yazı tiplerini sistemden yükler. egui'nin kendi yazı tipinin kalını
/// yoktur; bulunamazsa kalın metin normal yazı tipiyle çizilir. Sistemin normal yazı tipi de en sona
/// yedek olarak eklenir: görünüm değişmez, yalnızca egui'de olmayan karakterler (→ gibi) kutu yerine çizilir.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let mut changed = false;
    if let Some(bytes) = font_candidates(FALLBACK).into_iter().find_map(|p| std::fs::read(p).ok()) {
        defs.font_data.insert(FALLBACK.to_string(), Arc::new(egui::FontData::from_owned(bytes)));
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            defs.families.entry(fam).or_default().push(FALLBACK.to_string());
        }
        changed = true;
    }
    let fallback = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut flags = 0;
    for (name, flag) in [(BOLD, HAS_BOLD), (SERIF, HAS_SERIF), (SERIF_BOLD, HAS_SERIF_BOLD)] {
        let Some(bytes) = font_candidates(name).into_iter().find_map(|p| std::fs::read(p).ok()) else { continue };
        defs.font_data.insert(name.to_string(), Arc::new(egui::FontData::from_owned(bytes)));
        let mut chain = vec![name.to_string()];
        chain.extend(fallback.iter().cloned());
        defs.families.insert(FontFamily::Name(name.into()), chain);
        flags |= flag;
    }
    if flags != 0 || changed {
        ctx.set_fonts(defs);
    }
    FONTS.store(flags, Ordering::Relaxed);
}

fn family(f: Family, bold: bool) -> FontFamily {
    let flags = FONTS.load(Ordering::Relaxed);
    match (f, bold) {
        (Family::Mono, _) => FontFamily::Monospace,
        (Family::Serif, true) if flags & HAS_SERIF_BOLD != 0 => FontFamily::Name(SERIF_BOLD.into()),
        (Family::Serif, false) if flags & HAS_SERIF != 0 => FontFamily::Name(SERIF.into()),
        (_, true) if flags & HAS_BOLD != 0 => FontFamily::Name(BOLD.into()),
        _ => FontFamily::Proportional,
    }
}

fn color(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Çizim ayarları.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// Editördeki bir pikselin ekrandaki karşılığı (nokta)
    pub scale: f32,
    /// Normal metnin boyutu (nokta)
    pub base: f32,
    pub text: Color32,
    pub border: Color32,
}

impl Theme {
    /// `width` genişliğinde bir alan için: editör sayfası (900 px, metin 16 px) bu genişliğe ölçeklenir.
    /// `min_base`: metin bundan küçük olmaz (dar alanlarda okunabilsin).
    pub fn for_width(width: f32, min_base: f32) -> Theme {
        let scale = (width / crate::html::PAGE_WIDTH).max(0.1);
        Theme { scale, base: (16.0 * scale).max(min_base), text: Color32::from_gray(30), border: Color32::from_gray(150) }
    }
}

/// Belge çizici; gömülü resimlerin dokularını önbellekte tutar.
#[derive(Default)]
pub struct HtmlView {
    images: HashMap<u64, Option<TextureHandle>>,
}

fn image_key(src: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    h.finish()
}

fn decode_data_image(src: &str) -> Option<ColorImage> {
    let (_, data) = src.split_once("base64,")?;
    let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = crate::b64::decode(&clean)?;
    let img = image::load_from_memory(&bytes).ok()?;
    // Çok büyük resimler (bellek / doku sınırı) küçültülür.
    let img = if img.width() > 2048 || img.height() > 2048 { img.resize(2048, 2048, image::imageops::FilterType::Triangle) } else { img };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

impl HtmlView {
    /// Kullanılmayan resim dokularını bırakır (duyurular değişince çağrılır).
    pub fn clear(&mut self) {
        self.images.clear();
    }

    fn texture(&mut self, ctx: &egui::Context, src: &str) -> Option<TextureHandle> {
        let key = image_key(src);
        self.images
            .entry(key)
            .or_insert_with(|| decode_data_image(src).map(|img| ctx.load_texture(format!("duyuru-resim-{key:x}"), img, TextureOptions::LINEAR)))
            .clone()
    }

    /// Bloklar `ui`nun genişliğine çizilir.
    pub fn show(&mut self, ui: &mut Ui, blocks: &[Block], th: &Theme) {
        self.blocks(ui, blocks, th, 0);
    }

    fn blocks(&mut self, ui: &mut Ui, blocks: &[Block], th: &Theme, depth: usize) {
        for (i, b) in blocks.iter().enumerate() {
            if i > 0 {
                let gap = match b {
                    Block::Text { kind: TextKind::Heading(n), .. } => th.base * (0.9 - *n as f32 * 0.08),
                    _ => th.base * 0.45,
                };
                ui.add_space(gap);
            }
            match b {
                Block::Text { runs, align, background, kind } => self.text(ui, runs, *align, *background, *kind, th),
                Block::Image { src, width, alt, align } => self.image(ui, src, *width, alt, *align, th),
                Block::List { ordered, start, items } => self.list(ui, *ordered, *start, items, th, depth),
                Block::Table { rows, border } => self.table(ui, rows, *border, th, depth),
                Block::Rule => {
                    let w = ui.available_width();
                    let (rect, _) = ui.allocate_exact_size(vec2(w, th.base * 0.6), egui::Sense::hover());
                    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new((th.base / 12.0).max(1.0), th.border));
                }
            }
        }
    }

    fn galley(&self, ui: &Ui, runs: &[Run], align: Align, width: f32, th: &Theme, kind: TextKind) -> Arc<Galley> {
        let mut job = LayoutJob::default();
        job.wrap.max_width = width;
        job.justify = align == Align::Justify;
        job.halign = match align {
            Align::Center => egui::Align::Center,
            Align::Right => egui::Align::RIGHT,
            _ => egui::Align::LEFT,
        };
        for r in runs {
            let s = &r.style;
            let size = (th.base * s.size).clamp(4.0, 400.0);
            let c = s.color.map(color).unwrap_or(th.text);
            let line = Stroke::new((size / 14.0).max(1.0), c);
            let fam = if kind == TextKind::Pre { Family::Mono } else { s.family };
            job.append(
                &r.text,
                0.0,
                TextFormat {
                    font_id: FontId::new(size, family(fam, s.bold)),
                    color: c,
                    background: s.background.map(color).unwrap_or(Color32::TRANSPARENT),
                    italics: s.italic || kind == TextKind::Quote,
                    underline: if s.underline { line } else { Stroke::NONE },
                    strikethrough: if s.strike { line } else { Stroke::NONE },
                    line_height: Some(size * 1.3),
                    ..Default::default()
                },
            );
        }
        ui.fonts(|f| f.layout_job(job))
    }

    fn text(&mut self, ui: &mut Ui, runs: &[Run], align: Align, background: Option<Rgba>, kind: TextKind, th: &Theme) {
        let full = ui.available_width();
        let pad = if background.is_some() || kind == TextKind::Pre { th.base * 0.4 } else { 0.0 };
        let indent = if kind == TextKind::Quote { th.base * 1.2 } else { 0.0 };
        let width = (full - 2.0 * pad - indent).max(10.0);
        let galley = self.galley(ui, runs, align, width, th, kind);
        let (rect, _) = ui.allocate_exact_size(vec2(full, galley.size().y + 2.0 * pad), egui::Sense::hover());
        let painter = ui.painter();
        let bg = background.map(color).or((kind == TextKind::Pre).then(|| Color32::from_gray(240)));
        if let Some(bg) = bg {
            painter.rect_filled(rect, th.base * 0.25, bg);
        }
        if kind == TextKind::Quote {
            painter.vline(rect.left() + th.base * 0.3, rect.y_range(), Stroke::new(th.base * 0.2, th.border));
        }
        let inner = rect.shrink(pad);
        let x = match align {
            Align::Center => inner.center().x + indent / 2.0,
            Align::Right => inner.right(),
            _ => inner.left() + indent,
        };
        painter.galley(pos2(x, inner.top()), galley, th.text);
    }

    fn image(&mut self, ui: &mut Ui, src: &str, width: Option<f32>, alt: &str, align: Align, th: &Theme) {
        let full = ui.available_width();
        let Some(tex) = self.texture(ui.ctx(), src) else {
            if !alt.is_empty() {
                ui.label(egui::RichText::new(format!("[{alt}]")).size(th.base * 0.8).color(Color32::GRAY));
            }
            return;
        };
        let [iw, ih] = tex.size().map(|v| v.max(1) as f32);
        let w = (width.unwrap_or(iw) * th.scale).min(full);
        let size = vec2(w, w * ih / iw);
        let (rect, _) = ui.allocate_exact_size(vec2(full, size.y), egui::Sense::hover());
        let x = match align {
            Align::Center => rect.center().x - size.x / 2.0,
            Align::Right => rect.right() - size.x,
            _ => rect.left(),
        };
        let img = Rect::from_min_size(pos2(x, rect.top()), size);
        ui.painter().image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }

    fn list(&mut self, ui: &mut Ui, ordered: bool, start: u32, items: &[Vec<Block>], th: &Theme, depth: usize) {
        let indent = th.base * if ordered { 2.2 } else { 1.6 };
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                ui.add_space(th.base * 0.25);
            }
            let top_left = ui.cursor().min;
            let right = ui.max_rect().right();
            let marker = if ordered {
                format!("{}.", start as usize + i)
            } else {
                ["•", "–", "·"][depth.min(2)].to_string()
            };
            // Madde işaretinin boyutu maddenin ilk satırına uyar.
            let first_size = match item.first() {
                Some(Block::Text { runs, .. }) => runs.first().map(|r| r.style.size).unwrap_or(1.0),
                _ => 1.0,
            };
            let mk = ui.fonts(|f| f.layout_no_wrap(marker, FontId::new(th.base * first_size, FontFamily::Proportional), th.text));
            ui.painter().galley(pos2(top_left.x + indent - mk.size().x - th.base * 0.4, top_left.y), mk.clone(), th.text);
            let rect = Rect::from_min_max(pos2(top_left.x + indent, top_left.y), pos2(right, f32::INFINITY));
            let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
            self.blocks(&mut child, item, th, depth + 1);
            let h = child.min_rect().height().max(mk.size().y);
            ui.advance_cursor_after_rect(Rect::from_min_size(top_left, vec2(right - top_left.x, h)));
        }
    }

    fn table(&mut self, ui: &mut Ui, rows: &[Vec<crate::html::Cell>], border: bool, th: &Theme, depth: usize) {
        let cols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
        let left = ui.cursor().min.x;
        let total = ui.available_width();
        let col_w = total / cols as f32;
        let pad = th.base * 0.35;
        let stroke = Stroke::new((th.base / 16.0).max(1.0), th.border);
        let mut y = ui.cursor().min.y;
        let top = y;
        for row in rows {
            // Hücre arka planları içerikten önce çizilmeli: yer tutucu şekiller.
            let slots: Vec<_> = row.iter().map(|_| ui.painter().add(Shape::Noop)).collect();
            let mut h: f32 = th.base * 1.3;
            for (ci, cell) in row.iter().enumerate() {
                let rect = Rect::from_min_max(pos2(left + ci as f32 * col_w + pad, y + pad), pos2(left + (ci + 1) as f32 * col_w - pad, f32::INFINITY));
                let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
                self.blocks(&mut child, &cell.blocks, th, depth + 1);
                h = h.max(child.min_rect().height());
            }
            let row_h = h + 2.0 * pad;
            for (ci, cell) in row.iter().enumerate() {
                let r = Rect::from_min_size(pos2(left + ci as f32 * col_w, y), vec2(col_w, row_h));
                let fill = cell.background.map(color).or(cell.header.then(|| Color32::from_gray(235)));
                if let Some(fill) = fill {
                    ui.painter().set(slots[ci], Shape::rect_filled(r, 0.0, fill));
                }
                if border {
                    ui.painter().rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
                }
            }
            y += row_h;
        }
        ui.advance_cursor_after_rect(Rect::from_min_max(pos2(left, top), pos2(left + total, y)));
    }
}
