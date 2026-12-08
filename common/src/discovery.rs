//! Ağda yönetim panelini bulma (UDP 7879).
//!
//! 1. Hızlı arama: genel yayın (255.255.255.255), her ağ kartının kendi ağına yönlendirilmiş yayın ve
//!    son bulunan sunucu adresi sorulur.
//! 2. Geniş arama (panel başka bir IP grubundaysa, ör. istemci 10.0.0.2 ve panel 192.168.7.252):
//!    yayın yönlendiricilerden geçmediği için diğer ağlardaki adreslere tek tek sorulur. Taranan
//!    ağlar: kartların /16 aralığı ve 192.168.0.0/16, 172.16.0.0/16, 10.0.0.0/16. Hız sınırlıdır ve
//!    ilk yanıtta durur. 10.0.0.0/8'in ya da 172.16.0.0/12'nin tamamı (milyonlarca adres) taranmaz;
//!    panel orada ise sunucu adresini kurulumda yazın.
//!
//! Sunucu bir kez bulununca adresi istemcide saklanır; sonraki açılışlarda önce ona sorulur.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::DISCOVERY_PORT;

const REQ: &[u8] = b"LABKILIT_SUNUCU_KIM";
const RESP: &[u8] = b"LABKILIT_SUNUCU_BENIM";

/// Geniş aramada taranan ağlar (kartların kendi /16 aralıklarından sonra).
pub const WIDE_RANGES: [Ipv4Addr; 3] = [Ipv4Addr::new(192, 168, 0, 0), Ipv4Addr::new(172, 16, 0, 0), Ipv4Addr::new(10, 0, 0, 0)];

/// Geniş aramada saniyede gönderilen en fazla istek (~3 Mbit/s).
pub const SCAN_RATE: u32 = 5000;

/// Yönetim panelinde çalışır: keşif isteklerine yanıt verir (hangi ağdan gelirse gelsin).
pub fn run_responder() -> std::io::Result<()> {
    run_responder_on(SocketAddr::from(([0, 0, 0, 0], DISCOVERY_PORT))).map(|_| ())
}

fn run_responder_on(addr: SocketAddr) -> std::io::Result<SocketAddr> {
    let sock = UdpSocket::bind(addr)?;
    let local = sock.local_addr()?;
    std::thread::spawn(move || {
        let mut buf = [0u8; 64];
        loop {
            if let Ok((n, src)) = sock.recv_from(&mut buf) {
                if &buf[..n] == REQ {
                    let _ = sock.send_to(RESP, src);
                }
            }
        }
    });
    Ok(local)
}

fn socket() -> Option<UdpSocket> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.set_broadcast(true).ok()?;
    Some(sock)
}

fn reply(sock: &UdpSocket, buf: &mut [u8; 64]) -> Option<Result<IpAddr, ()>> {
    match sock.recv_from(buf) {
        Ok((n, src)) if &buf[..n] == RESP => Some(Ok(src.ip())),
        Ok(_) => Some(Err(())),
        Err(_) => None,
    }
}

/// Hızlı arama. `targets`: ağ kartlarının yönlendirilmiş yayın adresleri ve son bilinen sunucu.
pub fn discover(timeout: Duration, targets: &[Ipv4Addr]) -> Option<IpAddr> {
    let sock = socket()?;
    sock.set_read_timeout(Some(timeout)).ok()?;
    let _ = sock.send_to(REQ, ("255.255.255.255", DISCOVERY_PORT));
    // Aynı makinede test için yerel adrese de sor.
    let _ = sock.send_to(REQ, ("127.0.0.1", DISCOVERY_PORT));
    for t in targets {
        let _ = sock.send_to(REQ, (*t, DISCOVERY_PORT));
    }
    let mut buf = [0u8; 64];
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        match reply(&sock, &mut buf) {
            Some(Ok(ip)) => return Some(ip),
            Some(Err(())) => continue,
            None => return None,
        }
    }
    None
}

