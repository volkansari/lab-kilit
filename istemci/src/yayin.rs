//! Kilit ekranının yayın döngüsü: medya ve duyuruların sırası.
//!
//! Sıra: bir medya öğesi (video sonuna kadar, resim kendi süresince) → tüm duyurular sırayla →
//! sonraki medya öğesi → tüm duyurular → … Liste bitince başa döner.
//! - Medya yoksa yalnızca duyurular, duyuru yoksa yalnızca medya döner; ikisi de yoksa `None`
//!   (kilit ekranı bilgi ekranını gösterir).
//! - Gösterilemeyen medya atlanır. Tüm medya art arda başarısız olursa (ör. ffmpeg yok) liste
//!   değişene kadar medya atlanır; döngü takılmaz ve sürekli ffmpeg başlatmaz.
//! - Listeler değişince (sunucudan yeni içerik) oynayan öğe hâlâ listedeyse kesilmeden sürer.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Gösterilen içerik.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cur {
    /// Medya dosyası (yolu)
    Media(PathBuf),
    /// Duyuru (kimliği)
    Ann(u64),
}

pub struct Sequencer {
    cur: Option<Cur>,
    /// Sıradaki medya öğesinin konumu
    media_next: usize,
    /// Gösterilen duyurunun sıradaki konumu
    ann_pos: usize,
    since: Instant,
    /// Art arda gösterilemeyen medya sayısı
    media_fails: usize,
    /// Listelerin özeti (değişince başarısızlık sayacı sıfırlanır)
    sig: u64,
}

impl Default for Sequencer {
    fn default() -> Self {
        Sequencer { cur: None, media_next: 0, ann_pos: 0, since: Instant::now(), media_fails: 0, sig: 0 }
    }
}

fn signature(media: &[PathBuf], anns: &[u64]) -> u64 {
    let mut h = DefaultHasher::new();
    media.hash(&mut h);
    anns.hash(&mut h);
    h.finish()
}

impl Sequencer {
    /// Geçerli içeriğin ne zamandır gösterildiği.
    pub fn elapsed(&self) -> Duration {
        self.since.elapsed()
    }

    fn media_ok(&self, media: &[PathBuf]) -> bool {
        !media.is_empty() && self.media_fails < media.len()
    }

    fn set(&mut self, cur: Option<Cur>) {
        self.cur = cur;
        self.since = Instant::now();
    }

    fn next_media(&self, media: &[PathBuf]) -> Option<Cur> {
        self.media_ok(media).then(|| Cur::Media(media[self.media_next % media.len()].clone()))
    }

    /// Hiçbir şey gösterilmiyorken ilk içerik: önce medya, yoksa duyurular.
    fn start(&mut self, media: &[PathBuf], anns: &[u64]) {
        let cur = self.next_media(media).or_else(|| {
            self.ann_pos = 0;
            anns.first().map(|id| Cur::Ann(*id))
        });
        self.set(cur);
    }

    /// Listeleri denetler ve gösterilecek içeriği döndürür. Oynayan öğe listeden çıkarıldıysa
    /// sıradakine geçilir.
    pub fn sync(&mut self, media: &[PathBuf], anns: &[u64]) -> Option<Cur> {
        let sig = signature(media, anns);
        if sig != self.sig {
            self.sig = sig;
            self.media_fails = 0;
            match &self.cur {
                Some(Cur::Media(p)) => match media.iter().position(|m| m == p) {
                    Some(i) => self.media_next = i,
                    None => {
                        // Medya silindi: aynı konumdaki öğeyle sürer (duyurular araya girmez).
                        self.media_next = if media.is_empty() { 0 } else { self.media_next % media.len() };
                        self.cur = None;
                    }
                },
                Some(Cur::Ann(id)) => match anns.iter().position(|a| a == id) {
                    Some(i) => self.ann_pos = i,
                    None => {
                        // Duyuru silindi: aynı konumdaki duyuruyla ya da medyayla sürer.
                        self.cur = None;
                        if self.ann_pos < anns.len() {
                            self.set(Some(Cur::Ann(anns[self.ann_pos])));
                        } else if let Some(m) = self.next_media(media) {
                            self.set(Some(m));
                        }
                    }
                },
                None => {}
            }
            if !media.is_empty() {
                self.media_next %= media.len();
            }
        }
        if self.cur.is_none() {
            self.start(media, anns);
        }
        self.cur.clone()
    }

