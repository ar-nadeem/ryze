//! Client and server against each other over a simulated bad network, and
//! against pion/dtls, the library of the reference client, over UDP.

use super::super::queue::lock;
use super::*;
use crate::transport::Error;
use std::net::UdpSocket;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const PSK: [u8; 32] = [7; 32];
const BOTH: &[u16] = &[SUITE_CHACHA, SUITE_CBC];

fn config(role: Role, suites: &'static [u16]) -> Config {
    Config {
        role,
        psk: PSK,
        identity: b"AUTHPWD_admin",
        suites,
    }
}

/// A small deterministic random generator (xorshift).
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Loses, repeats and delays datagrams, each with a chance of 1 in 6.
struct Trouble {
    dice: Dice,
    late: Vec<Vec<u8>>,
}

impl Trouble {
    fn new(seed: u64) -> Self {
        Trouble {
            dice: Dice(seed | 1 << 40),
            late: vec![],
        }
    }

    fn pass(&mut self, datagram: &[u8]) -> Vec<Vec<u8>> {
        let d = datagram.to_vec();
        let mut out = match self.dice.roll(6) {
            0 => vec![],
            1 => vec![d.clone(), d],
            2 => {
                self.late.push(d);
                return vec![];
            }
            _ => vec![d],
        };
        out.append(&mut self.late);
        out
    }
}

/// Runs both ends in simulated time until both are done.
fn run(client: &mut Engine, server: &mut Engine, seed: u64, now: &mut Instant) {
    let end = *now + Duration::from_secs(1000);
    let (mut there, mut back) = (Trouble::new(seed), Trouble::new(seed + 1000));
    while !(client.is_done() && server.is_done()) {
        assert!(*now < end, "seed {seed} stuck");
        assert_eq!((client.failure(), server.failure()), (None, None), "{seed}");
        let mut moved = false;
        for step in 0..2 {
            let (from, to, net) = match step {
                0 => (&mut *client, &mut *server, &mut there),
                _ => (&mut *server, &mut *client, &mut back),
            };
            for d in from.take_datagrams() {
                moved = true;
                let d = if seed == 0 { vec![d] } else { net.pass(&d) };
                d.iter().for_each(|d| to.on_datagram(d, *now));
            }
        }
        if !moved {
            let next = [client.next_timeout(), server.next_timeout()];
            *now = next.into_iter().flatten().min().unwrap().max(*now);
            client.on_timeout(*now);
            server.on_timeout(*now);
        }
    }
}

fn pair(client: &'static [u16], server: &'static [u16], now: Instant) -> (Engine, Engine) {
    (
        Engine::new(config(Role::Client, client), 1, now).unwrap(),
        Engine::new(config(Role::Server, server), 1, now).unwrap(),
    )
}

#[test]
fn handshake_survives_a_bad_network() {
    for seed in 0..300 {
        let mut now = Instant::now();
        let suites = if seed % 2 == 0 { BOTH } else { &[SUITE_CBC] };
        let (mut c, mut s) = pair(BOTH, suites, now);
        run(&mut c, &mut s, seed, &mut now);
        assert_eq!((c.suite(), s.suite()), (Some(suites[0]), Some(suites[0])));
        c.take_datagrams();
        s.take_datagrams();
        c.send(b"to the server").unwrap();
        s.send(b"to the client").unwrap();
        for d in c.take_datagrams() {
            s.on_datagram(&d, now);
            s.on_datagram(&d, now); // a repeat must not count
        }
        s.take_datagrams()
            .iter()
            .for_each(|d| c.on_datagram(d, now));
        assert_eq!(s.take_received(), [b"to the server"]);
        assert_eq!(c.take_received(), [b"to the client"]);
    }
}

fn exchange(a: &mut Engine, b: &mut Engine, now: Instant) {
    for _ in 0..10 {
        a.take_datagrams()
            .iter()
            .for_each(|d| b.on_datagram(d, now));
        b.take_datagrams()
            .iter()
            .for_each(|d| a.on_datagram(d, now));
    }
}

#[test]
fn different_keys_never_connect() {
    let now = Instant::now();
    for suites in [BOTH, &[SUITE_CBC]] {
        let (mut c, _) = pair(BOTH, suites, now);
        let mut other = config(Role::Server, suites);
        other.psk = [8; 32];
        let mut s = Engine::new(other, 1, now).unwrap();
        exchange(&mut c, &mut s, now);
        assert!(!c.is_done() && !s.is_done());
    }
}

