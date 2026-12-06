//! SSRF guard for outbound connections made on behalf of users (own SMTP hosts).
//! Same address rules as the webhook guard in `tular-referral`.

use crate::{
    Config,
    error::{Result, invalid},
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Public means: reachable from the internet, not loopback, private, link-local,
/// CGNAT, unique-local, multicast, unspecified or otherwise reserved.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && (o[1] & 0b1111_1110) == 18)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        || (s[0] == 0x0064 && s[1] == 0xff9b)
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0))
}

/// In hosted mode: resolve `host:port` and reject it unless every address is public (and the
/// host is not this server itself). Selfhost: no restriction. Call again right before connecting
/// so a DNS change after validation does not slip through.
pub async fn check_host(cfg: &Config, host: &str, port: u16) -> Result<()> {
    if !cfg.is_hosted() {
        return Ok(());
    }
    let blocked = || {
        invalid(
            "smtp_url",
            "blocked_destination",
            "SMTP host must be a public address",
        )
    };
    let host = host.trim().trim_matches(['[', ']']);
    if let Ok(own) = url::Url::parse(&cfg.base_url)
        && own.host_str().is_some_and(|h| h.eq_ignore_ascii_case(host))
    {
        return Err(blocked());
    }
    let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| {
                invalid(
                    "smtp_url",
                    "unresolvable_host",
                    "SMTP host does not resolve",
                )
            })?
            .collect(),
    };
    if addrs.is_empty() {
        return Err(invalid(
            "smtp_url",
            "unresolvable_host",
            "SMTP host does not resolve",
        ));
    }
    if addrs.iter().any(|a| !is_public_ip(a.ip())) {
        return Err(blocked());
    }
    Ok(())
}
