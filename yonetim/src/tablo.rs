//! Excel (.xlsx), CSV ve metin dosyasından öğretmen adlarını okur (toplu mobil anahtar oluşturma).
//!
//! .xlsx bir ZIP içindeki XML dosyalarıdır: ilk çalışma sayfası ve paylaşılan metinler okunur.
//! Ad sütunu başlıktan bulunur ("Ad Soyad", "Adı Soyadı", "Öğretmen", ayrı "Ad" + "Soyad" sütunları);
//! başlık yoksa ilk dolu sütun alınır. Eski .xls (ikili biçim) okunmaz: Excel'de .xlsx ya da CSV
//! olarak kaydedilmelidir.

use std::path::Path;

/// Okunacak dosyanın en büyük boyu ve açılmış bir ZIP girdisinin en büyük boyu
const MAX_FILE: u64 = 20 * 1024 * 1024;
const MAX_ENTRY: usize = 50 * 1024 * 1024;

/// Dosyayı satırlara (hücre metinleri) çevirir.
pub fn read_rows(path: &Path) -> Result<Vec<Vec<String>>, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("Dosya okunamadı: {e}"))?.len();
    if size > MAX_FILE {
        return Err("Dosya çok büyük (en fazla 20 MB).".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Dosya okunamadı: {e}"))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    if bytes.starts_with(b"PK") {
        return xlsx_rows(&bytes);
    }
    if ext == "xls" || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err("Eski Excel biçimi (.xls) okunamıyor. Dosyayı Excel'de \"Farklı Kaydet → Excel Çalışma Kitabı (.xlsx)\" ya da CSV olarak kaydedin.".into());
    }
    Ok(csv_rows(&decode_text(&bytes)))
}

/// UTF-8 (BOM'lu ya da değil) ya da UTF-16; değilse Windows-1254 (Türkçe) sayılır.
fn decode_text(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        let le = b[0] == 0xFF;
        let units: Vec<u16> = b[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    // Windows-1254: ASCII dışındaki Türkçe harfler
    b.iter()
        .map(|&c| match c {
            0xD0 => 'Ğ',
            0xF0 => 'ğ',
            0xDD => 'İ',
            0xFD => 'ı',
            0xDE => 'Ş',
            0xFE => 'ş',
            0x80 => '€',
            c => c as char, // Latin-1 ile aynı (Ç, Ö, Ü, ç, ö, ü)
        })
        .collect()
}

/// CSV / metin: ayırıcı (; , sekme) ilk satırdan seçilir; tırnaklı alanlar desteklenir.
pub fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let sep = [';', '\t', ','].into_iter().max_by_key(|c| first.matches(*c).count()).filter(|c| first.contains(*c));
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c if Some(c) == sep && !quoted => row.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

// ---------------------------------------------------------------- .xlsx

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}
fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

/// ZIP girdileri: (ad, açılmış içerik getirici)
fn zip_entries(b: &[u8]) -> Result<Vec<(String, usize, usize, usize)>, String> {
    let bad = || "Dosya bozuk ya da Excel dosyası değil.".to_string();
    // Merkezi dizinin sonu (sondaki açıklama en fazla 64 KB)
    let start = b.len().saturating_sub(22 + 65535);
    let eocd = (start..b.len().saturating_sub(21)).rev().find(|&i| b[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(bad)?;
    let count = u16_at(b, eocd + 10).ok_or_else(bad)?;
    let mut p = u32_at(b, eocd + 16).ok_or_else(bad)?;
    let mut out = Vec::new();
    for _ in 0..count {
        if b.get(p..p + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
            return Err(bad());
        }
        let method = u16_at(b, p + 10).ok_or_else(bad)?;
        let csize = u32_at(b, p + 20).ok_or_else(bad)?;
        let (n, e, c) = (u16_at(b, p + 28).ok_or_else(bad)?, u16_at(b, p + 30).ok_or_else(bad)?, u16_at(b, p + 32).ok_or_else(bad)?);
        let local = u32_at(b, p + 42).ok_or_else(bad)?;
        let name = String::from_utf8_lossy(b.get(p + 46..p + 46 + n).ok_or_else(bad)?).into_owned();
        out.push((name, method, csize, local));
        p += 46 + n + e + c;
    }
    Ok(out)
}

fn zip_read(b: &[u8], entry: &(String, usize, usize, usize)) -> Result<Vec<u8>, String> {
    let bad = || format!("Excel dosyasındaki {} okunamadı.", entry.0);
    let (_, method, csize, local) = *entry;
    if b.get(local..local + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
        return Err(bad());
    }
    let data_at = local + 30 + u16_at(b, local + 26).ok_or_else(bad)? + u16_at(b, local + 28).ok_or_else(bad)?;
    let data = b.get(data_at..data_at + csize).ok_or_else(bad)?;
    match method {
        0 => Ok(data.to_vec()),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_ENTRY).map_err(|_| bad()),
        _ => Err(bad()),
    }
}

/// `<tag ...>içerik</tag>` parçaları (iç içe aynı etiket olmayan basit XML için)
fn elements<'a>(xml: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        // "<t" ararken "<tr" gibi etiketleri atla
        if !after.starts_with(['>', ' ', '/', '\t', '\r', '\n']) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let attrs = &after[..gt];
        if attrs.ends_with('/') {
            out.push((attrs, ""));
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push((attrs, &body[..end]));
        rest = &body[end + close.len()..];
    }
    out
}

fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let i = format!(" {attrs}").find(&key)?;
    let v = &attrs[i + key.len() - 1..];
    v.find('"').map(|e| &v[..e])
}

/// Hücrenin metni: <t> parçalarının birleşimi (zengin metin)
fn text_of(xml: &str) -> String {
    let parts = elements(xml, "t");
    let s: String = if parts.is_empty() { xml.to_string() } else { parts.iter().map(|(_, t)| *t).collect() };
    lab_common::html::decode_entities(&s)
}

/// "BC12" -> 54 (sıfırdan sütun numarası)
fn column_of(r: &str) -> Option<usize> {
    let letters: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() {
        return None;
    }
    Some(letters.chars().fold(0usize, |n, c| n * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1)) - 1)
}

fn xlsx_rows(b: &[u8]) -> Result<Vec<Vec<String>>, String> {
    let entries = zip_entries(b)?;
    let find = |name: &str| entries.iter().find(|e| e.0.eq_ignore_ascii_case(name));
    let shared: Vec<String> = match find("xl/sharedStrings.xml") {
        Some(e) => {
            let xml = String::from_utf8_lossy(&zip_read(b, e)?).into_owned();
            elements(&xml, "si").iter().map(|(_, body)| text_of(body)).collect()
        }
        None => Vec::new(),
    };
    // İlk çalışma sayfası (sheet1; yoksa numarası en küçük olan)
    let sheet = entries
        .iter()
        .filter(|e| e.0.starts_with("xl/worksheets/") && e.0.ends_with(".xml"))
        .min_by_key(|e| e.0.trim_start_matches("xl/worksheets/sheet").trim_end_matches(".xml").parse::<u32>().unwrap_or(u32::MAX))
        .ok_or("Excel dosyasında çalışma sayfası bulunamadı.")?;
    let xml = String::from_utf8_lossy(&zip_read(b, sheet)?).into_owned();
    let mut rows = Vec::new();
    for (_, row) in elements(&xml, "row") {
        let mut cells: Vec<String> = Vec::new();
        for (attrs, body) in elements(row, "c") {
            let value = match attr(attrs, "t") {
                Some("s") => elements(body, "v").first().and_then(|(_, v)| v.trim().parse::<usize>().ok()).and_then(|i| shared.get(i).cloned()).unwrap_or_default(),
                Some("inlineStr") => text_of(body),
                _ => elements(body, "v").first().map(|(_, v)| lab_common::html::decode_entities(v)).unwrap_or_default(),
            };
            let col = attr(attrs, "r").and_then(column_of).unwrap_or(cells.len());
            if col > 1000 {
                continue;
            }
            if cells.len() <= col {
                cells.resize(col + 1, String::new());
            }
            cells[col] = value;
        }
        rows.push(cells);
    }
    Ok(rows)
}

// ---------------------------------------------------------------- Adlar

