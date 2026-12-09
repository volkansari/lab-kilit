//! Duyurular için güvenli HTML alt kümesi.
//!
//! Yönetim panelindeki görsel editörün ürettiği (ya da yapıştırılan) HTML burada çözülür:
//! - [`sanitize`]: yalnızca izin verilen etiket, öznitelik ve CSS özelliklerini bırakır. `script`,
//!   `style`, `iframe` vb. içerikleriyle atılır; `on*` öznitelikleri ve `javascript:` bağlantıları
//!   kalmaz. Panel duyuruyu kaydederken bunu uygular.
//! - [`parse`]: HTML'i kilit ekranının çizdiği belge modeline ([`Block`]) çevirir. Kilit ekranı bir
//!   tarayıcı değildir; betik çalıştırmaz, dış kaynak (http resmi, yazı tipi) indirmez. Resimler
//!   duyurunun içine gömülü (`data:image/...;base64,`) olmalıdır.
//! - [`to_text`]: düz metin karşılığı (eski istemciler ve mobil uygulama bunu gösterir).
//!
//! Desteklenenler: başlıklar (h1-h6), paragraf, kalın / italik / altı ve üstü çizili, yazı rengi,
//! arka plan rengi, yazı boyutu, yazı tipi (sans / serif / mono), hizalama, listeler (iç içe),
//! tablolar, resimler, bağlantılar, yatay çizgi, alıntı ve kod blokları.

use std::fmt::Write as _;

/// Kaydedilen bir duyurunun HTML'i en fazla bu kadar bayt olabilir (gömülü resimler dahil).
pub const MAX_HTML_BYTES: usize = 3 * 1024 * 1024;

// ---------------------------------------------------------------- DOM

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// İçi boş (kapanış etiketi olmayan) etiketler.
const VOID: &[&str] = &[
    "br", "hr", "img", "meta", "link", "input", "col", "area", "base", "wbr", "source", "embed", "param", "track",
    "keygen",
];

/// İçerikleriyle birlikte atılan etiketler.
const DROP: &[&str] = &[
    "script", "style", "head", "title", "noscript", "iframe", "frame", "frameset", "object", "embed", "applet",
    "template", "svg", "math", "canvas", "video", "audio", "select", "textarea", "button", "input", "option", "link",
    "meta", "base",
];

/// İçeriği HTML olarak çözülmeyen (sonuna kadar düz metin) etiketler.
const RAW_TEXT: &[&str] = &["script", "style", "textarea", "title", "noscript", "iframe", "xmp", "noembed", "noframes"];

/// Korunan etiketler. Bunların dışındakiler (ör. `form`, `section`, `o:p`) kaldırılır, içerikleri kalır.
const ALLOWED: &[&str] = &[
    "p", "div", "span", "br", "hr", "h1", "h2", "h3", "h4", "h5", "h6", "b", "strong", "i", "em", "u", "ins", "s",
    "strike", "del", "sub", "sup", "small", "big", "font", "a", "ul", "ol", "li", "table", "thead", "tbody", "tfoot",
    "tr", "td", "th", "caption", "img", "blockquote", "pre", "code", "center", "mark",
];

const BLOCK: &[&str] = &[
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "table", "blockquote", "pre", "hr", "center",
    "section", "article", "header", "footer", "nav", "aside", "main", "figure", "figcaption", "address", "dl", "dt",
    "dd", "caption", "tr", "td", "th", "thead", "tbody", "tfoot",
];

fn is(tag: &str, list: &[&str]) -> bool {
    list.contains(&tag)
}

/// HTML karakter varlıklarını (`&amp;`, `&#305;`, `&#x131;` ...) çözer.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace() || c == '<').map(|e| e + 1);
        let decoded = end.filter(|&e| rest.as_bytes().get(e) == Some(&b';')).and_then(|e| {
            let name = &rest[1..e];
            let ch = if let Some(num) = name.strip_prefix('#') {
                let v = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    num.parse::<u32>().ok()
                };
                v.and_then(char::from_u32).filter(|c| *c != '\0').map(|c| c.to_string())
            } else {
                named_entity(name).map(|c| c.to_string())
            };
            ch.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push_str(&c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "laquo" => "«",
        "raquo" => "»",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "bull" => "•",
        "middot" => "·",
        "euro" => "€",
        "deg" => "°",
        "times" => "×",
        "divide" => "÷",
        "ccedil" => "ç",
        "Ccedil" => "Ç",
        "ouml" => "ö",
        "Ouml" => "Ö",
        "uuml" => "ü",
        "Uuml" => "Ü",
        "scedil" => "ş",
        "Scedil" => "Ş",
        "gbreve" => "ğ",
        "Gbreve" => "Ğ",
        "inodot" | "imath" => "ı",
        "Idot" => "İ",
        _ => return None,
    })
}

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            c => out.push(c),
        }
    }
}

fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

/// Metni HTML içinde güvenle kullanılacak biçime çevirir.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    escape_text(s, &mut out);
    out
}

enum Token {
    Start { tag: String, attrs: Vec<(String, String)>, self_closing: bool },
    End(String),
    Text(String),
}

