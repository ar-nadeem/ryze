//! The DTLS 1.2 state machine: datagrams and time in, datagrams and data out.
//! It has no sockets, threads or clocks, so tests can lose, repeat and reorder
//! at will. Flights, timers and message contents follow pion/dtls v3.1.16, the
//! library of the reference client.

use super::crypto::{
    EcdheKey, Group, RecordId, RecordKeys, SUITE_CHACHA, master_secret, premaster, random,
    record_keys, verify_data,
};
use super::wire::{
    self, ClientHello, HandshakeHeader, Reassembler, Replay, ServerHello, kind, msg,
};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

const FIRST_INTERVAL: Duration = Duration::from_millis(300);
const MAX_INTERVAL: Duration = Duration::from_secs(60);
/// How long a server waits before it answers another repeat of a ClientHello.
const REPEAT_INTERVAL: Duration = Duration::from_secs(1);
/// Records held for keys or an epoch that are not there yet.
const MAX_HELD: usize = 100;
const MTU: usize = 1200;
/// Largest content of a record (RFC 6347, section 4.1).
const MAX_CONTENT: usize = 1 << 14;
const MAX_SEQ: u64 = (1 << 48) - 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The peer rejected our keys: a fatal alert came after they were first
    /// used, so the pre-shared keys differ.
    Refused(u8),
    Alert(u8),
    /// The peer broke the protocol.
    Protocol(&'static str),
    /// Either side closed the connection.
    Closed,
    /// The system has no random numbers.
    Random,
}

type Result<T = ()> = std::result::Result<T, Failure>;

fn protocol<T>(what: &'static str) -> Result<T> {
    Err(Failure::Protocol(what))
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    random().map_err(|_| Failure::Random)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    Client,
    Server,
}

pub(crate) struct Config {
    pub role: Role,
    pub psk: [u8; 32],
    /// Sent as identity by the client and as hint by the server.
    pub identity: &'static [u8],
    /// Accepted suites; the client offers them in this order.
    pub suites: &'static [u16],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// Client: hello sent. Server: waiting for one.
    Hello,
    /// Hellos exchanged; the peer's Finished is still to come.
    Finish,
    Done,
}

/// A message of the current flight, kept to send it again.
#[derive(Clone)]
enum Outgoing {
    Handshake {
        epoch: u16,
        header: HandshakeHeader,
        body: Vec<u8>,
    },
    ChangeCipherSpec,
}

pub(crate) struct Engine {
    config: Config,
    step: Step,
    failure: Option<Failure>,

    // Handshake
    local_random: [u8; 32],
    peer_random: [u8; 32],
    cookie: Vec<u8>,
    /// Another cookie came after the retry; the next timeout uses it.
    cookie_changed: bool,
    suite: Option<u16>,
    ecdhe: Option<EcdheKey>,
    server_key_exchange: Option<Vec<u8>>,
    transcript: Vec<u8>,
    master: Vec<u8>,
    /// The hello a server answered, to notice repeats of it.
    client_hello: Vec<u8>,
    next_msg: u16,
    reassembler: Reassembler,

    // Repeats of the current flight
    flight: Vec<Outgoing>,
    interval: Duration,
    timer: Option<Instant>,
    repeat_interval: Duration,
    repeat_after: Option<Instant>,

    // Records
    write_keys: Option<RecordKeys>,
    read_keys: Option<RecordKeys>,
    write_epoch: u16,
    read_epoch: u16,
    write_seq: [u64; 2],
    replay: [Replay; 2],
    held: Vec<Vec<u8>>,
    /// Keys or epoch changed: the held records may be readable now.
    retry_held: bool,

    datagrams: Vec<Vec<u8>>,
    received: Vec<Vec<u8>>,
}

