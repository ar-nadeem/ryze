//! Finds a camera by its UID on the subnets this computer is connected to, for
//! when its saved address is stale.

use super::crypto::{reverse_transcode_blob, reverse_transcode_partial, transcode_partial};
use super::helpers::gen_session_id;
use super::link::probes;
use super::net::{Udp, is_local};
use super::packets::{self as pk, Identity, PORT_CC51, PORT_LAN};
use crate::transport::{Error, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

/// Where to look.
#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Lan {
    broadcast: Vec<IpAddr>,
    /// First and last (broadcast) address of each subnet.
    subnets: Vec<(Ipv4Addr, Ipv4Addr)>,
    /// Every address of the subnets, for networks that drop broadcasts.
    hosts: Vec<IpAddr>,
}

impl Lan {
    /// The subnets of all running network interfaces.
    pub fn detect() -> Lan {
        let mut lan = Lan::default();
        for interface in if_addrs::get_if_addrs().unwrap_or_default() {
            // Point-to-point links are VPNs, which lead elsewhere.
            if interface.is_oper_up()
                && !interface.is_p2p()
                && let if_addrs::IfAddr::V4(v4) = interface.addr
            {
                lan.add(v4.ip, v4.prefixlen);
            }
        }
        lan
    }

    fn add(&mut self, ip: Ipv4Addr, prefix: u8) {
        if ip.is_loopback() || !is_local(ip.into()) || !(8..=30).contains(&prefix) {
            return;
        }
        let range = |prefix: u8| {
            let mask = u32::MAX << (32 - prefix);
            (ip.to_bits() & mask, ip.to_bits() | !mask)
        };
        let (network, broadcast) = range(prefix);
        self.subnets
            .push((Ipv4Addr::from_bits(network), Ipv4Addr::from_bits(broadcast)));
        // Of a very large subnet, only the nearest 254 addresses.
        let (first, last) = range(if prefix >= 22 { prefix } else { 24 });
        self.broadcast.push(Ipv4Addr::from_bits(broadcast).into());
        let hosts = (first + 1..last).map(Ipv4Addr::from_bits);
        self.hosts
            .extend(hosts.filter(|&h| h != ip).map(IpAddr::from));
    }

    /// The broadcast addresses that reach `ip`.
    pub fn broadcasts_to(&self, ip: IpAddr) -> Vec<IpAddr> {
        let IpAddr::V4(ip) = ip else {
            return vec![];
        };
        let subnets = self.subnets.iter();
        subnets
            .filter(|(first, last)| (first..=last).contains(&&ip))
            .map(|&(_, last)| last.into())
            .collect()
    }

    #[cfg(test)]
    pub fn of(hosts: &[IpAddr]) -> Lan {
        Lan {
            broadcast: vec![],
            subnets: vec![],
            hosts: hosts.to_vec(),
        }
    }
}

/// How sure a reply makes us that it is the camera we look for.
#[derive(Debug, PartialEq, Eq)]
enum Match {
    /// It names the UID or proves that it knows our key.
    Sure,
    /// It answered a question put to our UID, but does not say who it is.
    Likely,
}

/// Judges a reply to our probes.
fn check(id: &Identity, dtls: bool, data: &[u8]) -> Option<Match> {
    let msg = if !dtls {
        reverse_transcode_partial(data)
    } else if data.starts_with(pk::MAGIC_CC51) {
        if !pk::is_cc51_disco(data) {
            return None;
        }
        return Some(match id.checksum(&data[..32]) == data[32..52] {
            true => Match::Sure,
            false => Match::Likely,
        });
    } else {
        reverse_transcode_blob(data)
    };
    if !pk::is_disco_reply(&msg) {
        return None;
    }
    let uid = id.uid.as_bytes();
    match msg.get(16..36) {
        Some(name) if !uid.is_empty() && name.starts_with(&uid[..uid.len().min(20)]) => {
            Some(Match::Sure)
        }
        // Another camera's name.
        Some(name) if name.iter().all(u8::is_ascii_alphanumeric) => None,
        _ => Some(Match::Likely),
    }
}

