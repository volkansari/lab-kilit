use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate, Timelike};
use serde::{de::DeserializeOwned, Serialize};

use crate::models::Lesson;

pub const AYLAR: [&str; 12] = [
    "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık",
];
pub const GUNLER: [&str; 7] = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];

/// Veri klasörü. `LABKILIT_DATA` ortam değişkeniyle değiştirilebilir
/// (ör. Windows'ta yalnızca yöneticinin yazabildiği C:\ProgramData\LabKilit).
pub fn data_dir() -> PathBuf {
    let dir = std::env::var_os("LABKILIT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("lab-kilit"));
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Gelen dosyaların kaydedildiği klasör: ~/LabKilit/Gelen
pub fn incoming_dir() -> PathBuf {
    let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join("LabKilit").join("Gelen");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Google Drive'dan eşitlenen klasörlerin yeri: ~/LabKilit/Drive
pub fn drive_dir() -> PathBuf {
    let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join("LabKilit").join("Drive");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    // Windows araçlarının (ör. Inno Setup, Not Defteri) eklediği UTF-8 BOM'u atla.
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// Önce geçici dosyaya yazıp sonra yeniden adlandırır (yarım yazılmış dosya kalmaz).
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

pub fn hm(min: u32) -> String {
    format!("{:02}:{:02}", min / 60, min % 60)
}

pub fn now_min() -> u32 {
    let t = Local::now();
    t.hour() * 60 + t.minute()
}

pub fn tr_date(d: NaiveDate) -> String {
    format!(
        "{} {} {} {}",
        d.day(),
        AYLAR[d.month0() as usize],
        d.year(),
        GUNLER[d.weekday().num_days_from_monday() as usize]
    )
}

pub fn tr_short_date(d: NaiveDate) -> String {
    format!("{}.{}.{}", d.day(), d.month(), d.year())
}

#[derive(Clone, Debug, PartialEq)]
pub enum LessonStatus {
    Lesson { no: usize, start: u32, end: u32 },
    Break { next_no: usize, next_start: u32 },
    BeforeSchool { first_start: u32 },
    AfterSchool,
    NoSchedule,
}

impl LessonStatus {
    pub fn text(&self) -> String {
        match self {
            LessonStatus::Lesson { no, start, end } => format!("{no}. Ders  ({} - {})", hm(*start), hm(*end)),
            LessonStatus::Break { next_no, next_start } => {
                format!("Teneffüs — {next_no}. ders {} saatinde başlayacak", hm(*next_start))
            }
            LessonStatus::BeforeSchool { first_start } => format!("İlk ders {} saatinde başlayacak", hm(*first_start)),
            LessonStatus::AfterSchool => "Dersler sona erdi".into(),
            LessonStatus::NoSchedule => String::new(),
        }
    }
}

pub fn lesson_status(lessons: &[Lesson], now: u32) -> LessonStatus {
    if lessons.is_empty() {
        return LessonStatus::NoSchedule;
    }
    for (i, l) in lessons.iter().enumerate() {
        if now >= l.start_min && now < l.end_min {
            return LessonStatus::Lesson { no: i + 1, start: l.start_min, end: l.end_min };
        }
    }
    if now < lessons[0].start_min {
        return LessonStatus::BeforeSchool { first_start: lessons[0].start_min };
    }
    for (i, l) in lessons.iter().enumerate() {
        if l.start_min > now {
            return LessonStatus::Break { next_no: i + 1, next_start: l.start_min };
        }
    }
    LessonStatus::AfterSchool
}

pub fn human_size(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// Klasörü dosya yöneticisinde açar.
pub fn open_path(p: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::default_lessons;

    #[test]
    fn status() {
        let l = default_lessons();
        assert_eq!(l[0].start_min, 510);
        assert!(matches!(lesson_status(&l, 500), LessonStatus::BeforeSchool { .. }));
        assert!(matches!(lesson_status(&l, 515), LessonStatus::Lesson { no: 1, .. }));
        assert!(matches!(lesson_status(&l, 552), LessonStatus::Break { next_no: 2, .. }));
        assert!(matches!(lesson_status(&l, 23 * 60), LessonStatus::AfterSchool));
        assert_eq!(tr_date(NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()), "2 Aralık 2026 Çarşamba");
    }
}