fn tokenize(html: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let b = html.as_bytes();
    let mut i = 0;
    let mut text_start = 0;
    let flush = |out: &mut Vec<Token>, from: usize, to: usize| {
        if to > from {
            out.push(Token::Text(decode_entities(&html[from..to])));
        }
    };
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let next = b.get(i + 1).copied().unwrap_or(0);
        if html[i..].starts_with("<!--") {
            flush(&mut out, text_start, i);
            i = html[i + 4..].find("-->").map(|e| i + 4 + e + 3).unwrap_or(b.len());
            text_start = i;
        } else if next == b'!' || next == b'?' {
            flush(&mut out, text_start, i);
            i = html[i..].find('>').map(|e| i + e + 1).unwrap_or(b.len());
            text_start = i;
        } else if next == b'/' && b.get(i + 2).is_some_and(|c| c.is_ascii_alphabetic()) {
            flush(&mut out, text_start, i);
            let start = i + 2;
            let mut j = start;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b':' || b[j] == b'-') {
                j += 1;
            }
            let tag = html[start..j].to_ascii_lowercase();
            i = html[j..].find('>').map(|e| j + e + 1).unwrap_or(b.len());
            text_start = i;
            out.push(Token::End(tag));
        } else if next.is_ascii_alphabetic() {
            flush(&mut out, text_start, i);
            let (tok, end) = parse_start_tag(html, i + 1);
            i = end;
            text_start = i;
            if let Token::Start { tag, self_closing, .. } = &tok {
                if is(tag, RAW_TEXT) && !self_closing {
                    // İçerik düz metindir; kapanış etiketine kadar atlanır.
                    let close = format!("</{tag}");
                    let lower = html[i..].to_ascii_lowercase();
                    let stop = lower.find(&close).map(|e| i + e).unwrap_or(b.len());
                    let tag = tag.clone();
                    out.push(tok);
                    i = html[stop..].find('>').map(|e| stop + e + 1).unwrap_or(b.len());
                    text_start = i;
                    out.push(Token::End(tag));
                    continue;
                }
            }
            out.push(tok);
        } else {
            i += 1; // tek başına '<' metindir
        }
    }
    flush(&mut out, text_start, b.len());
    out
}

/// `<` sonrasından başlayarak başlangıç etiketini okur; (etiket, sonraki konum) döner.
fn parse_start_tag(html: &str, from: usize) -> (Token, usize) {
    let b = html.as_bytes();
    let mut j = from;
    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b':' || b[j] == b'-') {
        j += 1;
    }
    let tag = html[from..j].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() {
            break;
        }
        if b[j] == b'>' {
            j += 1;
            break;
        }
        if b[j] == b'/' {
            j += 1;
            if b.get(j) == Some(&b'>') {
                self_closing = true;
                j += 1;
                break;
            }
            continue;
        }
        let ns = j;
        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'=' && b[j] != b'>' && !(b[j] == b'/' && b.get(j + 1) == Some(&b'>')) {
            j += 1;
        }
        let name = html[ns..j].to_ascii_lowercase();
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut value = String::new();
        if b.get(j) == Some(&b'=') {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            match b.get(j) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let vs = j + 1;
                    let ve = html[vs..].find(q as char).map(|e| vs + e).unwrap_or(b.len());
                    value = decode_entities(&html[vs..ve]);
                    j = (ve + 1).min(b.len());
                }
                _ => {
                    let vs = j;
                    while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                        j += 1;
                    }
                    value = decode_entities(&html[vs..j]);
                }
            }
        }
        if !name.is_empty() && !attrs.iter().any(|(k, _): &(String, String)| *k == name) {
            attrs.push((name, value));
        }
    }
    (Token::Start { tag, attrs, self_closing }, j)
}

/// HTML'i hatalara dayanıklı biçimde ağaca çevirir. Atılacak etiketler ([`DROP`]) içerikleriyle
/// gider; bilinmeyen etiketler kaldırılır ama içerikleri kalır.
pub fn parse_dom(html: &str) -> Vec<Node> {
    // Yığın: kökte sahte bir öğe.
    let mut stack: Vec<Element> = vec![Element { tag: "#root".into(), attrs: Vec::new(), children: Vec::new() }];
    // Atılan öğenin içindeyken derinlik (içerik yok sayılır).
    let mut dropping: Vec<String> = Vec::new();

    fn close_to(stack: &mut Vec<Element>, idx: usize) {
        while stack.len() > idx {
            let el = stack.pop().unwrap();
            stack.last_mut().unwrap().children.push(Node::Element(el));
        }
    }
    fn find(stack: &[Element], tag: &str, boundary: &[&str]) -> Option<usize> {
        for (i, el) in stack.iter().enumerate().rev() {
            if el.tag == tag {
                return Some(i);
            }
            if boundary.contains(&el.tag.as_str()) {
                return None;
            }
        }
        None
    }

    for tok in tokenize(html) {
        if !dropping.is_empty() {
            match tok {
                Token::Start { tag, self_closing, .. } if is(&tag, DROP) && !is(&tag, VOID) && !self_closing => dropping.push(tag),
                Token::End(tag) if dropping.last() == Some(&tag) => {
                    dropping.pop();
                }
                _ => {}
            }
            continue;
        }
        match tok {
            Token::Text(t) => stack.last_mut().unwrap().children.push(Node::Text(t)),
            Token::Start { tag, attrs, self_closing } => {
                if is(&tag, DROP) {
                    if !is(&tag, VOID) && !self_closing {
                        dropping.push(tag);
                    }
                    continue;
                }
                // Örtük kapanışlar
                if is(&tag, BLOCK) {
                    if let Some(i) = find(&stack, "p", &["table", "td", "th", "li", "div", "blockquote"]) {
                        close_to(&mut stack, i);
                    }
                }
                match tag.as_str() {
                    "li" => {
                        if let Some(i) = find(&stack, "li", &["ul", "ol", "table"]) {
                            close_to(&mut stack, i);
                        }
                    }
                    "td" | "th" => {
                        let td = find(&stack, "td", &["tr", "table"]);
                        let th = find(&stack, "th", &["tr", "table"]);
                        if let Some(i) = td.into_iter().chain(th).min() {
                            close_to(&mut stack, i);
                        }
                    }
                    "tr" => {
                        if let Some(i) = find(&stack, "tr", &["table"]) {
                            close_to(&mut stack, i);
                        }
                    }
                    _ => {}
                }
                let el = Element { tag: tag.clone(), attrs, children: Vec::new() };
                if is(&tag, VOID) || self_closing {
                    stack.last_mut().unwrap().children.push(Node::Element(el));
                } else {
                    stack.push(el);
                }
            }
            Token::End(tag) => {
                if tag == "br" {
                    // "</br>" tarayıcılarda <br> sayılır.
                    stack.last_mut().unwrap().children.push(Node::Element(Element { tag, attrs: Vec::new(), children: Vec::new() }));
                    continue;
                }
                if let Some(i) = stack.iter().rposition(|e| e.tag == tag) {
                    if i > 0 {
                        close_to(&mut stack, i);
                    }
                }
            }
        }
    }
    close_to(&mut stack, 1);
    stack.pop().map(|r| r.children).unwrap_or_default()
}

