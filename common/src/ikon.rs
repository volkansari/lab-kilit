//! Uygulama simgesi (pencere simgesi olarak kullanılır).
//! Kaynak: `assets/ikon/ciz.ps1` ile çizilen PNG dosyaları.

/// 256x256 PNG simge
pub const PNG_256: &[u8] = include_bytes!("../../assets/ikon/lab-kilit-256.png");

/// Simgeyi RGBA piksellere çözer: (rgba, genişlik, yükseklik).
pub fn rgba() -> Option<(Vec<u8>, u32, u32)> {
    let mut dec = png::Decoder::new(PNG_256);
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((rgba, info.width, info.height))
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_icon() {
        let (rgba, w, h) = super::rgba().expect("simge çözülemedi");
        assert_eq!((w, h), (256, 256));
        assert_eq!(rgba.len(), 256 * 256 * 4);
        // Köşe şeffaf, orta opak
        assert_eq!(rgba[3], 0);
        let mid = ((128 * 256) + 128) * 4;
        assert_eq!(rgba[mid + 3], 255);
    }
}