    /// Geçerli içerik bitti (`failed`: gösterilemedi); sıradakine geçer.
    pub fn advance(&mut self, media: &[PathBuf], anns: &[u64], failed: bool) {
        let next = match self.cur.clone() {
            Some(Cur::Media(p)) => {
                if let Some(i) = media.iter().position(|m| *m == p) {
                    self.media_next = (i + 1) % media.len();
                }
                if failed {
                    self.media_fails += 1;
                } else {
                    self.media_fails = 0;
                }
                if let Some(first) = anns.first() {
                    self.ann_pos = 0;
                    Some(Cur::Ann(*first))
                } else {
                    self.next_media(media)
                }
            }
            Some(Cur::Ann(id)) => {
                let pos = anns.iter().position(|a| *a == id).unwrap_or(self.ann_pos);
                if pos + 1 < anns.len() {
                    self.ann_pos = pos + 1;
                    Some(Cur::Ann(anns[pos + 1]))
                } else if let Some(m) = self.next_media(media) {
                    Some(m)
                } else {
                    self.ann_pos = 0;
                    anns.first().map(|id| Cur::Ann(*id))
                }
            }
            None => {
                self.start(media, anns);
                return;
            }
        };
        self.set(next);
    }
}

/// Duyurunun ekranda kalma süresi: ayarlanan süre; içerik sığmıyorsa başta ve sonda bekleyip
/// kaydırmaya yetecek kadar uzar.
pub fn announcement_duration(seconds: u32, overflow: f32, speed: f32) -> Duration {
    let base = Duration::from_secs(seconds.max(1) as u64);
    if overflow <= 1.0 {
        return base;
    }
    let scroll = Duration::from_secs_f32(overflow / speed.max(1.0));
    base.max(SCROLL_HOLD * 2 + scroll)
}

/// Uzun duyuru kaydırılmadan önce ve kaydırma bitince bu kadar bekler.
pub const SCROLL_HOLD: Duration = Duration::from_secs(3);

