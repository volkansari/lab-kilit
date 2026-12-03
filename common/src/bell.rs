//! Ders zili: ses dosyası gerektirmeden kodla üretilen çan sesi (WAV) ve çalınması.
//!
//! Windows'ta sistemin `PlaySound` işlevi, Linux'ta `paplay` / `pw-play` / `aplay`
//! (hangisi varsa) kullanılır.

use std::f32::consts::TAU;

const RATE: u32 = 22_050;

/// Dört notalı iki çan dizisi (Hz, başlangıç saniyesi).
const NOTES: [(f32, f32); 8] = [
    (659.3, 0.0),
    (523.3, 0.55),
    (587.3, 1.1),
    (392.0, 1.65),
    (392.0, 2.6),
    (587.3, 3.15),
    (659.3, 3.7),
    (523.3, 4.25),
];
const LENGTH_SECS: f32 = 6.5;

/// Zil sesini 16 bit mono PCM WAV olarak üretir.
pub fn bell_wav() -> Vec<u8> {
    let n = (RATE as f32 * LENGTH_SECS) as usize;
    let mut buf = vec![0f32; n];
    // Çan tınısı: temel frekans + çan benzeri üst kısmi tonlar, üstel sönümle.
    let partials: [(f32, f32, f32); 4] = [(1.0, 1.0, 1.6), (2.0, 0.5, 2.4), (2.76, 0.3, 3.5), (5.4, 0.12, 6.0)];
    for (freq, start) in NOTES {
        let s0 = (start * RATE as f32) as usize;
        for (i, v) in buf.iter_mut().enumerate().skip(s0) {
            let t = (i - s0) as f32 / RATE as f32;
            if t > 2.5 {
                break;
            }
            // Vuruşun sertliğini yumuşatmak için 5 ms'lik giriş
            let attack = (t / 0.005).min(1.0);
            let mut x = 0.0;
            for (mult, amp, decay) in partials {
                x += amp * (TAU * freq * mult * t).sin() * (-decay * t).exp();
            }
            *v += x * attack;
        }
    }
    let peak = buf.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-6);
    let gain = 0.7 / peak;

    let data_len = (n * 2) as u32;
    let mut w = Vec::with_capacity(44 + n * 2);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes()); // fmt bölümü uzunluğu
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes()); // bayt/sn
    w.extend_from_slice(&2u16.to_le_bytes()); // blok hizası
    w.extend_from_slice(&16u16.to_le_bytes()); // bit
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for v in buf {
        let s = (v * gain * i16::MAX as f32).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// Zili arka planda çalar (çağıranı bekletmez).
pub fn play() {
    std::thread::spawn(|| {
        if let Err(e) = play_blocking() {
            eprintln!("Zil çalınamadı: {e}");
        }
    });
}

#[cfg(windows)]
fn play_blocking() -> Result<(), String> {
    use windows_sys::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    let wav = bell_wav();
    // SND_SYNC: veri, çalma bitene kadar bu işlevde yaşar.
    let ok = unsafe { PlaySoundA(wav.as_ptr(), 0 as _, SND_MEMORY | SND_SYNC | SND_NODEFAULT) };
    if ok == 0 {
        Err("PlaySound başarısız (ses aygıtı yok olabilir)".into())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn play_blocking() -> Result<(), String> {
    use std::process::{Command, Stdio};
    let path = std::env::temp_dir().join(format!("lab-kilit-zil-{}.wav", std::process::id()));
    std::fs::write(&path, bell_wav()).map_err(|e| e.to_string())?;
    let players: [(&str, &[&str]); 3] = [("paplay", &[]), ("pw-play", &[]), ("aplay", &["-q"])];
    let mut result = Err("Ses çalıcı bulunamadı (paplay, pw-play veya aplay gerekir)".to_string());
    for (cmd, args) in players {
        let status = Command::new(cmd)
            .args(args)
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match status {
            Ok(s) if s.success() => {
                result = Ok(());
                break;
            }
            Ok(s) => result = Err(format!("{cmd} hata kodu: {s}")),
            Err(_) => continue, // program yok, sıradakini dene
        }
    }
    let _ = std::fs::remove_file(&path);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_and_length() {
        let w = bell_wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(&w[36..40], b"data");
        let data_len = u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize;
        assert_eq!(w.len(), 44 + data_len);
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
        // Ses gerçekten var (sessiz değil) ve kırpılmamış
        let samples: Vec<i16> = w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(peak > 20_000 && peak < i16::MAX as u16);
    }
}
