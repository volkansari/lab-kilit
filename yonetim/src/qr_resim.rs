//! Mobil anahtar QR kodlarının resimleri: QR kodun altında öğretmenin adı yazar. Tüm anahtarların
//! resimleri tek bir ZIP dosyası olarak indirilir; dosya adları öğretmen adlarıdır, aynı adlar
//! numaralanır ("Ali Veli.png", "Ali Veli (2).png").
//!
//! Yazı, egui'nin zaten kullandığı ab_glyph ile çizilir. ZIP sıkıştırmasız (PNG zaten sıkıştırılmıştır)
//! ve UTF-8 dosya adlıdır; ek kütüphane gerekmez.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};

/// QR modülünün piksel boyu ve QR standardının istediği beyaz kenar (modül)
const SCALE: u32 = 10;
const QUIET: u32 = 4;

fn font() -> Option<FontVec> {
    if let Some(f) = lab_common::html_view::bold_font_bytes().and_then(|b| FontVec::try_from_vec(b).ok()) {
        return Some(f);
    }
    // Sistemde kalın yazı tipi yoksa egui'nin gömülü yazı tipi
    let defs = eframe::egui::FontDefinitions::default();
    let data = defs.font_data.get("Ubuntu-Light")?;
    FontVec::try_from_vec(data.font.to_vec()).ok()
}

/// Metnin verilen yazı boyundaki genişliği (piksel)
fn text_width(font: &FontVec, size: f32, text: &str) -> f32 {
    let f = font.as_scaled(PxScale::from(size));
    let mut w = 0.0;
    let mut prev = None;
    for c in text.chars() {
        let id = f.glyph_id(c);
        if let Some(p) = prev {
            w += f.kern(p, id);
        }
        w += f.h_advance(id);
        prev = Some(id);
    }
    w
}

/// Metni (x, taban çizgisi y) noktasından başlayarak siyah çizer.
fn draw_text(img: &mut RgbaImage, font: &FontVec, size: f32, x: f32, baseline: f32, text: &str) {
    let f = font.as_scaled(PxScale::from(size));
    let mut pen = x;
    let mut prev = None;
    for c in text.chars() {
        let id = f.glyph_id(c);
        if let Some(p) = prev {
            pen += f.kern(p, id);
        }
        let glyph = id.with_scale_and_position(PxScale::from(size), ab_glyph::point(pen, baseline));
        pen += f.h_advance(id);
        prev = Some(id);
        let Some(outline) = font.outline_glyph(glyph) else { continue };
        let b = outline.px_bounds();
        outline.draw(|gx, gy, cov| {
            let (px, py) = (b.min.x as i64 + gx as i64, b.min.y as i64 + gy as i64);
            if px < 0 || py < 0 || px >= img.width() as i64 || py >= img.height() as i64 {
                return;
            }
            let p = img.get_pixel_mut(px as u32, py as u32);
            let v = (p[0] as f32 * (1.0 - cov.clamp(0.0, 1.0))) as u8;
            *p = Rgba([v, v, v, 255]);
        });
    }
}

/// Yazı alanına sığan en büyük yazı boyu; en küçük boyda da sığmazsa ad "…" ile kısaltılır.
fn fit(font: &FontVec, width: f32, max: f32, min: f32, name: &str) -> (f32, String) {
    let mut size = max;
    while size > min && text_width(font, size, name) > width {
        size -= 1.0;
    }
    if text_width(font, size, name) <= width {
        return (size, name.to_string());
    }
    let mut chars: Vec<char> = name.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let s = format!("{}…", chars.iter().collect::<String>().trim_end());
        if text_width(font, size, &s) <= width {
            return (size, s);
        }
    }
    (size, String::new())
}

/// QR kod ve altında öğretmenin adı (beyaz zemin).
pub fn card(uri: &str, teacher: &str) -> Option<RgbaImage> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(uri, EcLevel::M).ok()?;
    let n = code.width() as u32;
    let colors = code.to_colors();
    let side = (n + 2 * QUIET) * SCALE;
    let name = teacher.trim();
    let font = font();
    let max_size = (side as f32 * 0.085).round();
    let text_h = if name.is_empty() || font.is_none() { 0 } else { (max_size * 1.9) as u32 };
    let mut img = RgbaImage::from_pixel(side, side + text_h, Rgba([255, 255, 255, 255]));
    for y in 0..n {
        for x in 0..n {
            if colors[(y * n + x) as usize] == Color::Dark {
                for dy in 0..SCALE {
                    for dx in 0..SCALE {
                        img.put_pixel((x + QUIET) * SCALE + dx, (y + QUIET) * SCALE + dy, Rgba([0, 0, 0, 255]));
                    }
                }
            }
        }
    }
    if let (Some(font), true) = (font.as_ref(), text_h > 0) {
        // Yazı QR kodun kenar boşluğuyla aynı hizada başlar ve biter.
        let margin = (QUIET * SCALE) as f32;
        let (size, shown) = fit(font, side as f32 - 2.0 * margin, max_size, 12.0, name);
        let w = text_width(font, size, &shown);
        let f = font.as_scaled(PxScale::from(size));
        // QR'ın alt kenar boşluğunun bir kısmını yazıya katar: ad koda yakın durur.
        let top = side as f32 - margin * 0.5;
        let baseline = top + (text_h as f32 + margin * 0.5 - (f.ascent() - f.descent())) / 2.0 + f.ascent();
        draw_text(&mut img, font, size, (side as f32 - w) / 2.0, baseline, &shown);
    }
    Some(img)
}

