//! Kilit ekranındaki tahta QR kodu: telefon okutunca tahtanın adını, IP ve MAC adresini, sınıfını
//! öğrenir; 5 haneli kodu gösterir ve o sınıfa dosya gönderir (bkz. `mobil/lib/tahta.dart`).
//!
//! Biçim: `labkilit://tahta?ad=<ad>&ip=<ip>&mac=<mac>&g=<sınıf>&c=<bilgisayar kimliği>`
//! QR kodu gizli bilgi içermez; kilit açmak için telefondaki öğretmen anahtarı gerekir.

use crate::totp::percent_encode;
use crate::wol::NetIface;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TahtaQr {
    /// Bilgisayar adı
    pub ad: String,
    pub ip: String,
    pub mac: String,
    /// Sınıf (grup); yoksa boş
    pub grup: String,
    /// Bilgisayarın kalıcı kimliği (buluttaki `bilgisayarlar/{kimlik}`)
    pub kimlik: String,
}

impl TahtaQr {
    /// Ağ kartlarından IPv4 adresi olanı (kablolu öncelikli) seçer.
    pub fn new(ad: &str, grup: &str, kimlik: &str, nics: &[NetIface]) -> TahtaQr {
        let nic = nics
            .iter()
            .filter(|n| !n.ipv4.is_empty())
            .min_by_key(|n| n.wireless)
            .or_else(|| nics.first());
        let ip = nic
            .map(|n| n.ipv4.clone())
            .filter(|ip| !ip.is_empty())
            .or_else(|| crate::net::local_ip().map(|i| i.to_string()))
            .unwrap_or_default();
        TahtaQr {
            ad: ad.to_string(),
            ip,
            mac: nic.map(|n| n.mac.clone()).unwrap_or_default(),
            grup: grup.to_string(),
            kimlik: kimlik.to_string(),
        }
    }

    pub fn uri(&self) -> String {
        format!(
            "labkilit://tahta?ad={}&ip={}&mac={}&g={}&c={}",
            percent_encode(self.ad.trim()),
            percent_encode(&self.ip),
            percent_encode(&self.mac),
            percent_encode(self.grup.trim()),
            percent_encode(&self.kimlik)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nic(mac: &str, ip: &str, wireless: bool) -> NetIface {
        NetIface { name: "eth".into(), mac: mac.into(), wireless, ipv4: ip.into(), prefix: 24 }
    }

    #[test]
    fn uri_matches_mobile_vector() {
        // mobil/test/tahta_test.dart aynı dizeyi çözer.
        let q = TahtaQr {
            ad: "Tahta 10-A".into(),
            ip: "192.168.7.21".into(),
            mac: "AA:BB:CC:DD:EE:FF".into(),
            grup: "10-A".into(),
            kimlik: "k7Xp2Qa9".into(),
        };
        assert_eq!(q.uri(), "labkilit://tahta?ad=Tahta%2010-A&ip=192.168.7.21&mac=AA%3ABB%3ACC%3ADD%3AEE%3AFF&g=10-A&c=k7Xp2Qa9");
    }

    #[test]
    fn picks_wired_card_with_address() {
        let nics = [nic("11:11:11:11:11:11", "", false), nic("22:22:22:22:22:22", "10.0.0.5", true), nic("33:33:33:33:33:33", "10.0.0.6", false)];
        let q = TahtaQr::new("PC", "", "x", &nics);
        assert_eq!((q.ip.as_str(), q.mac.as_str()), ("10.0.0.6", "33:33:33:33:33:33"));
    }
}