fn norm(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| match c {
            'İ' | 'I' | 'ı' => 'i',
            'Ö' | 'ö' => 'o',
            'Ü' | 'ü' => 'u',
            'Ş' | 'ş' => 's',
            'Ç' | 'ç' => 'c',
            'Ğ' | 'ğ' => 'g',
            c => c.to_ascii_lowercase(),
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Satırlardan öğretmen adları. Başlık satırı tanınırsa ad sütunu ondan seçilir ve atlanır.
pub fn teacher_names(rows: &[Vec<String>]) -> Vec<String> {
    let rows: Vec<&Vec<String>> = rows.iter().filter(|r| r.iter().any(|c| !c.trim().is_empty())).collect();
    let Some(first) = rows.first() else { return Vec::new() };
    let heads: Vec<String> = first.iter().map(|c| norm(c)).collect();
    let pos = |names: &[&str]| heads.iter().position(|h| names.contains(&h.as_str()));
    let full = pos(&["adsoyad", "adisoyadi", "adisoyad", "adsoyadi", "isimsoyisim", "isim", "ogretmen", "ogretmenadi", "ogretmenadisoyadi", "ogretmenadsoyad", "adivesoyadi", "name", "fullname"]);
    let first_name = pos(&["ad", "adi"]);
    let last_name = pos(&["soyad", "soyadi", "soyisim"]);
    let (cols, skip): (Vec<usize>, usize) = match (full, first_name, last_name) {
        (Some(c), _, _) => (vec![c], 1),
        (None, Some(a), Some(s)) => (vec![a, s], 1),
        (None, Some(a), None) => (vec![a], 1),
        _ => {
            // Başlık yok: en çok dolu hücresi olan sütun (sıra numarası gibi sayılar sayılmaz)
            let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
            let best = (0..width)
                .max_by_key(|&i| {
                    let n = rows.iter().filter(|r| r.get(i).is_some_and(|c| !c.trim().is_empty() && c.trim().parse::<f64>().is_err())).count();
                    (n, usize::MAX - i)
                })
                .unwrap_or(0);
            (vec![best], 0)
        }
    };
    rows.iter()
        .skip(skip)
        .filter_map(|r| {
            let name = cols.iter().filter_map(|&c| r.get(c)).map(|c| c.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|c| !c.is_empty()).collect::<Vec<_>>().join(" ");
            let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
            (!name.is_empty() && name.parse::<f64>().is_err()).then_some(name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_with_header_and_quotes() {
        let rows = csv_rows("Sıra;Adı Soyadı;Branş\r\n1;Ayşe Yılmaz;Matematik\r\n2;\"Öztürk; Ali\";Fizik\r\n\r\n3;  Can   Ece ;Kimya");
        assert_eq!(teacher_names(&rows), vec!["Ayşe Yılmaz", "Öztürk; Ali", "Can Ece"]);
    }

    #[test]
    fn separate_first_and_last_name_columns() {
        let rows = csv_rows("Ad,Soyad\nAyşe,Yılmaz\nİsmail,Şen\n");
        assert_eq!(teacher_names(&rows), vec!["Ayşe Yılmaz", "İsmail Şen"]);
    }

    #[test]
    fn plain_list_without_header() {
        let rows = csv_rows("Ayşe Yılmaz\nAli Can\n");
        assert_eq!(teacher_names(&rows), vec!["Ayşe Yılmaz", "Ali Can"]);
        // Başlıksız; ilk sütun sıra numarası
        let rows = csv_rows("1,Ayşe\n2,Ali\n");
        assert_eq!(teacher_names(&rows), vec!["Ayşe", "Ali"]);
    }

    #[test]
    fn windows_1254_text() {
        let b = [0x41, 0x79, 0xFE, 0x65, 0x0A, 0xDD, 0x73, 0x6D, 0x61, 0x69, 0x6C];
        assert_eq!(decode_text(&b), "Ayşe\nİsmail");
    }

    /// Excel'in yazdığı biçimde (sıkıştırılmış XML) küçük bir .xlsx
    #[test]
    fn reads_xlsx() {
        fn deflate(s: &str) -> Vec<u8> {
            miniz_oxide::deflate::compress_to_vec(s.as_bytes(), 6)
        }
        let shared = r#"<?xml version="1.0"?><sst xmlns="x" count="4"><si><t>Adı Soyadı</t></si><si><t>Ayşe Yılmaz</t></si><si><r><t>Ali </t></r><r><t xml:space="preserve">&amp; Can</t></r></si><si><t>Branş</t></si></sst>"#;
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1" t="s"><v>0</v></c><c r="C1" t="s"><v>3</v></c></row><row r="2"><c r="B2" t="s"><v>1</v></c></row><row r="3"><c r="B3" t="s"><v>2</v></c></row><row r="4"><c r="B4" t="inlineStr"><is><t>Zeynep Kaya</t></is></c></row></sheetData></worksheet>"#;
        // Sıkıştırılmış girdilerle ZIP (yerel başlık + merkezi dizin)
        let files = [("xl/sharedStrings.xml", deflate(shared), shared.len()), ("xl/worksheets/sheet1.xml", deflate(sheet), sheet.len())];
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data, raw) in &files {
            let off = out.len() as u32;
            let h = |sig: u32, central: bool| {
                let mut v = sig.to_le_bytes().to_vec();
                if central {
                    v.extend(20u16.to_le_bytes());
                }
                v.extend(20u16.to_le_bytes());
                v.extend(0u16.to_le_bytes());
                v.extend(8u16.to_le_bytes());
                v.extend([0u8; 8]); // zaman, tarih, crc (okurken bakılmaz)
                v.extend((data.len() as u32).to_le_bytes());
                v.extend((*raw as u32).to_le_bytes());
                v.extend((name.len() as u16).to_le_bytes());
                v.extend(0u16.to_le_bytes());
                if central {
                    v.extend([0u8; 6]); // açıklama, disk, iç öznitelik
                    v.extend(0u32.to_le_bytes());
                    v.extend(off.to_le_bytes());
                }
                v.extend(name.as_bytes());
                v
            };
            let local = h(0x0403_4b50, false);
            let central = h(0x0201_4b50, true);
            out.extend(local);
            out.extend(data);
            cd.extend(central);
        }
        let cd_off = out.len() as u32;
        let cd_len = cd.len() as u32;
        out.extend(cd);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend(2u16.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(cd_len.to_le_bytes());
        out.extend(cd_off.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        let rows = xlsx_rows(&out).unwrap();
        assert_eq!(teacher_names(&rows), vec!["Ayşe Yılmaz", "Ali & Can", "Zeynep Kaya"]);
        // Paneldeki ZIP yazıcısıyla yazılan (sıkıştırmasız) dosya da okunur.
        let z = crate::qr_resim::zip(&[("xl/worksheets/sheet1.xml".into(), sheet.as_bytes().to_vec())]);
        assert_eq!(teacher_names(&xlsx_rows(&z).unwrap()), vec!["Zeynep Kaya"]);
    }
}