// ---------------------------------------------------------------- Temizleme

const ALLOWED_CSS: &[&str] = &[
    "color", "background-color", "background", "font-size", "font-weight", "font-style", "font-family",
    "text-decoration", "text-decoration-line", "text-align", "width", "height", "vertical-align",
];

/// `style` özniteliğindeki bildirimleri (ad, değer) olarak döndürür.
pub fn css_decls(style: &str) -> Vec<(String, String)> {
    style
        .split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim().trim_end_matches("!important").trim().to_string();
            (!k.is_empty() && !v.is_empty()).then_some((k, v))
        })
        .collect()
}

/// CSS değeri güvenli mi: `url(`, `expression(`, `javascript:` ve kaçış dizileri içermez.
fn safe_css_value(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    !l.contains("url(")
        && !l.contains("expression")
        && !l.contains("javascript")
        && !l.contains('\\')
        && !l.contains('<')
        && !l.contains('@')
        && v.chars().all(|c| c.is_alphanumeric() || " #%(),.-_'\"/".contains(c))
}

fn clean_style(style: &str) -> String {
    let mut out = String::new();
    for (k, v) in css_decls(style) {
        if !ALLOWED_CSS.contains(&k.as_str()) || !safe_css_value(&v) {
            continue;
        }
        // "background" kısaltmasından yalnızca renk kalır.
        let (k, v) = if k == "background" {
            match parse_color(&v) {
                Some(_) => ("background-color".to_string(), v),
                None => continue,
            }
        } else {
            (k, v)
        };
        if !out.is_empty() {
            out.push(' ');
        }
        let _ = write!(out, "{k}: {v};");
    }
    out
}

/// Bağlantı adresi güvenli mi (http, https, mailto, tel; göreli adres yok).
fn safe_href(v: &str) -> bool {
    let l = v.trim().to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:") || l.starts_with("tel:")
}

/// Gömülü resim adresi: yalnızca `data:image/(png|jpeg|gif|webp|bmp);base64,`.
pub fn is_data_image(v: &str) -> bool {
    let l = v.trim_start().get(..32).unwrap_or(v.trim_start()).to_ascii_lowercase();
    ["png", "jpeg", "jpg", "gif", "webp", "bmp"].iter().any(|t| l.starts_with(&format!("data:image/{t};base64,")))
}

fn clean_attrs(el: &Element) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in &el.attrs {
        let keep = match k.as_str() {
            "style" => {
                let s = clean_style(v);
                if !s.is_empty() {
                    out.push(("style".into(), s));
                }
                false
            }
            "align" => ["left", "center", "right", "justify"].contains(&v.trim().to_ascii_lowercase().as_str()),
            "href" => el.tag == "a" && safe_href(v),
            "src" => el.tag == "img" && is_data_image(v),
            "alt" | "title" => true,
            "width" | "height" => v.trim().trim_end_matches("px").trim_end_matches('%').parse::<f32>().is_ok(),
            "colspan" | "rowspan" | "start" | "border" | "size" => v.trim().parse::<i32>().is_ok(),
            "color" | "bgcolor" => parse_color(v).is_some(),
            "face" => safe_css_value(v),
            _ => false,
        };
        if keep {
            out.push((k.clone(), v.clone()));
        }
    }
    out
}

fn serialize(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => escape_text(t, out),
            Node::Element(el) => {
                if !is(&el.tag, ALLOWED) {
                    serialize(&el.children, out);
                    continue;
                }
                let attrs = clean_attrs(el);
                if el.tag == "img" && !attrs.iter().any(|(k, _)| k == "src") {
                    continue; // gömülü olmayan resim gösterilemez
                }
                out.push('<');
                out.push_str(&el.tag);
                for (k, v) in &attrs {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    escape_attr(v, out);
                    out.push('"');
                }
                out.push('>');
                if !is(&el.tag, VOID) {
                    serialize(&el.children, out);
                    out.push_str("</");
                    out.push_str(&el.tag);
                    out.push('>');
                }
            }
        }
    }
}

/// HTML'den yalnızca izin verilen etiket, öznitelik ve stilleri bırakır (betik çalıştırılamaz).
pub fn sanitize(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    serialize(&parse_dom(html), &mut out);
    out.trim().to_string()
}

// ---------------------------------------------------------------- Belge modeli