#[test]
fn no_shared_suite() {
    let now = Instant::now();
    let (mut c, mut s) = pair(&[SUITE_CHACHA], &[SUITE_CBC], now);
    exchange(&mut c, &mut s, now);
    assert_eq!(
        s.failure(),
        Some(&Failure::Protocol("no shared cipher suite"))
    );
    assert_eq!(c.failure(), Some(&Failure::Alert(40)));
}

#[test]
fn alert_after_our_keys_means_refused() {
    let now = Instant::now();
    let (mut c, mut s) = pair(BOTH, BOTH, now);
    c.take_datagrams()
        .iter()
        .for_each(|d| s.on_datagram(d, now));
    s.take_datagrams()
        .iter()
        .for_each(|d| c.on_datagram(d, now));
    let alert = [21, 0xfe, 0xfd, 0, 0, 0, 0, 0, 0, 0, 9, 0, 2, 2, 20];
    c.on_datagram(&alert, now);
    assert_eq!(c.failure(), Some(&Failure::Refused(20)));
    assert!(matches!(error(Failure::Refused(20)), Error::Auth(_)));
}

#[test]
fn close_and_forgeries() {
    let mut now = Instant::now();
    let (mut c, mut s) = pair(BOTH, BOTH, now);
    run(&mut c, &mut s, 0, &mut now);
    // Unprotected records after the handshake change nothing.
    for (kind, body) in [(21, [2, 40]), (21, [1, 0]), (23, [1, 1]), (22, [0, 0])] {
        let mut d = vec![kind, 0xfe, 0xfd, 0, 0, 0, 0, 0, 0, 0, 99, 0, 2];
        d.extend(body);
        c.on_datagram(&d, now);
    }
    assert!(c.is_done() && c.take_received().is_empty());
    // A damaged record is dropped, and the true one still counts after it.
    c.send(b"data").unwrap();
    let good = c.take_datagrams().remove(0);
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    s.on_datagram(&bad, now);
    s.on_datagram(&good, now);
    assert_eq!(s.take_received(), [b"data"]);

    c.close();
    c.take_datagrams()
        .iter()
        .for_each(|d| s.on_datagram(d, now));
    assert_eq!(s.failure(), Some(&Failure::Closed));
    assert_eq!(s.send(b"x"), Err(Failure::Closed));
}

// Random changes and cuts of real datagrams must never panic.
#[test]
fn damaged_datagrams() {
    let mut dice = Dice(99);
    for _ in 0..400 {
        let now = Instant::now();
        let (mut c, mut s) = pair(BOTH, BOTH, now);
        for _ in 0..4 {
            let mut hurt = |mut d: Vec<u8>| {
                let i = dice.roll(d.len() as u64) as usize;
                match dice.roll(6) {
                    0 => d[i] = dice.roll(256) as u8,
                    1 => d.truncate(i),
                    2 => d.extend_from_within(i..),
                    _ => {}
                }
                d
            };
            for d in c.take_datagrams() {
                s.on_datagram(&hurt(d), now);
            }
            for d in s.take_datagrams() {
                c.on_datagram(&hurt(d), now);
            }
        }
    }
}

// --- Against Go ---