impl Engine {
    /// A client's first flight is ready to be sent at once.
    pub fn new(config: Config, unix: u32, now: Instant) -> Result<Engine> {
        let mut local_random = random_bytes::<32>()?;
        local_random[..4].copy_from_slice(&unix.to_be_bytes());
        let mut engine = Engine {
            config,
            step: Step::Hello,
            failure: None,
            local_random,
            peer_random: [0; 32],
            cookie: Vec::new(),
            cookie_changed: false,
            suite: None,
            ecdhe: None,
            server_key_exchange: None,
            transcript: Vec::new(),
            master: Vec::new(),
            client_hello: Vec::new(),
            next_msg: 0,
            reassembler: Reassembler::default(),
            flight: Vec::new(),
            interval: FIRST_INTERVAL,
            timer: None,
            repeat_interval: Duration::ZERO,
            repeat_after: None,
            write_keys: None,
            read_keys: None,
            write_epoch: 0,
            read_epoch: 0,
            write_seq: [0; 2],
            replay: Default::default(),
            held: Vec::new(),
            retry_held: false,
            datagrams: Vec::new(),
            received: Vec::new(),
        };
        if engine.is_client() {
            engine.send_client_hello(now)?;
        }
        Ok(engine)
    }

    fn is_client(&self) -> bool {
        self.config.role == Role::Client
    }

    pub fn is_done(&self) -> bool {
        self.step == Step::Done && self.failure.is_none()
    }

    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    #[cfg(test)]
    pub fn suite(&self) -> Option<u16> {
        self.suite
    }

    /// When `on_timeout` must be called, if the peer stays silent.
    pub fn next_timeout(&self) -> Option<Instant> {
        self.timer.filter(|_| self.failure.is_none())
    }