/// `elapsed` anında kaydırma konumu (0..=overflow).
pub fn scroll_offset(elapsed: Duration, overflow: f32, speed: f32) -> f32 {
    if overflow <= 1.0 || elapsed <= SCROLL_HOLD {
        return 0.0;
    }
    ((elapsed - SCROLL_HOLD).as_secs_f32() * speed).min(overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    /// `n` adım boyunca gösterilenleri listeler.
    fn run(seq: &mut Sequencer, media: &[PathBuf], anns: &[u64], n: usize) -> Vec<String> {
        let mut out = Vec::new();
        for _ in 0..n {
            match seq.sync(media, anns) {
                Some(Cur::Media(m)) => out.push(m.display().to_string()),
                Some(Cur::Ann(a)) => out.push(format!("D{a}")),
                None => out.push("-".into()),
            }
            seq.advance(media, anns, false);
        }
        out
    }

    #[test]
    fn media_then_all_announcements() {
        let media = [p("video"), p("slayt")];
        let anns = [1, 2, 3];
        let mut s = Sequencer::default();
        assert_eq!(
            run(&mut s, &media, &anns, 10),
            ["video", "D1", "D2", "D3", "slayt", "D1", "D2", "D3", "video", "D1"]
        );
    }

    #[test]
    fn only_media_or_only_announcements_or_nothing() {
        let mut s = Sequencer::default();
        assert_eq!(run(&mut s, &[p("a"), p("b")], &[], 5), ["a", "b", "a", "b", "a"]);
        let mut s = Sequencer::default();
        assert_eq!(run(&mut s, &[], &[7, 8], 5), ["D7", "D8", "D7", "D8", "D7"]);
        let mut s = Sequencer::default();
        assert_eq!(run(&mut s, &[], &[], 2), ["-", "-"]);
        // Tek medya + tek duyuru
        let mut s = Sequencer::default();
        assert_eq!(run(&mut s, &[p("v")], &[1], 4), ["v", "D1", "v", "D1"]);
    }

    #[test]
    fn failed_media_is_skipped_without_busy_loop() {
        let media = [p("bozuk1"), p("bozuk2")];
        let mut s = Sequencer::default();
        assert_eq!(s.sync(&media, &[]), Some(Cur::Media(p("bozuk1"))));
        s.advance(&media, &[], true);
        assert_eq!(s.sync(&media, &[]), Some(Cur::Media(p("bozuk2"))));
        s.advance(&media, &[], true);
        // Hepsi başarısız: medya atlanır, gösterilecek bir şey yok.
        assert_eq!(s.sync(&media, &[]), None);
        // Duyuru gelince (liste değişti) medya yeniden denenir, ardından duyuru.
        assert_eq!(s.sync(&media, &[5]), Some(Cur::Media(p("bozuk1"))));
        s.advance(&media, &[5], true);
        assert_eq!(s.sync(&media, &[5]), Some(Cur::Ann(5)));
        s.advance(&media, &[5], false);
        assert_eq!(s.sync(&media, &[5]), Some(Cur::Media(p("bozuk2"))));
        s.advance(&media, &[5], true);
        s.advance(&media, &[5], false);
        // Tüm medya art arda başarısız: yalnızca duyuru döner.
        assert_eq!(s.sync(&media, &[5]), Some(Cur::Ann(5)));
    }

    #[test]
    fn content_updates_keep_current_item() {
        let mut s = Sequencer::default();
        let media = [p("a"), p("b")];
        assert_eq!(s.sync(&media, &[1, 2]), Some(Cur::Media(p("a"))));
        s.advance(&media, &[1, 2], false);
        assert_eq!(s.sync(&media, &[1, 2]), Some(Cur::Ann(1)));
        // Yeni duyuru eklendi: gösterilen duyuru sürer, yeni duyuru sırası gelince gösterilir.
        assert_eq!(s.sync(&media, &[1, 2, 3]), Some(Cur::Ann(1)));
        s.advance(&media, &[1, 2, 3], false);
        assert_eq!(s.sync(&media, &[1, 2, 3]), Some(Cur::Ann(2)));
        // Gösterilen duyuru silindi: aynı konumdaki duyuruya geçilir.
        assert_eq!(s.sync(&media, &[1, 3]), Some(Cur::Ann(3)));
        s.advance(&media, &[1, 3], false);
        assert_eq!(s.sync(&media, &[1, 3]), Some(Cur::Media(p("b"))));
        // Oynayan medya silindi: sıradaki medyaya geçilir.
        assert_eq!(s.sync(&[p("a"), p("c")], &[1, 3]), Some(Cur::Media(p("c"))));
        // Hepsi silindi
        assert_eq!(s.sync(&[], &[]), None);
    }

    #[test]
    fn long_announcement_scrolls() {
        assert_eq!(announcement_duration(15, 0.0, 40.0), Duration::from_secs(15));
        // 800 nokta taşma, saniyede 40 nokta: 20 sn kaydırma + 2x3 sn bekleme = 26 sn
        assert_eq!(announcement_duration(15, 800.0, 40.0), Duration::from_secs(26));
        assert_eq!(scroll_offset(Duration::from_secs(2), 800.0, 40.0), 0.0);
        assert_eq!(scroll_offset(Duration::from_secs(8), 800.0, 40.0), 200.0);
        assert_eq!(scroll_offset(Duration::from_secs(60), 800.0, 40.0), 800.0);
        assert_eq!(scroll_offset(Duration::from_secs(60), 0.0, 40.0), 0.0);
    }
}