/// A small program around the original go2rtc code, which shows that both
/// understand each other. It isn't part of this project, so the tests with it
/// only run when asked for, with its path in TUTK_GO_PEER.
pub(crate) fn go_peer(args: &[&str]) -> Go {
    let path = std::env::var_os("TUTK_GO_PEER").expect("TUTK_GO_PEER is not set");
    let child = Command::new(path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    Go(child)
}

pub(crate) struct Go(pub Child);

impl Go {
    pub fn line(&mut self) -> String {
        use std::io::Read;
        let mut line = String::new();
        let out = self.0.stdout.as_mut().unwrap();
        let mut b = [0];
        while out.read(&mut b).unwrap() == 1 && b[0] != b'\n' {
            line.push(b[0] as char);
        }
        line.trim().into()
    }
}

impl Drop for Go {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Connects a Rust end to the Go end `mode`, with trouble in both directions
/// for a `seed` other than 0, and has Go echo messages.
fn with_go(role: Role, suites: &'static [u16], go_args: &[&str], seed: u64) -> Result<u16> {
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
    let ours = socket.local_addr().unwrap().to_string();
    let mut args = vec![ours.as_str()];
    args.extend(go_args);
    let mut go = go_peer(&args);
    let theirs = format!("127.0.0.1:{}", go.line());
    socket.connect(&theirs).unwrap();

    let out = Mutex::new(Trouble::new(seed));
    let send = socket.clone();
    let conn = DtlsConn::new(config(role, suites), 1, move |d| {
        let list = match seed {
            0 => vec![d.to_vec()],
            _ => lock(&out).pass(d),
        };
        // The Go end may be gone already.
        list.iter().for_each(|d| drop(send.send(d)));
        Ok(())
    })?;
    let conn = Arc::new(conn);
    let reader = std::thread::spawn({
        let conn = conn.clone();
        let socket = socket.clone();
        move || {
            let mut net = Trouble::new(seed + 77);
            let mut buf = vec![0; 65536];
            socket.set_nonblocking(true).unwrap();
            while Arc::strong_count(&conn) > 1 {
                match (socket.recv(&mut buf), seed) {
                    (Err(_), _) => std::thread::sleep(Duration::from_millis(1)),
                    (Ok(n), 0) => conn.input(&buf[..n]),
                    (Ok(n), _) => net.pass(&buf[..n]).iter().for_each(|d| conn.input(d)),
                }
            }
        }
    });
    let res = (|| {
        let wrong_key = go_args.contains(&"wrongkey");
        let limit = Duration::from_secs(if wrong_key { 2 } else { 20 });
        conn.handshake(Instant::now() + limit)?;
        // Go answers each message with the same one; repeat what gets lost.
        for i in 0..20u8 {
            let message = vec![i; 1 + usize::from(i) * 60];
            let echoed = (0..50).any(|_| {
                conn.send(&message).unwrap();
                let until = Instant::now() + Duration::from_millis(100);
                std::iter::from_fn(|| conn.recv(Some(until)).ok()).any(|m| m == message)
            });
            assert!(echoed, "message {i}");
        }
        let suite = lock(&conn.engine).suite().unwrap();
        conn.close();
        Ok(suite)
    })();
    drop(conn);
    reader.join().unwrap();
    res
}

#[test]
#[ignore = "needs TUTK_GO_PEER"]
fn client_with_go_server() {
    assert_eq!(
        with_go(Role::Client, BOTH, &["server", "chacha"], 0),
        Ok(SUITE_CHACHA)
    );
    assert_eq!(
        with_go(Role::Client, BOTH, &["server", "cbc"], 0),
        Ok(SUITE_CBC)
    );
    for suite in ["chacha", "cbc"] {
        let res = with_go(Role::Client, BOTH, &["server", suite, "cookie"], 0);
        assert!(res.is_ok(), "{res:?}");
    }
}

#[test]
#[ignore = "needs TUTK_GO_PEER"]
fn server_with_go_client() {
    // The real client configuration offers both; the speaker takes only CBC.
    let res = with_go(Role::Server, &[SUITE_CBC], &["client", "both"], 0);
    assert_eq!(res, Ok(SUITE_CBC));
    let res = with_go(Role::Server, BOTH, &["client", "both"], 0);
    assert_eq!(res, Ok(SUITE_CHACHA));
    let res = with_go(Role::Server, &[SUITE_CBC], &["client", "cbc"], 0);
    assert_eq!(res, Ok(SUITE_CBC));
}

#[test]
#[ignore = "needs TUTK_GO_PEER"]
fn go_over_a_bad_network() {
    std::thread::scope(|s| {
        for seed in 1..=8 {
            s.spawn(move || {
                let args = if seed % 2 == 0 {
                    &["server", "chacha", "cookie"][..]
                } else {
                    &["server", "cbc"]
                };
                with_go(Role::Client, BOTH, args, seed).unwrap();
            });
            s.spawn(move || {
                let suites = if seed % 2 == 0 { BOTH } else { &[SUITE_CBC] };
                with_go(Role::Server, suites, &["client", "both"], seed).unwrap();
            });
        }
    });
}

#[test]
#[ignore = "needs TUTK_GO_PEER"]
fn go_with_another_key() {
    let res = with_go(Role::Client, BOTH, &["server", "chacha", "wrongkey"], 0);
    assert!(
        matches!(res, Err(Error::Timeout | Error::Auth(_))),
        "{res:?}"
    );
}
