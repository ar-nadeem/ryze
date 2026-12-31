//! DTLS 1.2 with a pre-shared key, as client and as server. It covers what
//! Wyze cameras use and nothing else: no certificates, resumption or
//! renegotiation.

mod crypto;
mod engine;
#[cfg(test)]
pub(crate) mod tests;
mod wire;

pub(crate) use crypto::{SUITE_CBC, SUITE_CHACHA};
#[cfg(test)]
pub(crate) use engine::Engine as TestEngine;
pub(crate) use engine::{Config, Role};

use super::queue::{PopError, Queue, lock, wait};
use crate::transport::{Error, Result};
use engine::{Engine, Failure};
use std::sync::{Condvar, Mutex};
use std::time::Instant;

type Write = dyn Fn(&[u8]) -> Result<()> + Send + Sync;

/// Records waiting for the reader; at 1 KB each, some seconds of 2K video.
const RECEIVE_QUEUE: usize = 4096;

/// A DTLS connection over any datagram link. The thread that reads the link
/// passes datagrams to `input`; `write` sends them.
pub(crate) struct DtlsConn {
    engine: Mutex<Engine>,
    progress: Condvar,
    received: Queue<Vec<u8>>,
    write: Box<Write>,
}

impl DtlsConn {
    /// Does not send anything until `handshake`.
    pub fn new(
        config: Config,
        unix: u32,
        write: impl Fn(&[u8]) -> Result<()> + Send + Sync + 'static,
    ) -> Result<DtlsConn> {
        Ok(DtlsConn {
            engine: Mutex::new(Engine::new(config, unix, Instant::now()).map_err(error)?),
            progress: Condvar::new(),
            received: Queue::new(RECEIVE_QUEUE),
            write: Box::new(write),
        })
    }

    /// Runs the handshake. Another thread must call `input` meanwhile.
    pub fn handshake(&self, deadline: Instant) -> Result<()> {
        let mut engine = lock(&self.engine);
        loop {
            engine.on_timeout(Instant::now());
            self.flush(&mut engine)?;
            if let Some(failure) = engine.failure() {
                return Err(error(failure.clone()));
            }
            if engine.is_done() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            let until = engine.next_timeout().map_or(deadline, |t| t.min(deadline));
            (engine, _) = wait(&self.progress, engine, Some(until));
        }
    }

    /// Takes one datagram from the link.
    pub fn input(&self, datagram: &[u8]) {
        let mut engine = lock(&self.engine);
        engine.on_datagram(datagram, Instant::now());
        for data in engine.take_received() {
            self.received.push(data);
        }
        // What does not go out now is repeated like any lost datagram.
        let _ = self.flush(&mut engine);
        if engine.failure().is_some() {
            self.received.close();
        }
        drop(engine);
        self.progress.notify_all();
    }

    pub fn send(&self, data: &[u8]) -> Result<()> {
        let mut engine = lock(&self.engine);
        engine.send(data).map_err(error)?;
        self.flush(&mut engine)
    }

    /// The next message, also one that came before the connection closed.
    pub fn recv(&self, deadline: Option<Instant>) -> Result<Vec<u8>> {
        self.received.pop(deadline).map_err(|e| match e {
            PopError::Timeout => Error::Timeout,
            PopError::Closed => match lock(&self.engine).failure() {
                Some(failure) => error(failure.clone()),
                None => Error::Closed,
            },
        })
    }

    pub fn close(&self) {
        let mut engine = lock(&self.engine);
        engine.close();
        let _ = self.flush(&mut engine);
        drop(engine);
        self.received.close();
        self.progress.notify_all();
    }

    /// Sends under the engine's lock, so records leave in order.
    fn flush(&self, engine: &mut Engine) -> Result<()> {
        engine
            .take_datagrams()
            .iter()
            .try_for_each(|d| (self.write)(d))
    }
}

fn error(failure: Failure) -> Error {
    match failure {
        Failure::Refused(code) => {
            Error::Auth(format!("its key does not match ours (DTLS alert {code})"))
        }
        Failure::Alert(code) => Error::Protocol(format!("DTLS alert {code}")),
        Failure::Protocol(what) => Error::Protocol(format!("DTLS: {what}")),
        Failure::Closed => Error::Closed,
        Failure::Random => Error::Io("the system gave no random numbers".into()),
    }
}