/// RGBA renk.
pub type Rgba = [u8; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    fn parse(v: &str) -> Option<Align> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "left" | "start" => Align::Left,
            "center" | "middle" => Align::Center,
            "right" | "end" => Align::Right,
            "justify" => Align::Justify,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Family {
    #[default]
    Sans,
    Serif,
    Mono,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub family: Family,
    pub color: Option<Rgba>,
    pub background: Option<Rgba>,
    /// Temel yazı boyutunun katı (1.0 = normal metin)
    pub size: f32,
    pub link: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self { bold: false, italic: false, underline: false, strike: false, family: Family::Sans, color: None, background: None, size: 1.0, link: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Paragraph,
    /// 1-6
    Heading(u8),
    Pre,
    Quote,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text { runs: Vec<Run>, align: Align, background: Option<Rgba>, kind: TextKind },
    /// `src`: gömülü resim (data URI). `width`: piksel (editördeki 900 piksellik sayfaya göre).
    Image { src: String, width: Option<f32>, alt: String, align: Align },
    List { ordered: bool, start: u32, items: Vec<Vec<Block>> },
    Table { rows: Vec<Vec<Cell>>, border: bool },
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub blocks: Vec<Block>,
    pub header: bool,
    pub background: Option<Rgba>,
}

/// Editör sayfasının içerik genişliği (piksel). Kilit ekranı her şeyi bu genişliğe göre ölçekler.
pub const PAGE_WIDTH: f32 = 900.0;

/// Başlık boyutları (h1..h6), normal metnin katı olarak.
pub const HEADING_SIZES: [f32; 6] = [2.0, 1.6, 1.35, 1.15, 1.0, 0.9];

/// CSS rengi: #rgb, #rrggbb, #rrggbbaa, rgb(), rgba() ve yaygın renk adları.
pub fn parse_color(v: &str) -> Option<Rgba> {
    let v = v.trim().to_ascii_lowercase();
    if let Some(hex) = v.strip_prefix('#') {
        let h = |s: &str| u8::from_str_radix(s, 16).ok();
        return match hex.len() {
            3 => {
                let c: Vec<u8> = hex.chars().map(|c| c.to_digit(16).map(|d| (d * 17) as u8)).collect::<Option<_>>()?;
                Some([c[0], c[1], c[2], 255])
            }
            6 => Some([h(&hex[0..2])?, h(&hex[2..4])?, h(&hex[4..6])?, 255]),
            8 => Some([h(&hex[0..2])?, h(&hex[2..4])?, h(&hex[4..6])?, h(&hex[6..8])?]),
            _ => None,
        };
    }
    if let Some(inner) = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb(")).and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split([',', ' ', '/']).filter(|s| !s.is_empty()).collect();
        if parts.len() < 3 {
            return None;
        }
        let ch = |s: &str| -> Option<u8> {
            match s.strip_suffix('%') {
                Some(p) => p.parse::<f32>().ok().map(|p| (p.clamp(0.0, 100.0) * 2.55).round() as u8),
                None => s.parse::<f32>().ok().map(|x| x.clamp(0.0, 255.0).round() as u8),
            }
        };
        let a = match parts.get(3) {
            Some(s) => match s.strip_suffix('%') {
                Some(p) => (p.parse::<f32>().ok()?.clamp(0.0, 100.0) * 2.55).round() as u8,
                None => (s.parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0).round() as u8,
            },
            None => 255,
        };
        return Some([ch(parts[0])?, ch(parts[1])?, ch(parts[2])?, a]);
    }
    Some(match v.as_str() {
        "black" => [0, 0, 0, 255],
        "white" => [255, 255, 255, 255],
        "red" => [255, 0, 0, 255],
        "green" => [0, 128, 0, 255],
        "lime" => [0, 255, 0, 255],
        "blue" => [0, 0, 255, 255],
        "navy" => [0, 0, 128, 255],
        "yellow" => [255, 255, 0, 255],
        "orange" => [255, 165, 0, 255],
        "purple" => [128, 0, 128, 255],
        "fuchsia" | "magenta" => [255, 0, 255, 255],
        "aqua" | "cyan" => [0, 255, 255, 255],
        "teal" => [0, 128, 128, 255],
        "maroon" => [128, 0, 0, 255],
        "olive" => [128, 128, 0, 255],
        "gray" | "grey" => [128, 128, 128, 255],
        "silver" => [192, 192, 192, 255],
        "lightgray" | "lightgrey" => [211, 211, 211, 255],
        "darkgray" | "darkgrey" => [169, 169, 169, 255],
        "brown" => [165, 42, 42, 255],
        "pink" => [255, 192, 203, 255],
        "gold" => [255, 215, 0, 255],
        "darkred" => [139, 0, 0, 255],
        "darkgreen" => [0, 100, 0, 255],
        "darkblue" => [0, 0, 139, 255],
        "lightblue" => [173, 216, 230, 255],
        "lightgreen" => [144, 238, 144, 255],
        "lightyellow" => [255, 255, 224, 255],
        "transparent" => [0, 0, 0, 0],
        _ => return None,
    })
}

/// CSS yazı boyutunu, üst öğenin boyutuna (`parent`, normal metnin katı) göre çözer.
fn parse_font_size(v: &str, parent: f32) -> Option<f32> {
    let v = v.trim().to_ascii_lowercase();
    let num = |s: &str| s.trim().parse::<f32>().ok();
    let size = if let Some(p) = v.strip_suffix("px") {
        num(p)? / 16.0
    } else if let Some(p) = v.strip_suffix("pt") {
        num(p)? * 4.0 / 3.0 / 16.0
    } else if let Some(p) = v.strip_suffix("rem") {
        num(p)?
    } else if let Some(p) = v.strip_suffix("em") {
        num(p)? * parent
    } else if let Some(p) = v.strip_suffix('%') {
        num(p)? / 100.0 * parent
    } else {
        match v.as_str() {
            "xx-small" => 0.6,
            "x-small" => 0.75,
            "small" => 0.89,
            "medium" => 1.0,
            "large" => 1.2,
            "x-large" => 1.5,
            "xx-large" => 2.0,
            "xxx-large" => 3.0,
            "smaller" => parent * 0.83,
            "larger" => parent * 1.2,
            _ => return None,
        }
    };
    Some(size.clamp(0.4, 8.0))
}

/// `<font size="1..7">` karşılığı.
fn font_tag_size(v: &str, parent: f32) -> Option<f32> {
    let v = v.trim();
    let n: i32 = if let Some(r) = v.strip_prefix('+') {
        3 + r.parse::<i32>().ok()?
    } else if let Some(r) = v.strip_prefix('-') {
        3 - r.parse::<i32>().ok()?
    } else {
        v.parse().ok()?
    };
    let _ = parent;
    Some([0.63, 0.82, 1.0, 1.13, 1.5, 2.0, 3.0][(n.clamp(1, 7) - 1) as usize])
}

fn family_of(v: &str) -> Family {
    let l = v.to_ascii_lowercase();
    if l.contains("mono") || l.contains("courier") || l.contains("consolas") {
        Family::Mono
    } else if (l.contains("serif") && !l.contains("sans")) || l.contains("times") || l.contains("georgia") || l.contains("garamond") {
        Family::Serif
    } else {
        Family::Sans
    }
}

/// Bir öğenin stilini (etiket, eski öznitelikler ve `style`) üst stile uygular.
fn apply_style(el: &Element, parent: &Style) -> Style {
    let mut s = parent.clone();
    match el.tag.as_str() {
        "b" | "strong" | "th" => s.bold = true,
        "i" | "em" => s.italic = true,
        "u" | "ins" => s.underline = true,
        "s" | "strike" | "del" => s.strike = true,
        "small" => s.size *= 0.85,
        "big" => s.size *= 1.2,
        "sub" | "sup" => s.size *= 0.75,
        "code" | "pre" => s.family = Family::Mono,
        "mark" => s.background = Some([255, 240, 120, 255]),
        "a" => {
            s.link = true;
            s.underline = true;
            if s.color.is_none() {
                s.color = Some([25, 95, 200, 255]);
            }
        }
        "font" => {
            if let Some(c) = el.attr("color").and_then(parse_color) {
                s.color = Some(c);
            }
            if let Some(sz) = el.attr("size").and_then(|v| font_tag_size(v, parent.size)) {
                s.size = sz;
            }
            if let Some(f) = el.attr("face") {
                s.family = family_of(f);
            }
        }
        h if h.len() == 2 && h.starts_with('h') => {
            if let Some(n) = h[1..].parse::<usize>().ok().filter(|n| (1..=6).contains(n)) {
                s.bold = true;
                s.size = HEADING_SIZES[n - 1];
            }
        }
        _ => {}
    }
    if let Some(style) = el.attr("style") {
        for (k, v) in css_decls(style) {
            match k.as_str() {
                "color" => s.color = parse_color(&v).or(s.color),
                "background-color" | "background" => {
                    // Blok öğelerin arka planı blok olarak çizilir (aşağıda); satır içinde metnin arkası.
                    if !is(&el.tag, BLOCK) {
                        s.background = parse_color(&v).or(s.background);
                    }
                }
                "font-size" => s.size = parse_font_size(&v, s.size).unwrap_or(s.size),
                "font-weight" => {
                    let l = v.to_ascii_lowercase();
                    s.bold = l == "bold" || l == "bolder" || l.parse::<u32>().is_ok_and(|w| w >= 600)
                }
                "font-style" => s.italic = v.to_ascii_lowercase().contains("italic") || v.to_ascii_lowercase().contains("oblique"),
                "font-family" => s.family = family_of(&v),
                "text-decoration" | "text-decoration-line" => {
                    let l = v.to_ascii_lowercase();
                    if l.contains("none") {
                        s.underline = false;
                        s.strike = false;
                    }
                    if l.contains("underline") {
                        s.underline = true;
                    }
                    if l.contains("line-through") {
                        s.strike = true;
                    }
                }
                _ => {}
            }
        }
    }
    s
}

fn block_align(el: &Element) -> Option<Align> {
    let css = el.attr("style").and_then(|st| css_decls(st).into_iter().rev().find(|(k, _)| k == "text-align").and_then(|(_, v)| Align::parse(&v)));
    css.or_else(|| el.attr("align").and_then(Align::parse)).or((el.tag == "center").then_some(Align::Center))
}

fn block_background(el: &Element) -> Option<Rgba> {
    let css = el.attr("style").and_then(|st| {
        css_decls(st)
            .into_iter()
            .rev()
            .find(|(k, _)| k == "background-color" || k == "background")
            .and_then(|(_, v)| parse_color(&v))
    });
    css.or_else(|| el.attr("bgcolor").and_then(parse_color)).filter(|c| c[3] > 0)
}

fn px_attr(el: &Element, name: &str) -> Option<f32> {
    let css = el.attr("style").and_then(|st| {
        css_decls(st).into_iter().find(|(k, _)| k == name).and_then(|(_, v)| v.trim().strip_suffix("px").and_then(|n| n.trim().parse::<f32>().ok()))
    });
    css.or_else(|| el.attr(name).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())).filter(|w| *w > 0.0)
}

struct Builder {
    blocks: Vec<Block>,
    runs: Vec<Run>,
    align: Align,
    background: Option<Rgba>,
    kind: TextKind,
}

impl Builder {
    fn new(align: Align, background: Option<Rgba>) -> Self {
        Builder { blocks: Vec::new(), runs: Vec::new(), align, background, kind: TextKind::Paragraph }
    }

    fn push_text(&mut self, text: &str, style: &Style) {
        let pre = self.kind == TextKind::Pre;
        let mut s = String::with_capacity(text.len());
        // Satır başında ya da önceki metin boşlukla bitiyorsa baştaki boşluk atılır.
        let mut last_space = self.runs.last().is_none_or(|r| r.text.ends_with([' ', '\n']));
        for c in text.chars() {
            if pre {
                s.push(c);
            } else if c.is_whitespace() && c != '\u{a0}' {
                if !last_space {
                    s.push(' ');
                    last_space = true;
                }
            } else {
                s.push(if c == '\u{a0}' { ' ' } else { c });
                last_space = false;
            }
        }
        if s.is_empty() {
            return;
        }
        match self.runs.last_mut() {
            Some(r) if r.style == *style => r.text.push_str(&s),
            _ => self.runs.push(Run { text: s, style: style.clone() }),
        }
    }

    fn line_break(&mut self, style: &Style) {
        match self.runs.last_mut() {
            Some(r) => {
                while r.text.ends_with(' ') {
                    r.text.pop();
                }
                r.text.push('\n');
            }
            None => self.runs.push(Run { text: "\n".into(), style: style.clone() }),
        }
    }

    fn flush(&mut self) {
        let mut runs = std::mem::take(&mut self.runs);
        if self.kind != TextKind::Pre {
            if let Some(r) = runs.last_mut() {
                let t = r.text.trim_end_matches(' ');
                r.text = t.to_string();
            }
            // Yalnızca sondaki tek satır sonu (ör. "metin<br></p>") anlamsızdır.
            if let Some(r) = runs.last_mut() {
                if r.text.ends_with('\n') && r.text.len() > 1 {
                    r.text.pop();
                }
            }
            runs.retain(|r| !r.text.is_empty());
        }
        if runs.iter().any(|r| !r.text.trim().is_empty()) || (self.kind == TextKind::Pre && !runs.is_empty()) {
            self.blocks.push(Block::Text { runs, align: self.align, background: self.background, kind: self.kind });
        } else if runs.iter().any(|r| r.text.contains('\n')) {
            // Boş paragraf ("<p><br></p>") editörde boş satırdır.
            self.blocks.push(Block::Text {
                runs: vec![Run { text: " ".into(), style: runs[0].style.clone() }],
                align: self.align,
                background: self.background,
                kind: self.kind,
            });
        }
    }

    fn walk(&mut self, nodes: &[Node], style: &Style, depth: usize) {
        if depth > 64 {
            return; // aşırı iç içe (kötü niyetli) belge
        }
        for n in nodes {
            match n {
                Node::Text(t) => self.push_text(t, style),
                Node::Element(el) => self.element(el, style, depth),
            }
        }
    }

    fn element(&mut self, el: &Element, parent: &Style, depth: usize) {
        let style = apply_style(el, parent);
        let tag = el.tag.as_str();
        match tag {
            "br" => self.line_break(&style),
            "hr" => {
                self.flush();
                self.blocks.push(Block::Rule);
            }
            "img" => {
                let Some(src) = el.attr("src").filter(|s| is_data_image(s)) else { return };
                self.flush();
                self.blocks.push(Block::Image {
                    src: src.to_string(),
                    width: px_attr(el, "width"),
                    alt: el.attr("alt").unwrap_or_default().to_string(),
                    align: self.align,
                });
            }
            "ul" | "ol" => {
                self.flush();
                let mut items = Vec::new();
                let mut loose = Builder::new(self.align, None);
                for c in &el.children {
                    match c {
                        Node::Element(li) if li.tag == "li" => {
                            let mut b = Builder::new(block_align(li).unwrap_or(self.align), None);
                            b.walk(&li.children, &apply_style(li, &style), depth + 1);
                            b.flush();
                            items.push(b.blocks);
                        }
                        Node::Element(sub) if sub.tag == "ul" || sub.tag == "ol" => {
                            // Editörlerin ürettiği <ul><li>a</li><ul>..</ul></ul>: alt liste önceki maddeye.
                            let mut b = Builder::new(self.align, None);
                            b.element(sub, &style, depth + 1);
                            match items.last_mut() {
                                Some(last) => last.extend(b.blocks),
                                None => items.push(b.blocks),
                            }
                        }
                        other => {
                            loose.walk(std::slice::from_ref(other), &style, depth + 1);
                        }
                    }
                }
                loose.flush();
                if !loose.blocks.is_empty() {
                    items.push(loose.blocks);
                }
                let start = el.attr("start").and_then(|s| s.trim().parse().ok()).unwrap_or(1);
                if !items.is_empty() {
                    self.blocks.push(Block::List { ordered: tag == "ol", start, items });
                }
            }
            "table" => {
                self.flush();
                let mut rows = Vec::new();
                let mut caption = None;
                collect_rows(el, &style, self.align, depth, &mut rows, &mut caption);
                if let Some(c) = caption {
                    self.blocks.extend(c);
                }
                let border = el.attr("border").map(|b| b.trim() != "0").unwrap_or(true);
                if !rows.is_empty() {
                    self.blocks.push(Block::Table { rows, border });
                }
            }
            _ if is(tag, BLOCK) => {
                self.flush();
                let (old_align, old_bg, old_kind) = (self.align, self.background, self.kind);
                if let Some(a) = block_align(el) {
                    self.align = a;
                }
                if let Some(bg) = block_background(el) {
                    self.background = Some(bg);
                }
                self.kind = match tag {
                    h if h.len() == 2 && h.starts_with('h') && h[1..].parse::<u8>().is_ok_and(|n| (1..=6).contains(&n)) => {
                        TextKind::Heading(h[1..].parse().unwrap_or(1))
                    }
                    "pre" => TextKind::Pre,
                    "blockquote" => TextKind::Quote,
                    _ => self.kind,
                };
                self.walk(&el.children, &style, depth + 1);
                self.flush();
                self.align = old_align;
                self.background = old_bg;
                self.kind = old_kind;
            }
            _ => self.walk(&el.children, &style, depth + 1),
        }
    }
}

fn collect_rows(el: &Element, style: &Style, align: Align, depth: usize, rows: &mut Vec<Vec<Cell>>, caption: &mut Option<Vec<Block>>) {
    for c in &el.children {
        let Node::Element(e) = c else { continue };
        match e.tag.as_str() {
            "thead" | "tbody" | "tfoot" => collect_rows(e, style, align, depth + 1, rows, caption),
            "caption" => {
                let mut b = Builder::new(Align::Center, None);
                b.walk(&e.children, &apply_style(e, style), depth + 1);
                b.flush();
                *caption = Some(b.blocks);
            }
            "tr" => {
                let row_bg = block_background(e);
                let row_style = apply_style(e, style);
                let mut cells = Vec::new();
                for td in &e.children {
                    let Node::Element(td) = td else { continue };
                    if td.tag != "td" && td.tag != "th" {
                        continue;
                    }
                    let header = td.tag == "th";
                    let mut b = Builder::new(block_align(td).or(block_align(e)).unwrap_or(if header { Align::Center } else { align }), None);
                    b.walk(&td.children, &apply_style(td, &row_style), depth + 1);
                    b.flush();
                    cells.push(Cell { blocks: b.blocks, header, background: block_background(td).or(row_bg) });
                }
                if !cells.is_empty() {
                    rows.push(cells);
                }
            }
            _ => {}
        }
    }
}

/// HTML'i kilit ekranında çizilecek bloklara çevirir.
pub fn parse(html: &str) -> Vec<Block> {
    let mut b = Builder::new(Align::Left, None);
    b.walk(&parse_dom(html), &Style::default(), 0);
    b.flush();
    b.blocks
}

/// Bloklardaki düz metin (listeler "•" ile, tablolar sekmeyle).
pub fn blocks_text(blocks: &[Block]) -> String {
    fn go(blocks: &[Block], out: &mut String, indent: usize) {
        for b in blocks {
            match b {
                Block::Text { runs, .. } => {
                    let t: String = runs.iter().map(|r| r.text.as_str()).collect();
                    let t = t.trim();
                    if !t.is_empty() {
                        out.push_str(&"  ".repeat(indent));
                        out.push_str(t);
                        out.push('\n');
                    }
                }
                Block::Image { alt, .. } => {
                    if !alt.trim().is_empty() {
                        let _ = writeln!(out, "[{}]", alt.trim());
                    }
                }
                Block::List { ordered, start, items } => {
                    for (i, item) in items.iter().enumerate() {
                        let mut s = String::new();
                        go(item, &mut s, 0);
                        let marker = if *ordered { format!("{}.", *start as usize + i) } else { "•".into() };
                        let _ = writeln!(out, "{}{marker} {}", "  ".repeat(indent), s.trim().replace('\n', " "));
                    }
                }
                Block::Table { rows, .. } => {
                    for row in rows {
                        let cells: Vec<String> = row
                            .iter()
                            .map(|c| {
                                let mut s = String::new();
                                go(&c.blocks, &mut s, 0);
                                s.trim().replace('\n', " ")
                            })
                            .collect();
                        out.push_str(&cells.join("\t"));
                        out.push('\n');
                    }
                }
                Block::Rule => out.push_str("—\n"),
            }
        }
    }
    let mut out = String::new();
    go(blocks, &mut out, 0);
    out.trim_end().to_string()
}

/// HTML'in düz metin karşılığı.
pub fn to_text(html: &str) -> String {
    blocks_text(&parse(html))
}

/// Düz metni HTML paragraflarına çevirir (boş satır yeni paragraf, tek satır sonu `<br>`).
pub fn text_to_html(text: &str) -> String {
    let mut out = String::new();
    for para in text.replace("\r\n", "\n").split("\n\n") {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        out.push_str("<p>");
        out.push_str(&escape(p).replace('\n', "<br>"));
        out.push_str("</p>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(b: &Block) -> String {
        match b {
            Block::Text { runs, .. } => runs.iter().map(|r| r.text.as_str()).collect(),
            _ => String::new(),
        }
    }

    #[test]
    fn sanitize_removes_scripts_and_handlers() {
        let dirty = r#"<p onclick="alert(1)" style="color:red; background:url(x.png); position:fixed">Merhaba <b>dünya</b></p>
            <script>alert('x')</script><style>p{}</style><iframe src="https://kotu.example"></iframe>
            <a href="javascript:alert(1)">tıkla</a><a href="https://eba.gov.tr" target="_blank">EBA</a>
            <img src="https://example.com/a.png" onerror="alert(1)"><img src="data:image/png;base64,iVBOR">
            <svg><script>alert(2)</script></svg><form action="/x"><span>formdaki metin</span></form>
            <div style="width: expression(alert(1)); color: #00f">x</div>"#;
        let s = sanitize(dirty);
        let l = s.to_ascii_lowercase();
        for bad in ["script", "onclick", "onerror", "iframe", "javascript", "url(", "position", "<style", "<svg", "<form", "expression", "target"] {
            assert!(!l.contains(bad), "{bad} kaldı: {s}");
        }
        assert!(s.contains(r#"<p style="color: red;">Merhaba <b>dünya</b></p>"#), "{s}");
        assert!(s.contains(r#"<a href="https://eba.gov.tr">EBA</a>"#), "{s}");
        assert!(s.contains(r#"<img src="data:image/png;base64,iVBOR">"#), "{s}");
        assert!(s.contains("<span>formdaki metin</span>"), "{s}");
        assert!(s.contains(r#"<div style="color: #00f;">x</div>"#), "{s}");
        // Temizlenmiş HTML yeniden temizlenince değişmez.
        assert_eq!(sanitize(&s), s);
    }

    #[test]
    fn entities_and_tolerant_parsing() {
        assert_eq!(decode_entities("a &amp; b &lt;c&gt; &#305;&#x131; &bogus; &nbsp;x &amp"), "a & b <c> ıı &bogus; \u{a0}x &amp");
        // Kapanmamış etiketler ve örtük kapanışlar
        let blocks = parse("<p>bir<p>iki<ul><li>a<li>b</ul><table><tr><td>1<td>2<tr><td>3</table>");
        assert_eq!(text_of(&blocks[0]), "bir");
        assert_eq!(text_of(&blocks[1]), "iki");
        match &blocks[2] {
            Block::List { ordered: false, items, .. } => {
                assert_eq!(items.len(), 2);
                assert_eq!(text_of(&items[1][0]), "b");
            }
            b => panic!("liste beklendi: {b:?}"),
        }
        match &blocks[3] {
            Block::Table { rows, .. } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].len(), 2);
                assert_eq!(text_of(&rows[1][0].blocks[0]), "3");
            }
            b => panic!("tablo beklendi: {b:?}"),
        }
        // Bozuk girdi çökmez
        for s in ["<", "<<>>", "<p", "<a href='x", "</div></div>", "<!-- yorum", "<b><i>x</b>y</i>", "&#99999999;"] {
            let _ = parse(s);
            let _ = sanitize(s);
        }
    }

    #[test]
    fn styles_and_blocks() {
        let html = r#"<h1 style="text-align:center">Başlık</h1>
            <p>Normal <b>kalın</b> <i>italik</i> <u>altı</u> <s>üstü</s>
            <span style="color: rgb(255, 0, 0); background-color:#ff0; font-size: x-large">renkli</span>
            <font color="blue" size="5" face="Courier New">eski</font>
            <a href="https://eba.gov.tr">bağlantı</a></p>
            <p style="text-align: right; background-color: #eee">sağ<br>ikinci satır</p>
            <ol start="3"><li>üç</li><li>dört<ul><li>iç</li></ul></li></ol>
            <hr><pre>  kod   satırı</pre>"#;
        let b = parse(html);
        match &b[0] {
            Block::Text { runs, align: Align::Center, kind: TextKind::Heading(1), .. } => {
                assert_eq!(runs[0].text, "Başlık");
                assert!(runs[0].style.bold);
                assert_eq!(runs[0].style.size, 2.0);
            }
            x => panic!("{x:?}"),
        }
        let Block::Text { runs, .. } = &b[1] else { panic!() };
        let find = |t: &str| runs.iter().find(|r| r.text.trim() == t).unwrap_or_else(|| panic!("{t} yok: {runs:?}")).style.clone();
        assert!(find("kalın").bold);
        assert!(find("italik").italic);
        assert!(find("altı").underline);
        assert!(find("üstü").strike);
        let r = find("renkli");
        assert_eq!(r.color, Some([255, 0, 0, 255]));
        assert_eq!(r.background, Some([255, 255, 0, 255]));
        assert_eq!(r.size, 1.5);
        let e = find("eski");
        assert_eq!(e.color, Some([0, 0, 255, 255]));
        assert_eq!(e.size, 1.5);
        assert_eq!(e.family, Family::Mono);
        assert!(find("bağlantı").link);
        assert_eq!(text_of(&b[1]), "Normal kalın italik altı üstü renkli eski bağlantı");
        match &b[2] {
            Block::Text { align: Align::Right, background: Some([238, 238, 238, 255]), .. } => {}
            x => panic!("{x:?}"),
        }
        assert_eq!(text_of(&b[2]), "sağ\nikinci satır");
        match &b[3] {
            Block::List { ordered: true, start: 3, items } => {
                assert_eq!(items.len(), 2);
                assert!(matches!(items[1][1], Block::List { ordered: false, .. }));
            }
            x => panic!("{x:?}"),
        }
        assert_eq!(b[4], Block::Rule);
        assert_eq!(text_of(&b[5]), "  kod   satırı");
    }

    #[test]
    fn colors_and_sizes() {
        assert_eq!(parse_color("#abc"), Some([170, 187, 204, 255]));
        assert_eq!(parse_color("rgba(10, 20, 30, 0.5)"), Some([10, 20, 30, 128]));
        assert_eq!(parse_color("rgb(10 20 30)"), Some([10, 20, 30, 255]));
        assert_eq!(parse_color("Red"), Some([255, 0, 0, 255]));
        assert_eq!(parse_color("url(x)"), None);
        assert_eq!(parse_font_size("24px", 1.0), Some(1.5));
        assert_eq!(parse_font_size("2em", 1.5), Some(3.0));
        assert_eq!(parse_font_size("150%", 1.0), Some(1.5));
        assert_eq!(parse_font_size("9999px", 1.0), Some(8.0));
    }

    #[test]
    fn text_versions() {
        let html = "<h2>Veli Toplantısı</h2><p>Cuma <b>15:00</b>.</p><ul><li>Konferans salonu</li><li>Tüm veliler</li></ul>\
                    <table><tr><th>Sınıf</th><th>Saat</th></tr><tr><td>10-A</td><td>15:00</td></tr></table>";
        assert_eq!(to_text(html), "Veli Toplantısı\nCuma 15:00.\n• Konferans salonu\n• Tüm veliler\nSınıf\tSaat\n10-A\t15:00");
        assert_eq!(text_to_html("Satır 1\nSatır <2>\n\nYeni paragraf"), "<p>Satır 1<br>Satır &lt;2&gt;</p><p>Yeni paragraf</p>");
        // Boş paragraf boş satır olarak kalır
        assert_eq!(parse("<p>a</p><p><br></p><p>b</p>").len(), 3);
    }
}
