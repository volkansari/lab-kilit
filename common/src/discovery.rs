//! UDP yayını ile yerel ağda yönetim panelini bulma.

use std::net::{IpAddr, UdpSocket};
use std::time::Duration;

use crate::DISCOVERY_PORT;

const REQ: &[u8] = b"LABKILIT_SUNUCU_KIM";
const RESP: &[u8] = b"LABKILIT_SUNUCU_BENIM";

/// Yönetim panelinde çalışır: keşif isteklerine yanıt verir.
pub fn run_responder() -> std::io::Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT))?;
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
    Ok(())
}

/// İstemcide çalışır: yayın yapıp yanıt veren sunucunun IP adresini döndürür.
pub fn discover(timeout: Duration) -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.set_broadcast(true).ok()?;
    sock.set_read_timeout(Some(timeout)).ok()?;
    sock.send_to(REQ, ("255.255.255.255", DISCOVERY_PORT)).ok()?;
    // Aynı makinede test için yerel adrese de sor.
    let _ = sock.send_to(REQ, ("127.0.0.1", DISCOVERY_PORT));
    let mut buf = [0u8; 64];
    loop {
        match sock.recv_from(&mut buf) {
            Ok((n, src)) if &buf[..n] == RESP => return Some(src.ip()),
            Ok(_) => continue,
            Err(_) => return None,
        }
    }
}