pub fn png_bytes(img: &RgbaImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Öğretmen adlarından dosya adları: geçersiz karakterler atılır, aynı adlar (büyük / küçük harf
/// fark etmeden) numaralanır: "Ali.png", "Ali (2).png", "Ali (3).png".
pub fn file_names(teachers: &[String], ext: &str) -> Vec<String> {
    let mut used = std::collections::HashSet::new();
    teachers
        .iter()
        .map(|t| {
            // Ad bir yol gibi bölünmesin: / ve \\ tireye çevrilir.
            let t = t.trim().replace(['/', '\\'], "-");
            let mut base = if t.chars().any(|c| c.is_alphanumeric()) { lab_common::transfer::sanitize_file_name(&t) } else { String::new() };
            if base.is_empty() {
                base = "Anahtar".into();
            }
            let mut name = format!("{base}.{ext}");
            let mut i = 2;
            while !used.insert(name.to_lowercase()) {
                name = format!("{base} ({i}).{ext}");
                i += 1;
            }
            name
        })
        .collect()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Sıkıştırmasız (stored) ZIP; dosya adları UTF-8 (genel amaçlı bayrak 11).
pub fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let now = chrono::Local::now().naive_local();
    use chrono::{Datelike, Timelike};
    let dos_time = ((now.hour() << 11) | (now.minute() << 5) | (now.second() / 2)) as u16;
    let dos_date = (((now.year().max(1980) - 1980) as u32) << 9 | now.month() << 5 | now.day()) as u16;
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32(data);
        let offset = out.len() as u32;
        let header = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes()); // oluşturan sürüm
            }
            h.extend_from_slice(&20u16.to_le_bytes()); // gereken sürüm
            h.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 ad
            h.extend_from_slice(&0u16.to_le_bytes()); // sıkıştırma yok
            h.extend_from_slice(&dos_time.to_le_bytes());
            h.extend_from_slice(&dos_date.to_le_bytes());
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // ek alan
            if central {
                h.extend_from_slice(&0u16.to_le_bytes()); // açıklama
                h.extend_from_slice(&0u16.to_le_bytes()); // disk
                h.extend_from_slice(&0u16.to_le_bytes()); // iç öznitelik
                h.extend_from_slice(&0u32.to_le_bytes()); // dış öznitelik
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(header(0x0403_4b50, false));
        out.extend_from_slice(data);
        central.extend(header(0x0201_4b50, true));
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend(central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]); // disk numaraları
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_names_are_numbered() {
        let t: Vec<String> = ["Ali Veli", "Ayşe", "ali veli", "Ali Veli", "a/b", " "].iter().map(|s| s.to_string()).collect();
        let n = file_names(&t, "png");
        assert_eq!(n[0], "Ali Veli.png");
        assert_eq!(n[1], "Ayşe.png");
        assert_eq!(n[2], "ali veli (2).png");
        assert_eq!(n[3], "Ali Veli (3).png");
        assert_eq!(n[4], "a-b.png");
        assert_eq!(n[5], "Anahtar.png");
    }

    #[test]
    fn crc_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn card_has_name_area_and_zip_is_readable() {
        let img = card("otpauth://totp/Lab%20Kilit:Ay%C5%9Fe?secret=ABCDEFGHJKLMNPQR", "Ayşe Yılmaz Öztürk").unwrap();
        assert!(img.height() > img.width(), "adın yazısı için QR'ın altında yer olmalı");
        // Yazı alanında koyu piksel var (ad çizildi).
        let dark = (img.width()..img.height()).count() > 0
            && (img.width()..img.height()).any(|y| (0..img.width()).any(|x| img.get_pixel(x, y)[0] < 100));
        assert!(dark);
        let png = png_bytes(&img).unwrap();
        assert!(image::load_from_memory(&png).is_ok());
        let z = zip(&[("Ayşe.png".into(), png.clone()), ("Ayşe (2).png".into(), png)]);
        assert_eq!(&z[..4], b"PK\x03\x04");
        assert_eq!(&z[z.len() - 22..z.len() - 18], b"PK\x05\x06");
        // Sayımlar: 2 dosya
        assert_eq!(u16::from_le_bytes([z[z.len() - 12], z[z.len() - 11]]), 2);
    }
}
