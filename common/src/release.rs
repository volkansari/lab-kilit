//! Sürüm numaraları, platform adları ve GitHub sürümlerindeki dosya adları.

/// Debian derlemesinin türü: Pardus 23 / Debian 12 yapısında derleme sırasında "pardus23" verilir.
pub const VARIANT: Option<&str> = option_env!("LABKILIT_VARIANT");

/// Yönetim panelinin istemcilere gönderdiği güncelleme dosyalarının klasör adı (`transfer::fetch_file`).
pub const UPDATE_FETCH_FOLDER: &str = "__guncelleme__";

/// "v1.4.2" / "1.4.2" -> (1, 4, 2)
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>());
    let v = (it.next()?.ok()?, it.next().unwrap_or(Ok(0)).ok()?, it.next().unwrap_or(Ok(0)).ok()?);
    Some(v)
}

/// `tag`, `current` sürümünden yeni mi?
pub fn is_newer(tag: &str, current: &str) -> bool {
    matches!((parse_version(tag), parse_version(current)), (Some(a), Some(b)) if a > b)
}

/// `version` en az `min` mi? (Okunamayan sürüm: hayır.)
pub fn at_least(version: &str, min: &str) -> bool {
    matches!((parse_version(version), parse_version(min)), (Some(a), Some(b)) if a >= b)
}

/// SHA-256 listesinde (`<özet>  [klasör/]<ad>`) dosyanın özetini bulur.
pub fn sum_for(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        (file.rsplit('/').next() == Some(name) && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// Bu programın derlendiği platform: "windows-x86_64", "windows-x86", "linux-x86_64",
/// "linux-x86", "linux-x86_64-pardus23" ...
pub fn platform() -> String {
    platform_of(std::env::consts::OS, std::env::consts::ARCH, VARIANT)
}

pub fn platform_of(os: &str, arch: &str, variant: Option<&str>) -> String {
    match variant {
        Some(v) if !v.is_empty() => format!("{os}-{arch}-{v}"),
        _ => format!("{os}-{arch}"),
    }
}

/// Bir istemcinin uzaktan güncellemesinde kullanılan sürüm dosyaları.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientFiles {
    /// Kurulacak dosya (Windows kurulum programı ya da istemci .deb paketi)
    pub file: String,
    /// Dosyanın özetini içeren SHA-256 listesi; imzası `<sums>.sig`
    pub sums: String,
}

impl ClientFiles {
    pub fn sig(&self) -> String {
        format!("{}.sig", self.sums)
    }
}

/// `platform` için `version` sürümünün istemci dosyaları.
pub fn client_files(version: &str, platform: &str) -> Option<ClientFiles> {
    let (file, sums) = match platform {
        "windows-x86_64" => (format!("LabKilit-Setup-{version}-x64.exe"), "WINDOWS-SHA256SUMS.txt"),
        "windows-x86" => (format!("LabKilit-Setup-{version}-x86.exe"), "WINDOWS-X86-SHA256SUMS.txt"),
        "linux-x86_64" => (format!("lab-istemci_{version}-1_amd64.deb"), "LINUX-SHA256SUMS.txt"),
        "linux-x86" => (format!("lab-istemci_{version}-1_i386.deb"), "LINUX-I386-SHA256SUMS.txt"),
        "linux-x86_64-pardus23" => (format!("lab-istemci_{version}-1pardus23_amd64.deb"), "LINUX-PARDUS23-SHA256SUMS.txt"),
        _ => return None,
    };
    Some(ClientFiles { file, sums: sums.into() })
}

/// Kurulum paketinin hazırlanabildiği platformlar (öğrenci bilgisayarı).
pub const PACKAGE_PLATFORMS: [&str; 5] = ["windows-x86_64", "windows-x86", "linux-x86_64", "linux-x86", "linux-x86_64-pardus23"];

/// `platform` için `version` sürümünün tam kurulum programı (Windows `.exe`, Linux `.run`); imzalı
/// SHA-256 listesinde bulunur. Panel başka işletim sistemi için kurulum paketi hazırlarken indirir.
pub fn setup_files(version: &str, platform: &str) -> Option<ClientFiles> {
    let (file, sums) = match platform {
        "windows-x86_64" => (format!("LabKilit-Setup-{version}-x64.exe"), "WINDOWS-SHA256SUMS.txt"),
        "windows-x86" => (format!("LabKilit-Setup-{version}-x86.exe"), "WINDOWS-X86-SHA256SUMS.txt"),
        "linux-x86_64" => (format!("LabKilit-Setup-{version}-amd64.run"), "LINUX-SHA256SUMS.txt"),
        "linux-x86" => (format!("LabKilit-Setup-{version}-i386.run"), "LINUX-I386-SHA256SUMS.txt"),
        "linux-x86_64-pardus23" => (format!("LabKilit-Setup-{version}-pardus23-amd64.run"), "LINUX-PARDUS23-SHA256SUMS.txt"),
        _ => return None,
    };
    Some(ClientFiles { file, sums: sums.into() })
}

/// Kurulum paketi penceresindeki uzun platform adı.
pub fn package_label(platform: &str) -> &'static str {
    match platform {
        "windows-x86_64" => "Windows (64 bit)",
        "windows-x86" => "Windows (32 bit)",
        "linux-x86_64" => "Linux 64 bit: Ubuntu 24.04, Debian 13 ve sonrası",
        "linux-x86" => "Linux 32 bit: Debian 12 ve sonrası",
        "linux-x86_64-pardus23" => "Pardus 23 / Debian 12 (64 bit)",
        _ => "Diğer",
    }
}

