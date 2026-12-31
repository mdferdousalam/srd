//! Asks a STUN server for our public address (RFC 8489, Binding only).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use srd_proto::bytes::Bytes;
use tokio::net::UdpSocket;
use tokio::time::timeout;

const COOKIE: u32 = 0x2112_A442;

/// `url` looks like `stun:host:port`. IPv4 only: IPv6 rarely needs it.
pub async fn public_address(socket: &UdpSocket, url: &str) -> Option<SocketAddr> {
    let host = url.strip_prefix("stun:")?;
    let host = host.split('?').next()?;
    let target = if host.contains(':') {
        host.to_owned()
    } else {
        format!("{host}:3478")
    };
    let lookup = tokio::net::lookup_host(target);
    let mut found = timeout(Duration::from_secs(1), lookup).await.ok()?.ok()?;
    let server = found.find(SocketAddr::is_ipv4)?;

    let id = Bytes::<12>::random().0;
    let mut request = vec![0, 1, 0, 0];
    request.extend_from_slice(&COOKIE.to_be_bytes());
    request.extend_from_slice(&id);
    let mut buf = [0; 512];
    for _ in 0..3 {
        socket.send_to(&request, server).await.ok()?;
        if let Ok(Ok((n, from))) =
            timeout(Duration::from_millis(250), socket.recv_from(&mut buf)).await
            && from == server
            && let Some(address) = parse(&buf[..n], &id)
        {
            return Some(address);
        }
    }
    None
}

fn parse(packet: &[u8], id: &[u8; 12]) -> Option<SocketAddr> {
    let (header, mut rest) = packet.split_at_checked(20)?;
    if header[..2] != [1, 1] || header[4..8] != COOKIE.to_be_bytes() || header[8..] != id[..] {
        return None;
    }
    while let Some((head, tail)) = rest.split_first_chunk::<4>() {
        let kind = u16::from_be_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let value = tail.get(..len)?;
        // XOR-MAPPED-ADDRESS with an IPv4 address.
        if kind == 0x0020 && len == 8 && value[1] == 1 {
            let port = u16::from_be_bytes([value[2], value[3]]) ^ (COOKIE >> 16) as u16;
            let ip = u32::from_be_bytes(value[4..8].try_into().ok()?) ^ COOKIE;
            return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port));
        }
        rest = tail.get(len.next_multiple_of(4)..)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_rfc_5769_example_and_rejects_noise() {
        let id = [
            0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae,
        ];
        let mut p = vec![1, 1, 0, 12, 0x21, 0x12, 0xa4, 0x42];
        p.extend_from_slice(&id);
        p.extend_from_slice(&[0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]);
        assert_eq!(parse(&p, &id), Some("192.0.2.1:32853".parse().unwrap()));
        assert_eq!(parse(&p, &[0; 12]), None);
        for n in 0..p.len() {
            assert_eq!(parse(&p[..n], &id), None);
        }
    }
}
