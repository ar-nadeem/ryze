//! Finds the UDP port of a camera that does not answer on the LAN search port.
//!
//! The Floodlight V2 (HL_CFL2) answers discovery only on its own port, which
//! changes when it reboots. A sweep sends the probes to every port and takes
//! the source port of the first reply. The camera answers a direct probe only
//! some of the time, and late, so a read window follows each burst. A full
//! pass takes about 50 s.

use super::net::Udp;
use super::queue::{lock, wait};
use std::collections::HashMap;
use std::net::IpAddr;
use std::ops::Range;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

const BURST: usize = 256;
const WINDOW: Duration = Duration::from_millis(200);

#[derive(Default)]
struct State {
    /// Found by the last sweep.
    port: Option<u16>,
    /// When the last sweep found nothing.
    failed: Option<Instant>,
    running: bool,
}

type Key = (IpAddr, String);

/// Remembers the ports it found. A sweep runs on its own thread and may
/// outlive the caller, so its result still helps the next attempt.
pub(super) struct Sweeper {
    states: Mutex<HashMap<Key, State>>,
    done: Condvar,
    ports: Range<u32>,
    budget: Duration,
    /// Keeps a reconnect loop from sweeping again right after a failure.
    backoff: Duration,
}

pub(super) static SWEEPER: LazyLock<Arc<Sweeper>> = LazyLock::new(|| {
    Sweeper::new(
        1024..65536,
        Duration::from_secs(60),
        Duration::from_secs(600),
    )
});

impl Sweeper {
    pub fn new(ports: Range<u32>, budget: Duration, backoff: Duration) -> Arc<Sweeper> {
        Arc::new(Sweeper {
            states: Mutex::default(),
            done: Condvar::new(),
            ports,
            budget,
            backoff,
        })
    }

    pub fn known_port(&self, ip: IpAddr, uid: &str) -> Option<u16> {
        lock(&self.states).get(&(ip, uid.into()))?.port
    }

    /// The camera does not answer on its known port any more.
    pub fn forget(&self, ip: IpAddr, uid: &str) {
        if let Some(state) = lock(&self.states).get_mut(&(ip, uid.into())) {
            state.port = None;
        }
    }

    /// The camera answered the sweep but not the discovery after it.
    pub fn reject(&self, ip: IpAddr, uid: &str) {
        if let Some(state) = lock(&self.states).get_mut(&(ip, uid.into())) {
            state.port = None;
            state.failed = Some(Instant::now());
        }
    }

    /// Sweeps `ip`, or waits for the sweep that is running already.
    pub fn find(
        self: &Arc<Self>,
        ip: IpAddr,
        uid: &str,
        probes: &[Vec<u8>],
        is_reply: fn(&[u8]) -> bool,
        deadline: Instant,
    ) -> Option<u16> {
        let key: Key = (ip, uid.into());
        let mut states = lock(&self.states);
        loop {
            let state = states.entry(key.clone()).or_default();
            if state.port.is_some() {
                return state.port;
            }
            if !state.running {
                if state.failed.is_some_and(|t| t.elapsed() < self.backoff) {
                    return None;
                }
                state.running = true;
                let (this, key, probes) = (self.clone(), key.clone(), probes.to_vec());
                std::thread::spawn(move || {
                    let port = this.sweep(ip, &probes, is_reply);
                    let state = State {
                        port,
                        failed: port.is_none().then(Instant::now),
                        running: false,
                    };
                    lock(&this.states).insert(key, state);
                    this.done.notify_all();
                });
            }
            let expired;
            (states, expired) = wait(&self.done, states, Some(deadline));
            if expired {
                return None;
            }
        }
    }

    fn sweep(&self, ip: IpAddr, probes: &[Vec<u8>], is_reply: fn(&[u8]) -> bool) -> Option<u16> {
        let udp = Udp::open(ip).ok()?;
        let deadline = Instant::now() + self.budget;
        while Instant::now() < deadline {
            for start in self.ports.clone().step_by(BURST) {
                if Instant::now() >= deadline {
                    break;
                }
                for port in start..self.ports.end.min(start + BURST as u32) {
                    for probe in probes {
                        let _ = udp.send(probe, (ip, port as u16).into());
                    }
                }
                // All replies come to this one socket, so one that is late is
                // read in a later window.
                let until = Instant::now() + WINDOW;
                while let Some((data, from)) = udp.recv(until).ok()? {
                    if from.ip() == ip && is_reply(&data) {
                        return Some(from.port());
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::test_ip;
    use super::*;
    use std::net::UdpSocket;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn is_reply(b: &[u8]) -> bool {
        b == b"here"
    }

    /// Answers the first probe with junk and the later ones properly.
    fn camera(answers: bool) -> (IpAddr, u32, Arc<AtomicU32>) {
        let ip = test_ip();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        let probes = Arc::new(AtomicU32::new(0));
        let count = probes.clone();
        std::thread::spawn(move || {
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            while let Ok((_, from)) = socket.recv_from(&mut [0; 100]) {
                let first = count.fetch_add(1, Ordering::SeqCst) == 0;
                if answers {
                    let reply: &[u8] = if first { b"junk" } else { b"here" };
                    let _ = socket.send_to(reply, from);
                }
            }
        });
        (ip, port.into(), probes)
    }

    fn find(s: &Arc<Sweeper>, ip: IpAddr, wait: Duration) -> Option<u16> {
        s.find(
            ip,
            "uid",
            &[b"probe".to_vec()],
            is_reply,
            Instant::now() + wait,
        )
    }

    fn around(port: u32) -> Range<u32> {
        port.saturating_sub(300)..(port + 20).min(65536)
    }

    #[test]
    fn finds_and_remembers() {
        let (ip, port, probes) = camera(true);
        let s = Sweeper::new(around(port), Duration::from_secs(5), Duration::ZERO);
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| find(&s, ip, Duration::from_secs(5)));
            let b = scope.spawn(|| find(&s, ip, Duration::from_secs(5)));
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!((a, b), (Some(port as u16), Some(port as u16)));
        let sent = probes.load(Ordering::SeqCst);
        assert_eq!(find(&s, ip, Duration::ZERO), a);
        assert_eq!(probes.load(Ordering::SeqCst), sent); // no second sweep

        assert_eq!(s.known_port(ip, "uid"), a);
        assert_eq!(s.known_port(ip, "other"), None);
        s.forget(ip, "uid");
        assert_eq!(s.known_port(ip, "uid"), None);
    }

    #[test]
    fn backs_off_after_a_failure() {
        let (ip, port, probes) = camera(false);
        let budget = Duration::from_millis(300);
        let s = Sweeper::new(around(port), budget, Duration::from_secs(60));
        assert_eq!(find(&s, ip, Duration::from_secs(5)), None);
        let sent = probes.load(Ordering::SeqCst);
        assert!(sent > 0);
        assert_eq!(find(&s, ip, Duration::from_secs(5)), None);
        assert_eq!(probes.load(Ordering::SeqCst), sent);
    }

    // The caller gives up, but the sweep goes on and its result is kept.
    #[test]
    fn outlives_an_impatient_caller() {
        let (ip, port, _) = camera(true);
        let s = Sweeper::new(around(port), Duration::from_secs(5), Duration::ZERO);
        assert_eq!(find(&s, ip, Duration::from_millis(1)), None);
        assert_eq!(find(&s, ip, Duration::from_secs(5)), Some(port as u16));
    }
}
