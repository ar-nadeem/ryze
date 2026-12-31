//! TUTK sessions, framing, encryption and DTLS, on the local network only.

mod bytes;
pub mod codec;
mod crypto;
mod dtls;
mod frame;
mod helpers;
mod lan;
mod link;
mod net;
mod packets;
mod plain;
mod queue;
mod reliable;
mod session;
mod sweep;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

pub use crypto::{xxtea_decrypt, xxtea_decrypt_var};

use crate::transport::{Result, Target, Transport};
use lan::Lan;
use link::{Link, probes};
use packets::{Identity, PORT_LAN};
use plain::Plain;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sweep::{SWEEPER, Sweeper};

/// Limit of a discovery, and of the whole connection without DTLS.
const DISCOVERY: Duration = Duration::from_secs(5);
/// Limit of the LAN search when the saved address does not work.
const SEARCH: Duration = Duration::from_secs(3);

/// Connects to a camera on the local network, within `timeout`.
///
/// Any other address is refused with [`Error::Io`]; there are no relay or
/// lookup servers. If the camera does not answer at `target.host`, it is looked
/// up by its UID with [`find_on_lan`]; [`Transport::remote_addr`] then tells
/// where it was. A DTLS camera without a port in `host` may also need a sweep
/// of its ports, which takes up to a minute and goes on after a timeout, so
/// that a later call finds the result.
///
/// [`Error::Io`]: crate::transport::Error::Io
pub fn connect(target: &Target, timeout: Duration) -> Result<Box<dyn Transport>> {
    let dialer = Dialer {
        target,
        id: identity(target),
        lan: &Lan::detect,
        sweeper: &SWEEPER,
    };
    dialer.connect(Instant::now() + timeout)
}

/// Looks for a camera by its UID on the subnets of this computer. The reply
/// must name the UID or prove the key, or else be the only one.
pub fn find_on_lan(target: &Target, timeout: Duration) -> Result<SocketAddr> {
    let deadline = Instant::now() + timeout;
    lan::find(&identity(target), target.dtls, &Lan::detect(), deadline)
}

fn identity(target: &Target) -> Identity {
    Identity::new(&target.uid, &target.enr, &target.mac)
}

fn is_disco_reply(data: &[u8]) -> bool {
    packets::is_cc51_disco(data) || packets::is_disco_reply(&crypto::reverse_transcode_blob(data))
}

struct Dialer<'a> {
    target: &'a Target,
    id: Identity,
    lan: &'a dyn Fn() -> Lan,
    sweeper: &'a Arc<Sweeper>,
}

impl Dialer<'_> {
    fn connect(&self, deadline: Instant) -> Result<Box<dyn Transport>> {
        let (ip, port) = net::parse_host(&self.target.host)?;
        let first = match self.dial_saved(ip, port, deadline) {
            Ok(link) => return Ok(link),
            Err(e) => e,
        };
        let search = share(deadline, SEARCH);
        let found = lan::find(&self.id, self.target.dtls, &(self.lan)(), search);
        // Dialling a camera again that just turned us down would not help.
        let answered = matches!(first, Failed::Answered(_));
        if let Ok(found) = found
            && !(answered && found.ip() == ip)
            && let Ok(link) = self.dial(found.ip(), &[found.port(), PORT_LAN], deadline)
        {
            return Ok(link);
        }
        if !self.target.dtls || port.is_some() || answered {
            return Err(first.into());
        }
        let probes = probes(&self.id, &helpers::gen_session_id());
        let uid = &self.id.uid;
        let swept = self
            .sweeper
            .find(ip, uid, &probes, is_disco_reply, deadline);
        let Some(port) = swept else {
            return Err(first.into());
        };
        self.dial(ip, &[port], deadline).map_err(|e| {
            if let Failed::Silent(_) = e {
                self.sweeper.reject(ip, uid);
            }
            e.into()
        })
    }

    fn dial_saved(
        &self,
        ip: IpAddr,
        port: Option<u16>,
        deadline: Instant,
    ) -> std::result::Result<Box<dyn Transport>, Failed> {
        if let (true, Some(port)) = (self.target.dtls, port) {
            return self.dial(ip, &[port], deadline);
        }
        let uid = &self.id.uid;
        if let Some(port) = self.sweeper.known_port(ip, uid) {
            match self.dial(ip, &[port], deadline) {
                Err(Failed::Silent(_)) => self.sweeper.forget(ip, uid),
                other => return other,
            }
        }
        self.dial(ip, &[PORT_LAN], deadline)
    }

    fn dial(
        &self,
        ip: IpAddr,
        ports: &[u16],
        deadline: Instant,
    ) -> std::result::Result<Box<dyn Transport>, Failed> {
        let limit = share(deadline, DISCOVERY);
        let target = self.target;
        if !target.dtls {
            // The search port is the only one that answers a new connection.
            let broadcasts = (self.lan)().broadcasts_to(ip);
            let link = Plain::dial((ip, PORT_LAN).into(), &broadcasts, &target.uid, limit);
            return link
                .map(|l| Box::new(l) as Box<dyn Transport>)
                .map_err(Failed::Silent);
        }
        let found = link::discover(&self.id, ip, ports, limit).map_err(Failed::Silent)?;
        // One lost packet of a HL_BC keyframe would drop the whole of it.
        let resend = target.model == "HL_BC";
        let link = Link::start(found, self.id.clone(), &target.enr, resend, deadline);
        link.map(|l| Box::new(l) as Box<dyn Transport>)
            .map_err(Failed::Answered)
    }
}

/// `limit` from now, but no more than half of the time left.
fn share(deadline: Instant, limit: Duration) -> Instant {
    let now = Instant::now();
    now + limit.min(deadline.saturating_duration_since(now) / 2)
}

/// Why dialling failed: no answer to the discovery, or trouble after it.
#[derive(Debug)]
enum Failed {
    Silent(crate::transport::Error),
    Answered(crate::transport::Error),
}

impl From<Failed> for crate::transport::Error {
    fn from(f: Failed) -> Self {
        match f {
            Failed::Silent(e) | Failed::Answered(e) => e,
        }
    }
}
