//! Wake on LAN / Wake on WLAN: kapalı ya da uykudaki bilgisayarı "sihirli paket" ile uyandırma.
//!
//! Sihirli paket 6 bayt `FF` ve ardından hedef MAC adresinin 16 kez tekrarıdır. Ağ kartı (kablolu
//! ya da kablosuz) bilgisayar kapalıyken bu paketi görünce bilgisayarı açar. Paket UDP yayınıyla
//! (7 ve 9 numaralı portlar) gönderilir; uyuyan bilgisayarın IP adresi olmadığından yayın gerekir.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

use serde::{Deserialize, Serialize};

/// Bir ağ kartı (istemci panele bildirir; panel bilgisayar kapalıyken de saklar).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NetIface {
    pub name: String,
    /// "AA:BB:CC:DD:EE:FF"
    pub mac: String,
    /// Kablosuz (Wi-Fi) kart
    pub wireless: bool,
    /// Kartın IPv4 adresi ve ağ öneki (bağlı değilse boş / 0)
    pub ipv4: String,
    pub prefix: u8,
}

impl NetIface {
    /// Kartın bağlı olduğu ağın yayın adresi (ör. 192.168.1.255).
    pub fn broadcast(&self) -> Option<Ipv4Addr> {
        directed_broadcast(self.ipv4.parse().ok()?, self.prefix)
    }
}

/// "aa:bb:cc:dd:ee:ff", "AA-BB-CC-DD-EE-FF", "aabb.ccdd.eeff" ya da "AABBCCDDEEFF".
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut mac = [0u8; 6];
    for (i, b) in mac.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    // Boş ve çok noktaya yayın adresleri gerçek bir kartın adresi değildir.
    (mac != [0; 6] && mac[0] & 1 == 0).then_some(mac)
}

pub fn format_mac(mac: &[u8; 6]) -> String {
    mac.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

pub fn magic_packet(mac: &[u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(mac);
    }
    p
}

/// IP adresi ve ağ önekinden yönlendirilmiş yayın adresi. /31 ve /32 ağlarda yayın yoktur.
pub fn directed_broadcast(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    if !(1..=30).contains(&prefix) || ip.is_loopback() || ip.is_unspecified() {
        return None;
    }
    let mask = u32::MAX << (32 - prefix);
    Some(Ipv4Addr::from(u32::from(ip) | !mask))
}

/// `ip` adresi `bcast` yayın adresinin ağında mı (önek `prefix`)?
pub fn same_subnet(ip: Ipv4Addr, bcast: Ipv4Addr, prefix: u8) -> bool {
    if !(1..=30).contains(&prefix) {
        return false;
    }
    let mask = u32::MAX << (32 - prefix);
    u32::from(ip) & mask == u32::from(bcast) & mask
}

/// Sihirli paketleri genel yayına (255.255.255.255) ve verilen yayın adreslerine, 9 ve 7 numaralı
/// portlara üçer kez gönderir. Gönderilebilen paket sayısını döndürür.
pub fn send(macs: &[[u8; 6]], broadcasts: &[Ipv4Addr]) -> usize {
    let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return 0 };
    if sock.set_broadcast(true).is_err() {
        return 0;
    }
    let mut targets = vec![Ipv4Addr::BROADCAST];
    for b in broadcasts {
        if !targets.contains(b) {
            targets.push(*b);
        }
    }
    let mut sent = 0;
    for _ in 0..3 {
        for mac in macs {
            let packet = magic_packet(mac);
            for t in &targets {
                for port in [9, 7] {
                    if sock.send_to(&packet, SocketAddrV4::new(*t, port)).is_ok() {
                        sent += 1;
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_formats() {
        let m = [0x00, 0x1A, 0x2B, 0x3C, 0x4D, 0x5E];
        for s in ["00:1a:2b:3c:4d:5e", "00-1A-2B-3C-4D-5E", "001a.2b3c.4d5e", "001A2B3C4D5E"] {
            assert_eq!(parse_mac(s), Some(m), "{s}");
        }
        assert_eq!(format_mac(&m), "00:1A:2B:3C:4D:5E");
        assert_eq!(parse_mac("00:00:00:00:00:00"), None);
        assert_eq!(parse_mac("01:00:5E:00:00:01"), None);
        assert_eq!(parse_mac("00:1a:2b:3c:4d"), None);
        assert_eq!(parse_mac("zz:1a:2b:3c:4d:5e"), None);
    }

    #[test]
    fn packet_layout() {
        let m = [1, 2, 3, 4, 5, 6];
        let p = magic_packet(&m);
        assert_eq!(&p[..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(&p[6 + i * 6..12 + i * 6], &m);
        }
    }

    #[test]
    fn broadcast_addresses() {
        let ip: Ipv4Addr = "10.0.5.23".parse().unwrap();
        assert_eq!(directed_broadcast(ip, 24), Some("10.0.5.255".parse().unwrap()));
        assert_eq!(directed_broadcast(ip, 16), Some("10.0.255.255".parse().unwrap()));
        assert_eq!(directed_broadcast(ip, 32), None);
        assert_eq!(directed_broadcast(ip, 0), None);
        let b: Ipv4Addr = "10.0.5.255".parse().unwrap();
        assert!(same_subnet("10.0.5.80".parse().unwrap(), b, 24));
        assert!(!same_subnet("10.0.6.80".parse().unwrap(), b, 24));
        let nic = NetIface { ipv4: "192.168.1.40".into(), prefix: 22, ..Default::default() };
        assert_eq!(nic.broadcast(), Some("192.168.3.255".parse().unwrap()));
    }
}