/// Panelde gösterilecek kısa platform adı.
pub fn platform_label(platform: &str) -> &'static str {
    match platform {
        "windows-x86_64" => "Windows 64 bit",
        "windows-x86" => "Windows 32 bit",
        "linux-x86_64" => "Linux 64 bit",
        "linux-x86" => "Linux 32 bit",
        "linux-x86_64-pardus23" => "Pardus 23",
        "" => "-",
        _ => "Diğer",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.4.2"), Some((1, 4, 2)));
        assert!(is_newer("v1.6.0", "1.5.1"));
        assert!(!is_newer("1.5.1", "1.5.1"));
        assert!(at_least("1.6.0", "1.6.0"));
        assert!(at_least("1.10.0", "1.6.0"));
        assert!(!at_least("1.5.1", "1.6.0"));
        assert!(!at_least("", "1.6.0"));
    }

    #[test]
    fn files() {
        assert_eq!(platform_of("linux", "x86_64", Some("pardus23")), "linux-x86_64-pardus23");
        assert_eq!(platform_of("linux", "x86_64", Some("")), "linux-x86_64");
        let f = client_files("1.6.0", "linux-x86_64-pardus23").unwrap();
        assert_eq!(f.file, "lab-istemci_1.6.0-1pardus23_amd64.deb");
        assert_eq!(f.sig(), "LINUX-PARDUS23-SHA256SUMS.txt.sig");
        assert_eq!(client_files("1.6.0", "windows-x86").unwrap().file, "LabKilit-Setup-1.6.0-x86.exe");
        assert_eq!(client_files("1.6.0", "linux-x86").unwrap().file, "lab-istemci_1.6.0-1_i386.deb");
        assert!(client_files("1.6.0", "macos-aarch64").is_none());
        assert!(client_files("1.6.0", &platform()).is_some() || !cfg!(any(windows, target_os = "linux")));
    }

    #[test]
    fn sums() {
        let list = format!("{}  dist/lab-istemci_1.6.0-1_amd64.deb\n{}  b.txt\n", "A".repeat(64), "b".repeat(64));
        assert_eq!(sum_for(&list, "lab-istemci_1.6.0-1_amd64.deb"), Some("a".repeat(64)));
        assert_eq!(sum_for(&list, "b.txt"), Some("b".repeat(64)));
        assert_eq!(sum_for(&list, "c.txt"), None);
    }
}