/// Geniş aramada sorulacak /24 ağları (başlangıç adresleri, sırayla). Kartların kendi ağları
/// yayınla zaten sorulduğu için atlanır. `local`: kartların (IPv4, önek) değerleri.
pub fn wide_networks(local: &[(Ipv4Addr, u8)]) -> Vec<Ipv4Addr> {
    let mask = |p: u8| if p == 0 { 0 } else { u32::MAX << (32 - u32::from(p.min(32))) };
    let covered = |net: u32| local.iter().any(|(ip, p)| (1..=24).contains(p) && net & mask(*p) == u32::from(*ip) & mask(*p));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let sixteens = local
        .iter()
        .filter(|(ip, _)| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local())
        .map(|(ip, _)| u32::from(*ip) & 0xFFFF_0000)
        .chain(WIDE_RANGES.iter().map(|r| u32::from(*r)));
    for base in sixteens {
        for third in 0..=255u32 {
            let net = base | (third << 8);
            if !covered(net) && seen.insert(net) {
                out.push(Ipv4Addr::from(net));
            }
        }
    }
    out
}

/// Geniş arama: verilen /24 ağlarının her adresine (1–254) sorar; ilk yanıtta durur.
pub fn scan(networks: &[Ipv4Addr]) -> Option<IpAddr> {
    scan_with(networks, DISCOVERY_PORT, SCAN_RATE)
}

fn scan_with(networks: &[Ipv4Addr], port: u16, rate: u32) -> Option<IpAddr> {
    let sock = socket()?;
    sock.set_nonblocking(true).ok()?;
    let mut buf = [0u8; 64];
    // 20 ms'lik dilimler hâlinde gönderilir; aralarda yanıtlar okunur.
    let batch = (rate / 50).max(1) as usize;
    let mut sent = 0usize;
    let mut slice_start = Instant::now();
    for net in networks {
        let base = u32::from(*net) & 0xFFFF_FF00;
        for host in 1..=254u32 {
            let _ = sock.send_to(REQ, (Ipv4Addr::from(base | host), port));
            sent += 1;
            if sent.is_multiple_of(batch) {
                while let Some(r) = reply(&sock, &mut buf) {
                    if let Ok(ip) = r {
                        return Some(ip);
                    }
                }
                let left = Duration::from_millis(20).saturating_sub(slice_start.elapsed());
                std::thread::sleep(left);
                slice_start = Instant::now();
            }
        }
    }
    // Geç gelen yanıtlar
    sock.set_nonblocking(false).ok()?;
    sock.set_read_timeout(Some(Duration::from_millis(300))).ok()?;
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        match reply(&sock, &mut buf) {
            Some(Ok(ip)) => return Some(ip),
            Some(Err(())) => {}
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_networks_cover_other_groups() {
        let local = [(Ipv4Addr::new(10, 0, 0, 2), 24)];
        let nets = wide_networks(&local);
        // Panel başka bir IP grubunda (192.168.7.252) olsa da sorulur.
        assert!(nets.contains(&Ipv4Addr::new(192, 168, 7, 0)));
        // Kendi /16'sındaki diğer ağlar önce gelir; kendi ağı (yayınla soruluyor) atlanır.
        assert_eq!(nets[0], Ipv4Addr::new(10, 0, 1, 0));
        assert!(!nets.contains(&Ipv4Addr::new(10, 0, 0, 0)));
        // 10.0.0.0/16 iki kez eklenmez: kendi /16 + 3 ağ, kendi /24 hariç.
        assert_eq!(nets.len(), 3 * 256 - 1);
        // /16 ağdaki bilgisayar: kendi /16'sının tamamı yayınla sorulur.
        let nets = wide_networks(&[(Ipv4Addr::new(192, 168, 5, 9), 16)]);
        assert!(!nets.iter().any(|n| n.octets()[..2] == [192, 168]));
        assert!(nets.contains(&Ipv4Addr::new(10, 0, 200, 0)));
    }

    #[test]
    fn scan_finds_responder() {
        let addr = run_responder_on(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let found = scan_with(&[Ipv4Addr::new(127, 0, 0, 0)], addr.port(), 2000);
        assert_eq!(found, Some(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }
}