    /// Datagrams to send, in order.
    pub fn take_datagrams(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.datagrams)
    }

    /// Data from the peer. Data that overtook the end of the handshake is held
    /// back until then.
    pub fn take_received(&mut self) -> Vec<Vec<u8>> {
        match self.step {
            Step::Done => std::mem::take(&mut self.received),
            _ => Vec::new(),
        }
    }

    pub fn on_timeout(&mut self, now: Instant) {
        if self.failure.is_some() || self.timer.is_none_or(|t| t > now) {
            return;
        }
        self.interval = (self.interval * 2).min(MAX_INTERVAL);
        let res = if self.cookie_changed {
            self.send_client_hello(now)
        } else {
            self.send_flight(now)
        };
        self.check(res);
    }

    /// Protects one message for the peer.
    pub fn send(&mut self, data: &[u8]) -> Result {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        if self.step != Step::Done || data.len() > MAX_CONTENT {
            return protocol("a message that cannot be sent");
        }
        let record = self.record(kind::DATA, 1, data)?;
        self.datagrams.push(record);
        Ok(())
    }

    /// Says goodbye to the peer. Nothing works afterwards.
    pub fn close(&mut self) {
        if self.is_done() {
            self.send_alert(wire::WARNING, wire::CLOSE_NOTIFY);
        }
        self.failure.get_or_insert(Failure::Closed);
    }

    pub fn on_datagram(&mut self, datagram: &[u8], now: Instant) {
        if self.failure.is_none() {
            let res = self.on_records(datagram, now);
            self.check(res);
        }
    }

    /// Records a failure and tells the peer about it.
    fn check(&mut self, res: Result) {
        if let Err(failure) = res {
            if let Failure::Protocol(_) = failure {
                self.send_alert(wire::FATAL, wire::HANDSHAKE_FAILURE);
            }
            self.failure.get_or_insert(failure);
        }
    }

    fn on_records(&mut self, datagram: &[u8], now: Instant) -> Result {
        // A datagram with a broken record is dropped as a whole.
        for record in wire::split_records(datagram).unwrap_or_default() {
            self.on_record(record, now)?;
        }
        while std::mem::take(&mut self.retry_held) {
            let mut held = std::mem::take(&mut self.held);
            held.sort_by_key(|r| wire::parse_record_header(r).map(|id| id.number()));
            for record in held {
                self.on_record(&record, now)?;
            }
        }
        Ok(())
    }

    fn hold(&mut self, record: &[u8]) -> Result {
        if self.held.len() < MAX_HELD {
            self.held.push(record.to_vec());
        }
        Ok(())
    }

    /// Handles one record. Whatever is malformed, repeated or fails its check
    /// is dropped without a word (RFC 6347, section 4.1.2.7).
    fn on_record(&mut self, record: &[u8], now: Instant) -> Result {
        let Some(id) = wire::parse_record_header(record) else {
            return Ok(());
        };
        // After the handshake, unprotected records are stale or forged.
        if id.epoch > 1 || (id.epoch == 0 && self.step == Step::Done) {
            return Ok(());
        }
        if id.epoch > self.read_epoch {
            return self.hold(record);
        }
        let epoch = usize::from(id.epoch);
        if !self.replay[epoch].is_new(id.seq) {
            return Ok(());
        }
        let body = &record[wire::RECORD_HEADER..];
        let opened;
        let body = if id.epoch == 0 {
            body
        } else {
            let Some(plain) = self.read_keys.as_ref().and_then(|k| k.open(id, body)) else {
                return Ok(());
            };
            opened = plain;
            &opened
        };
        if id.kind == kind::CHANGE_CIPHER_SPEC && self.read_keys.is_none() {
            return self.hold(record);
        }
        self.replay[epoch].mark(id.seq);

        match id.kind {
            kind::HANDSHAKE => self.on_handshake(id.epoch, body, now),
            kind::CHANGE_CIPHER_SPEC if id.epoch == 0 && self.read_epoch == 0 && body == [1] => {
                self.read_epoch = 1;
                self.retry_held = true;
                Ok(())
            }
            kind::ALERT => self.on_alert(body),
            kind::DATA if id.epoch == 1 => {
                if self.step == Step::Done || self.received.len() < MAX_HELD {
                    self.received.push(body.to_vec());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn on_alert(&mut self, body: &[u8]) -> Result {
        match *body {
            [_, wire::CLOSE_NOTIFY] => {
                self.send_alert(wire::WARNING, wire::CLOSE_NOTIFY);
                Err(Failure::Closed)
            }
            [wire::FATAL, code] if self.step == Step::Finish && self.write_epoch == 1 => {
                Err(Failure::Refused(code))
            }
            [wire::FATAL, code] => Err(Failure::Alert(code)),
            _ => Ok(()),
        }
    }

    fn on_handshake(&mut self, epoch: u16, body: &[u8], now: Instant) -> Result {
        if self.step == Step::Done {
            // The client repeats its Finished when ours got lost.
            let repeat = HandshakeHeader::parse(body).is_some_and(|h| h.kind == msg::FINISHED);
            return match repeat && !self.is_client() {
                true => self.send_flight(now),
                false => Ok(()),
            };
        }
        let repeat = !self.client_hello.is_empty() && body == self.client_hello;
        if repeat && self.repeat_after.is_none_or(|t| now >= t) {
            self.repeat_interval = (self.repeat_interval * 2).clamp(REPEAT_INTERVAL, MAX_INTERVAL);
            self.repeat_after = Some(now + self.repeat_interval);
            self.send_flight(now)?;
        }
        self.reassembler.push(body);
        while let Some((kind, message)) = self.reassembler.pop() {
            // Only Finished is protected, and it must be.
            if (kind == msg::FINISHED) != (epoch == 1) {
                return protocol("a handshake message in the wrong epoch");
            }
            match self.config.role {
                Role::Client => self.client_message(kind, &message, now)?,
                Role::Server => self.server_message(kind, &message, now)?,
            }
        }
        Ok(())
    }

    // --- Client ---

    fn send_client_hello(&mut self, now: Instant) -> Result {
        self.cookie_changed = false;
        let body = ClientHello::build(&self.local_random, &self.cookie, self.config.suites);
        // The checksum in Finished covers the last hello only (RFC 6347, 4.2.1).
        self.transcript.clear();
        self.flight.clear();
        self.add_message(0, msg::CLIENT_HELLO, body);
        self.send_flight(now)
    }

    fn client_message(&mut self, kind: u8, message: &[u8], now: Instant) -> Result {
        let body = &message[wire::HANDSHAKE_HEADER..];
        match (self.step, kind) {
            (Step::Hello, msg::HELLO_VERIFY_REQUEST) if self.suite.is_none() => {
                let Some(cookie) = wire::parse_hello_verify(body) else {
                    return protocol("a malformed HelloVerifyRequest");
                };
                let first = self.next_msg == 1;
                self.cookie = cookie.to_vec();
                if first {
                    self.interval = FIRST_INTERVAL;
                    return self.send_client_hello(now);
                }
                self.cookie_changed = true;
                return Ok(());
            }
            (Step::Hello, msg::SERVER_HELLO) if self.suite.is_none() => {
                let Some(hello) = ServerHello::parse(body) else {
                    return protocol("a malformed ServerHello");
                };
                if !self.config.suites.contains(&hello.suite) {
                    return protocol("a cipher suite that was not offered");
                }
                self.suite = Some(hello.suite);
                self.peer_random = hello.random;
                self.cookie_changed = false;
            }
            (Step::Hello, msg::SERVER_KEY_EXCHANGE)
                if self.suite.is_some() && self.server_key_exchange.is_none() =>
            {
                self.server_key_exchange = Some(body.to_vec());
            }
            (Step::Hello, msg::SERVER_HELLO_DONE) if self.suite.is_some() => {
                self.transcript.extend_from_slice(message);
                return self.client_finish(now);
            }
            (Step::Finish, msg::FINISHED) => {
                self.check_finished(body)?;
                self.step = Step::Done;
                self.timer = None;
                return Ok(());
            }
            (_, msg::HELLO_REQUEST) => return Ok(()),
            _ => return protocol("an unexpected handshake message"),
        }
        self.transcript.extend_from_slice(message);
        Ok(())
    }

    fn client_finish(&mut self, now: Instant) -> Result {
        let mut body = wire::vec16(self.config.identity);
        let mut shared = None;
        if self.suite == Some(SUITE_CHACHA) {
            let exchange = self.server_key_exchange.as_deref().unwrap_or_default();
            let Some((group, peer)) = wire::parse_server_key_exchange(exchange) else {
                return protocol("a malformed ServerKeyExchange");
            };
            let Some(group) = Group::from_id(group) else {
                return protocol("a curve that was not offered");
            };
            let key = EcdheKey::generate(group).map_err(|_| Failure::Random)?;
            shared = key.agree(peer);
            if shared.is_none() {
                return protocol("an invalid public key");
            }
            let public = key.public();
            body.push(public.len() as u8);
            body.extend(public);
        }
        self.flight.clear();
        self.add_message(0, msg::CLIENT_KEY_EXCHANGE, body);
        self.derive_keys(shared.as_deref());
        self.add_finished();
        self.start_flight(Step::Finish, now)
    }

    // --- Server ---

    fn server_message(&mut self, kind: u8, message: &[u8], now: Instant) -> Result {
        let body = &message[wire::HANDSHAKE_HEADER..];
        match (self.step, kind) {
            (Step::Hello, msg::CLIENT_HELLO) => self.answer_hello(message, now),
            (Step::Finish, msg::CLIENT_KEY_EXCHANGE) if self.read_keys.is_none() => {
                let Some(peer) = wire::parse_client_key_exchange(body) else {
                    return protocol("a malformed ClientKeyExchange");
                };
                let mut shared = None;
                if let Some(key) = &self.ecdhe {
                    shared = key.agree(peer);
                    if shared.is_none() {
                        return protocol("an invalid public key");
                    }
                }
                self.transcript.extend_from_slice(message);
                self.derive_keys(shared.as_deref());
                Ok(())
            }
            (Step::Finish, msg::FINISHED) => {
                self.check_finished(body)?;
                self.transcript.extend_from_slice(message);
                self.flight.clear();
                self.add_finished();
                self.start_flight(Step::Done, now)
            }
            _ => protocol("an unexpected handshake message"),
        }
    }

    fn answer_hello(&mut self, message: &[u8], now: Instant) -> Result {
        let Some(hello) = ClientHello::parse(&message[wire::HANDSHAKE_HEADER..]) else {
            return protocol("a malformed ClientHello");
        };
        let group = match hello.groups {
            None => Some(Group::X25519), // the client did not say
            Some(ids) => ids.into_iter().find_map(Group::from_id),
        };
        let ours = self.config.suites;
        let usable = |s: &u16| ours.contains(s) && (*s != SUITE_CHACHA || group.is_some());
        let Some(suite) = hello.suites.into_iter().find(usable) else {
            return protocol("no shared cipher suite");
        };
        self.suite = Some(suite);
        self.peer_random = hello.random;
        self.transcript = message.to_vec();
        self.client_hello = message.to_vec();

        let mut exchange = wire::vec16(self.config.identity);
        if let (SUITE_CHACHA, Some(group)) = (suite, group) {
            let key = EcdheKey::generate(group).map_err(|_| Failure::Random)?;
            let public = key.public();
            exchange.push(wire::NAMED_CURVE);
            exchange.extend(group.id().to_be_bytes());
            exchange.push(public.len() as u8);
            exchange.extend(public);
            self.ecdhe = Some(key);
        }
        let hello = ServerHello::build(&self.local_random, suite, hello.renegotiation);
        self.flight.clear();
        self.add_message(0, msg::SERVER_HELLO, hello);
        self.add_message(0, msg::SERVER_KEY_EXCHANGE, exchange);
        self.add_message(0, msg::SERVER_HELLO_DONE, Vec::new());
        self.start_flight(Step::Finish, now)
    }

    // --- Both ---

    fn derive_keys(&mut self, shared: Option<&[u8]>) {
        let (client, server) = match self.is_client() {
            true => (&self.local_random, &self.peer_random),
            false => (&self.peer_random, &self.local_random),
        };
        self.master = master_secret(&premaster(&self.config.psk, shared), client, server);
        let suite = self.suite.unwrap_or_default();
        let (of_client, of_server) = record_keys(suite, &self.master, client, server);
        let (write, read) = match self.is_client() {
            true => (of_client, of_server),
            false => (of_server, of_client),
        };
        self.write_keys = Some(write);
        self.read_keys = Some(read);
        self.ecdhe = None;
        self.retry_held = true;
    }

    fn check_finished(&self, body: &[u8]) -> Result {
        let want = verify_data(&self.master, &self.transcript, !self.is_client());
        match bool::from(want.ct_eq(body)) {
            true => Ok(()),
            false => protocol("a wrong Finished checksum"),
        }
    }

    fn add_finished(&mut self) {
        let body = verify_data(&self.master, &self.transcript, self.is_client());
        self.flight.push(Outgoing::ChangeCipherSpec);
        self.add_message(1, msg::FINISHED, body);
        self.write_epoch = 1;
    }

    fn add_message(&mut self, epoch: u16, kind: u8, body: Vec<u8>) {
        let header = HandshakeHeader::whole(kind, self.next_msg, body.len());
        self.next_msg = self.next_msg.wrapping_add(1);
        self.transcript.extend(header.bytes());
        self.transcript.extend_from_slice(&body);
        self.flight.push(Outgoing::Handshake {
            epoch,
            header,
            body,
        });
    }

    fn start_flight(&mut self, step: Step, now: Instant) -> Result {
        self.step = step;
        self.interval = FIRST_INTERVAL;
        self.send_flight(now)
    }

    /// Sends the current flight, packing records into as few datagrams as fit,
    /// and starts the timer.
    fn send_flight(&mut self, now: Instant) -> Result {
        let mut records = Vec::new();
        for item in self.flight.clone() {
            match item {
                Outgoing::ChangeCipherSpec => {
                    records.push(self.record(kind::CHANGE_CIPHER_SPEC, 0, &[1])?);
                }
                Outgoing::Handshake {
                    epoch,
                    header,
                    body,
                } => {
                    for (header, part) in header.split(&body, MTU) {
                        let content = [&header.bytes()[..], part].concat();
                        records.push(self.record(kind::HANDSHAKE, epoch, &content)?);
                    }
                }
            }
        }
        let mut datagram: Vec<u8> = Vec::new();
        for record in records {
            if !datagram.is_empty() && datagram.len() + record.len() >= MTU {
                self.datagrams.push(std::mem::take(&mut datagram));
            }
            datagram.extend(record);
        }
        self.datagrams.push(datagram);
        self.timer = (self.step != Step::Done).then(|| now + self.interval);
        Ok(())
    }

    fn send_alert(&mut self, level: u8, code: u8) {
        if let Ok(record) = self.record(kind::ALERT, self.write_epoch, &[level, code]) {
            self.datagrams.push(record);
        }
    }

    fn record(&mut self, kind: u8, epoch: u16, content: &[u8]) -> Result<Vec<u8>> {
        let next = &mut self.write_seq[usize::from(epoch)];
        if *next > MAX_SEQ {
            return protocol("too many records"); // a number must never repeat
        }
        let id = RecordId {
            kind,
            version: wire::DTLS_1_2,
            epoch,
            seq: *next,
        };
        *next += 1;
        match (&self.write_keys, epoch) {
            (_, 0) => Ok(wire::record(id, content)),
            (Some(keys), _) => Ok(wire::record(id, &keys.seal(id, content, random_bytes()?))),
            (None, _) => protocol("a record without keys"),
        }
    }
}