/// Searches until `deadline`. Without a sure match, a likely one counts if it
/// is the only one.
pub(super) fn find(id: &Identity, dtls: bool, lan: &Lan, deadline: Instant) -> Result<SocketAddr> {
    let sid = gen_session_id();
    let udp = Udp::open(match lan.hosts.first() {
        Some(ip) => *ip,
        None => Ipv4Addr::UNSPECIFIED.into(),
    })?;
    udp.allow_broadcast()?;
    let [iotc, cc51] = probes(id, &sid);
    let search = transcode_partial(&pk::connect_by_uid(pk::STAGE_SEARCH, &id.uid, &sid));
    let probe = |ip: IpAddr| {
        let list: &[(&[u8], u16)] = match dtls {
            true => &[(&iotc, PORT_LAN), (&cc51, PORT_LAN), (&cc51, PORT_CC51)],
            false => &[(&search, PORT_LAN)],
        };
        for (probe, port) in list {
            let _ = udp.send(probe, (ip, *port).into());
        }
    };

    let mut likely: Vec<SocketAddr> = Vec::new();
    let mut listen = |until: Instant| -> Result<Option<SocketAddr>> {
        while let Some((data, from)) = udp.recv(until.min(deadline))? {
            match check(id, dtls, &data) {
                Some(Match::Sure) => return Ok(Some(from)),
                Some(Match::Likely) if likely.iter().all(|a| a.ip() != from.ip()) => {
                    likely.push(from);
                }
                _ => {}
            }
        }
        Ok(None)
    };
    while Instant::now() < deadline {
        lan.broadcast.iter().for_each(|&ip| probe(ip));
        if let Some(addr) = listen(Instant::now() + Duration::from_millis(300))? {
            return Ok(addr);
        }
        lan.hosts.iter().for_each(|&ip| probe(ip));
        if let Some(addr) = listen(Instant::now() + Duration::from_millis(700))? {
            return Ok(addr);
        }
    }
    match likely[..] {
        [addr] => Ok(addr),
        _ => Err(Error::Timeout),
    }
}

#[cfg(test)]
mod tests {
    use super::super::bytes::{put, put16};
    use super::super::crypto::transcode_blob;
    use super::*;

    #[test]
    fn broadcasts_reach_their_own_subnet_only() {
        let mut lan = Lan::default();
        lan.add(Ipv4Addr::new(192, 168, 1, 7), 24);
        lan.add(Ipv4Addr::new(10, 0, 4, 9), 22);
        let to = |ip: &str| lan.broadcasts_to(ip.parse().unwrap());
        assert_eq!(to("192.168.1.40"), ["192.168.1.255".parse::<IpAddr>().unwrap()]);
        assert_eq!(to("10.0.6.1"), ["10.0.7.255".parse::<IpAddr>().unwrap()]);
        assert!(to("192.168.2.40").is_empty());
        assert!(to("fe80::1").is_empty());
    }

    #[test]
    fn subnets() {
        let mut lan = Lan::default();
        for (ip, prefix) in [
            ([127, 0, 0, 1], 8),
            ([203, 0, 113, 5], 24), // public
            ([100, 64, 0, 9], 10),  // provider or VPN network
            ([10, 9, 0, 2], 32),
        ] {
            lan.add(ip.into(), prefix);
        }
        assert_eq!(lan, Lan::default());

        lan.add([192, 168, 7, 20].into(), 24);
        assert_eq!(lan.broadcast, [IpAddr::from([192, 168, 7, 255])]);
        assert_eq!(lan.hosts.len(), 253);
        assert!(!lan.hosts.contains(&[192, 168, 7, 20].into()));

        lan.add([10, 1, 2, 3].into(), 8);
        assert_eq!(lan.broadcast[1], IpAddr::from([10, 255, 255, 255]));
        assert_eq!(lan.hosts.len(), 2 * 253);
        assert!(
            lan.hosts
                .iter()
                .chain(&lan.broadcast)
                .all(|&ip| is_local(ip))
        );
    }

    #[test]
    fn detected_addresses_are_local() {
        let lan = Lan::detect();
        assert!(
            lan.hosts
                .iter()
                .chain(&lan.broadcast)
                .all(|&ip| is_local(ip))
        );
    }

    #[test]
    fn replies() {
        let id = Identity::new("TESTUID0123456789AB", "enr", "mac");
        let iotc = |name: &[u8]| {
            let mut b = vec![0; 60];
            put16(&mut b, 8, pk::CMD_DISCO_RES);
            put(&mut b, 16, name);
            b
        };
        let other = b"OTHERUID0123456789ABC";
        for (name, want) in [
            (&b"TESTUID0123456789AB"[..], Some(Match::Sure)),
            (&other[..20], None),
            (b"", Some(Match::Likely)),
        ] {
            assert_eq!(check(&id, true, &transcode_blob(&iotc(name))), want);
            assert_eq!(check(&id, false, &transcode_partial(&iotc(name))), want);
        }
        let mut cc51 = id.cc51_disco(&[1; 8], 1, 7);
        assert_eq!(check(&id, true, &cc51), Some(Match::Sure));
        cc51[40] ^= 1;
        assert_eq!(check(&id, true, &cc51), Some(Match::Likely));
        assert_eq!(check(&id, true, &cc51[..51]), None);
        assert_eq!(check(&id, true, b"junk"), None);
        assert_eq!(check(&id, false, &[]), None);
    }
}
