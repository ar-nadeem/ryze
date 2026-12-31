//! The plain (non-DTLS) AV sessions: message layouts, sequence counters,
//! acknowledgements and frame reassembly. No sockets here: replies are pushed
//! to `out` and the caller sends them in order.

use super::bytes::{le16, le32, put, put16, put32};
use super::helpers::unix_millis;
use super::queue::Queue;
use std::collections::HashMap;
use std::sync::Arc;

/// Packet marker with protocol version 0x19.
pub(super) const MAGIC: &[u8] = b"\x04\x02\x19";
pub(super) const SDK_VERSION: &[u8] = b"\x06\x00\x03\x03"; // 3.3.0.6

/// Far more than any frame. Keeps junk from filling the memory.
const MAX_FRAME: usize = 16 << 20;

const MSG_HEADER: usize = 28;
const CMD_HEADER_16: usize = 24;
const CMD_HEADER_25: usize = 28;

pub(super) type Out = Vec<Vec<u8>>;

/// What a message from the camera was. Mostly for tests; the connection acts
/// only on `CommandAck`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Msg {
    Unknown,
    ClientStart,
    ClientStart2,
    ClientStartAck2,
    Command,
    CommandAck,
    Counters,
    MediaChunk,
    MediaFrame,
    MediaReorder,
    MediaLost,
    Other,
}

/// Queues from the session to the callers.
pub(super) struct Inbox {
    /// Command type and data. Holds 10; unread replies to commands nobody
    /// waits for must not block new ones.
    pub commands: Queue<(u32, Vec<u8>)>,
    /// Trailer and frame data.
    pub frames: Queue<(Vec<u8>, Vec<u8>)>,
}

impl Inbox {
    pub fn new() -> Self {
        Inbox {
            commands: Queue::new(10),
            frames: Queue::new(100),
        }
    }

    fn command(&self, data: &[u8]) {
        self.commands.push((le32(data, 0), data[4..].to_vec()));
    }

    fn frame(&self, data: &[u8], info: &[u8]) {
        self.frames.push((info.to_vec(), data.to_vec()));
    }
}

pub(super) enum Session {
    S16(Session16),
    S25(Session25),
}

impl Session {
    pub fn read(&mut self, channel: u8, cmd: &[u8], out: &mut Out) -> Msg {
        match self {
            Session::S16(s) => s.read(channel, cmd, out),
            Session::S25(s) => s.read(channel, cmd, out),
        }
    }

    pub fn command(&mut self, ctrl: u32, data: &[u8]) -> Vec<u8> {
        match self {
            Session::S16(s) => s.command(ctrl, data),
            Session::S25(s) => s.command(ctrl, data),
        }
    }

    /// Gives `msg` its channel and sequence number and queues it.
    pub fn write(&mut self, channel: u8, msg: Vec<u8>, out: &mut Out) {
        match self {
            Session::S16(s) => s.write(channel, msg, out),
            Session::S25(s) => s.base.write(channel, msg, out),
        }
    }
}

/// Picks the session from the login reply. The client sends an old login
/// (0x0000) and a new one (0x0020). A camera that answers the new one (0x0021)
/// uses the newer commands, also below version 25: TUTK/23 SDK 3.1.10 ignores
/// the old ones.
pub(super) fn use_session_25(version: u8, login: &[u8]) -> bool {
    version >= 25 || (login.len() > 29 && login[28] == 0 && login[29] == 0x21)
}

pub(super) struct Session16 {
    sid: [u8; 16],
    inbox: Arc<Inbox>,
    seq_ch0: u16,
    seq_ch1: u16,
    seq_cmd: u16,
    wait_frame: u16,
    wait_chunk: u16,
    wait_size: u64,
    wait_data: Vec<u8>,
}

impl Session16 {
    pub fn new(sid8: &[u8; 8], inbox: Arc<Inbox>) -> Self {
        let mut sid = [0; 16];
        put(&mut sid, 8, sid8);
        put(&mut sid, 0, &sid8[..2]);
        sid[4] = 0x0c;
        Session16 {
            sid,
            inbox,
            seq_ch0: 0,
            seq_ch1: 0,
            seq_cmd: 0,
            wait_frame: 0,
            wait_chunk: 0,
            wait_size: 0,
            wait_data: Vec::new(),
        }
    }

    fn msg(&self, size: usize) -> Vec<u8> {
        let mut b = vec![0; size];
        put(&mut b, 0, MAGIC);
        b[3] = 0x0a; // connected stage
        put16(&mut b, 4, (size - 16) as u16);
        put(&mut b, 8, b"\x07\x04\x21"); // client request
        put(&mut b, 12, &self.sid);
        b
    }

    /// The AV login, in its old form or the new one.
    pub fn client_start(&self, new: bool, user: &str, password: &str, now_ms: u32) -> Vec<u8> {
        const SIZE: usize = 566 + 32;
        let mut msg = self.msg(SIZE);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x00\x0b\x00");
        put16(cmd, 16, (SIZE - 52) as u16);
        if new {
            cmd[1] = 0x20;
        } else {
            cmd[18] = 1;
        }
        put32(cmd, 20, now_ms);

        // Some cameras need these values.
        let data = &mut cmd[CMD_HEADER_16..];
        put(data, 0, user.as_bytes());
        put(data, 257, password.as_bytes());
        let cfg = &mut data[257 + 257..];
        cfg[4] = 4;
        put(cfg, 8, b"\xfb\x07\x1f\x00");
        cfg[22] = 3;
        msg
    }

    fn command(&mut self, ctrl: u32, payload: &[u8]) -> Vec<u8> {
        let size = 4 + payload.len();
        let mut msg = self.msg(MSG_HEADER + CMD_HEADER_16 + size);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x70\x0b\x00");
        self.seq_cmd = self.seq_cmd.wrapping_add(1); // the first is 1, important
        put16(cmd, 4, self.seq_cmd);
        put16(cmd, 16, size as u16);
        put32(cmd, 20, unix_millis());
        put32(cmd, CMD_HEADER_16, ctrl);
        put(cmd, CMD_HEADER_16 + 4, payload);
        msg
    }

    fn write(&mut self, channel: u8, mut msg: Vec<u8>, out: &mut Out) {
        let seq = match channel {
            0 => &mut self.seq_ch0,
            _ => {
                msg[14] = 1;
                &mut self.seq_ch1
            }
        };
        put16(&mut msg, 6, *seq);
        *seq = seq.wrapping_add(1);
        out.push(msg);
    }

    fn read(&mut self, channel: u8, cmd: &[u8], out: &mut Out) -> Msg {
        if cmd.len() < CMD_HEADER_16 {
            return match channel {
                0 => Msg::MediaLost,
                _ => Msg::Unknown,
            };
        }
        if channel != 0 {
            return self.read_ch1(cmd, out);
        }
        match (cmd[0], cmd[1]) {
            (0x01, 0x03) => self.chunk(cmd),
            (0x01, 0x04) => {
                let data = &cmd[CMD_HEADER_16..];
                let Some((info, data)) = data.split_at_checked(le16(cmd, 14).into()) else {
                    return Msg::MediaLost;
                };
                self.inbox.frame(data, info);
                Msg::MediaFrame
            }
            // A command starts with its 4-byte type.
            (0x00, 0x70) if cmd.len() >= CMD_HEADER_16 + 4 => {
                let ack = self.ack_command(cmd);
                self.write(0, ack, out);
                self.inbox.command(&cmd[CMD_HEADER_16..]);
                Msg::Command
            }
            (0x00, 0x12) => {
                let ack = self.ack_0012(cmd);
                self.write(0, ack, out);
                Msg::Other
            }
            (0x00, 0x71) => Msg::CommandAck,
            _ => Msg::Unknown,
        }
    }

    /// Adds one piece of a frame.
    ///
    /// ```text
    /// 0   01030800  command, version
    /// 4   00000000  frame number
    /// 8   ac880100  payload size
    /// 12  6200      chunk number
    /// 14  2000      trailer size
    /// 16  cc00      size
    /// 20  01000000  fixed
    /// ```
    fn chunk(&mut self, cmd: &[u8]) -> Msg {
        let frame = le16(cmd, 4);
        let payload = u64::from(le32(cmd, 8));
        let chunk = le16(cmd, 12);
        let size = payload + u64::from(le16(cmd, 14));

        if chunk == 0 {
            self.wait_frame = frame;
            self.wait_chunk = 0;
            self.wait_data.clear();
            self.wait_size = size;
        } else if frame != self.wait_frame || chunk != self.wait_chunk {
            self.wait_chunk = 0;
            return Msg::MediaLost;
        }
        if self.wait_data.len() > MAX_FRAME {
            self.wait_data.clear();
            return Msg::MediaLost;
        }
        self.wait_data.extend_from_slice(&cmd[CMD_HEADER_16..]);
        if (self.wait_data.len() as u64) < self.wait_size {
            self.wait_chunk = self.wait_chunk.wrapping_add(1);
            return Msg::MediaChunk;
        }
        self.wait_chunk = 0;

        // Every piece repeats the sizes. They must agree with the first one and
        // with what arrived.
        if size != self.wait_size || size != self.wait_data.len() as u64 {
            self.wait_data.clear();
            return Msg::MediaLost;
        }
        let (data, info) = self.wait_data.split_at(payload as usize);
        self.inbox.frame(data, info);
        Msg::MediaFrame
    }

    fn ack_command(&self, req: &[u8]) -> Vec<u8> {
        // <- 00700800010000000000000000000000340000007625a02f ...
        // -> 00710800010000000000000000000000000000007625a02f
        let mut msg = self.msg(MSG_HEADER + CMD_HEADER_16);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x71");
        put(cmd, 2, &req[2..6]); // same version and number
        put(cmd, 20, &req[20..24]); // same random ID
        msg
    }

    fn ack_0012(&self, req: &[u8]) -> Vec<u8> {
        // <- 001208000000000000000000000000000c00000000000000 020000000100000001000000
        // -> 00130b000000000000000000000000001400000000000000 0200000001000000010000000000000000000000
        const SIZE: usize = 20;
        let mut msg = self.msg(MSG_HEADER + CMD_HEADER_16 + SIZE);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x13\x0b\x00");
        cmd[16] = SIZE as u8;
        put(cmd, CMD_HEADER_16, &req[CMD_HEADER_16..]);
        msg
    }

    /// Channel 1 carries two-way audio. It matters to answer the client start
    /// with the exact same settings, to send 0012 at the start, and to answer
    /// every 0008 for smooth playback.
    fn read_ch1(&mut self, cmd: &[u8], out: &mut Out) -> Msg {
        match (cmd[0], cmd[1]) {
            (0x00, 0x00) => {
                // The answer copies the last 32 bytes of the command.
                if cmd.len() < CMD_HEADER_16 + 32 {
                    return Msg::Unknown;
                }
                let ack = self.ack_client_start(cmd);
                self.write(1, ack, out);
                let start = self.msg_0012();
                self.write(1, start, out);
                Msg::ClientStart
            }
            (0x00, 0x07) => {
                let ack = self.ack_0007();
                self.write(1, ack, out);
                Msg::Other
            }
            (0x00, 0x08) => {
                let ack = self.ack_0008(cmd);
                self.write(1, ack, out);
                Msg::Other
            }
            (0x00, 0x13) => Msg::Other, // answer to 0012
            _ => Msg::Unknown,
        }
    }

    fn ack_client_start(&self, req: &[u8]) -> Vec<u8> {
        // <- 000008000000000000000000000000001a0200004f47c714 ... 00000000000000000100000004000000fb071f00000000000000000000000300
        // -> 00140b00000000000000000000000000200000004f47c714     00000000000000000100000004000000fb071f00000000000000000000000300
        const SIZE: usize = 32;
        let mut msg = self.msg(MSG_HEADER + CMD_HEADER_16 + SIZE);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x14\x0b\x00");
        cmd[16] = SIZE as u8;
        put(cmd, 20, &req[20..24]); // request ID (random)
        put(cmd, CMD_HEADER_16, &req[req.len() - SIZE..]);
        msg
    }

    fn msg_0012(&self) -> Vec<u8> {
        const SIZE: usize = 12;
        let mut msg = self.msg(MSG_HEADER + CMD_HEADER_16 + SIZE);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x12\x0b\x00");
        cmd[16] = SIZE as u8;
        cmd[CMD_HEADER_16] = 2;
        cmd[CMD_HEADER_16 + 4] = 1;
        cmd[CMD_HEADER_16 + 9] = 1;
        msg
    }

    fn ack_0007(&self) -> Vec<u8> {
        // <- 000708000000000000000000000000000c00000001000000000000001c551f7a00000000
        // -> 010a0b00000000000000000000000000000000000100000000000000
        let mut msg = self.msg(MSG_HEADER + 28);
        put(&mut msg, MSG_HEADER, b"\x01\x0a\x0b\x00");
        msg[MSG_HEADER + 20] = 1;
        msg
    }

    fn ack_0008(&self, req: &[u8]) -> Vec<u8> {
        // <- 000808000000000000000000000000000000f9f0010000000200000050f31f7a
        // -> 01090b0000000000000000000000000000000000010000000200000050f31f7a
        let mut msg = self.msg(MSG_HEADER + 28);
        put(&mut msg, MSG_HEADER, b"\x01\x09\x0b\x00");
        put(&mut msg, MSG_HEADER + 20, &req[20..]);
        msg
    }
}

pub(super) struct Session25 {
    base: Session16,
    reorder: ReorderBuffer,
    seq_cmd2: u16,
    seq_counters: u16,
    recv_pkt0: u16,
    recv_pkt1: u16,
    recv_cmd2: u16,
}

impl Session25 {
    pub fn new(sid8: &[u8; 8], inbox: Arc<Inbox>) -> Self {
        Session25 {
            base: Session16::new(sid8, inbox),
            reorder: ReorderBuffer::new(5),
            seq_cmd2: 0,
            seq_counters: 0,
            recv_pkt0: 0,
            recv_pkt1: 0,
            recv_cmd2: 0,
        }
    }

    fn next_cmd(&mut self) -> u16 {
        let seq = self.base.seq_cmd;
        self.base.seq_cmd = seq.wrapping_add(1);
        seq
    }

    /// ```text
    /// 0   0070      command
    /// 2   0b00      version
    /// 4   1000      sequence, shared with the counters
    /// 8   0070      command again
    /// 10  0300      command sequence
    /// 12  0100      number of chunks
    /// 14  0000      chunk number
    /// 16  5500      size
    /// 20  03000000  command sequence again
    /// 28  01010000  command type
    /// ```
    fn command(&mut self, ctrl: u32, payload: &[u8]) -> Vec<u8> {
        let size = MSG_HEADER + CMD_HEADER_25 + 4 + payload.len();
        let mut msg = self.base.msg(size);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x70\x0b\x00");
        put16(cmd, 4, self.next_cmd());
        cmd[9] = 0x70;
        cmd[12] = 1;
        put16(cmd, 16, (size - 52) as u16);
        put16(cmd, 10, self.seq_cmd2);
        put16(cmd, 20, self.seq_cmd2);
        self.seq_cmd2 = self.seq_cmd2.wrapping_add(1);
        put32(cmd, CMD_HEADER_25, ctrl);
        put(cmd, CMD_HEADER_25 + 4, payload);
        msg
    }

    fn read(&mut self, channel: u8, cmd: &[u8], out: &mut Out) -> Msg {
        // Only some messages have the full header: counters are 24 bytes and
        // 0a08 is 16.
        if cmd.len() < 16 {
            return Msg::Unknown;
        }
        if channel != 0 {
            return self.read_ch1(cmd, out);
        }
        match cmd[0] {
            0x03 | 0x05 | 0x07 => {
                if cmd.len() < CMD_HEADER_25 {
                    return Msg::MediaLost;
                }
                let mut res = self.chunk(cmd, true, out);
                while let Some(cmd) = self.reorder.pop() {
                    res = self.chunk(&cmd, false, out);
                }
                res
            }
            0x00 => {
                let counters = self.msg_counters();
                self.base.write(0, counters, out);
                self.recv_cmd2 = le16(cmd, 2);
                match cmd[1] {
                    0x10 => Msg::Other,
                    0x21 => Msg::ClientStartAck2,
                    0x70 if cmd.len() >= CMD_HEADER_25 + 4 => {
                        self.base.inbox.command(&cmd[CMD_HEADER_25..]);
                        Msg::Command
                    }
                    0x71 => Msg::CommandAck,
                    _ => Msg::Unknown,
                }
            }
            // The camera's counters; at 12 the last command it received.
            0x09 if self.base.seq_cmd > le16(cmd, 12) => Msg::CommandAck,
            0x09 => Msg::Counters,
            0x0a => {
                // <- 0a080b005b0000000b51590002000000
                // -> 0b000b00000001000b5103000300000000000000
                let mut ack = self.base.msg(MSG_HEADER + 20);
                put(&mut ack, MSG_HEADER, b"\x0b\x00\x0b\x00");
                put(&mut ack, MSG_HEADER + 8, &cmd[8..10]);
                self.base.write(0, ack, out);
                Msg::Other
            }
            _ => Msg::Unknown,
        }
    }

    /// Adds one piece of a frame. Bit 3 of byte 1 marks a longer outer header.
    ///
    /// ```text
    /// 0   0700      command
    /// 2   0b00      version
    /// 4   2700      sequence
    /// 8   0700      command again
    /// 10  1400      sequence
    /// 12  1300      number of chunks in this frame
    /// 14  1100      chunk number from 0, trailer size on the last chunk
    /// 16  0004      size
    /// 20  02000000  previous frame number, from 0
    /// 24  03000000  this frame number, from 1
    ///
    /// 0   070d0b00
    /// 4   30000000
    /// 8   5c965500 ffff0000  unknown
    /// 16  0701      command again, and so on
    /// ```
    fn chunk(&mut self, cmd: &[u8], check_order: bool, out: &mut Out) -> Msg {
        let flags = cmd[1];
        let start = if flags & 0b1000 == 0 { 8 } else { 16 };
        let Some(inner) = cmd.get(start..).filter(|b| b.len() >= 20) else {
            return Msg::MediaLost;
        };
        let seq = le16(inner, 2);

        if check_order {
            if seq != self.reorder.next {
                self.reorder.push(seq, cmd);
                return Msg::MediaReorder;
            }
            self.reorder.advance();
        }

        // A last chunk has 0x20 as its number, also when it is the only one.
        let data = &mut self.base.wait_data;
        if le16(inner, 6) == 0 || le16(inner, 4) == 1 {
            data.clear();
            self.base.wait_chunk = seq;
        } else if seq != self.base.wait_chunk {
            return Msg::MediaLost;
        }
        if data.len() > MAX_FRAME {
            data.clear();
            return Msg::MediaLost;
        }
        data.extend_from_slice(&inner[20..]);
        if flags & 0b0001 == 0 {
            self.base.wait_chunk = seq.wrapping_add(1);
            return Msg::MediaChunk;
        }

        self.recv_pkt1 = seq;
        let counters = self.msg_counters();
        self.base.write(0, counters, out);

        let data = &self.base.wait_data;
        let Some(n) = data.len().checked_sub(info_size(inner)) else {
            return Msg::MediaLost;
        };
        let (data, info) = data.split_at(n);
        self.base.inbox.frame(data, info);
        Msg::MediaFrame
    }

    /// ```text
    /// 0   09000b00  command, version
    /// 4   2700      sequence, shared with commands
    /// 8   1300      previous value of the next field; why is unknown
    /// 10  2600      last frame's sequence
    /// 12  0400      last command's sequence
    /// 18  1400      number of counters sent
    /// 20  d91a      random
    /// ```
    fn msg_counters(&mut self) -> Vec<u8> {
        let mut msg = self.base.msg(MSG_HEADER + CMD_HEADER_16);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x09\x00\x0b\x00");
        put16(cmd, 4, self.next_cmd());
        put16(cmd, 8, self.recv_pkt0);
        self.recv_pkt0 = self.recv_pkt1;
        put16(cmd, 10, self.recv_pkt1);
        put16(cmd, 12, self.recv_cmd2);
        put16(cmd, 18, self.seq_counters);
        self.seq_counters = self.seq_counters.wrapping_add(1);
        put16(cmd, 20, unix_millis() as u16);
        msg
    }

    fn read_ch1(&mut self, cmd: &[u8], out: &mut Out) -> Msg {
        match (cmd[0], cmd[1]) {
            (0x00, 0x00) => Msg::ClientStart,
            (0x00, 0x07) => {
                let ack = self.base.ack_0007();
                self.base.write(1, ack, out);
                Msg::Other
            }
            (0x00, 0x20) if cmd.len() >= CMD_HEADER_16 => {
                let ack = self.ack_client_start2(cmd);
                self.base.write(1, ack, out);
                Msg::ClientStart2
            }
            (0x09, 0x00) | (0x0a, 0x08) => Msg::Other,
            _ => Msg::Unknown,
        }
    }

    fn ack_client_start2(&self, req: &[u8]) -> Vec<u8> {
        const SIZE: usize = 36;
        let mut msg = self.base.msg(MSG_HEADER + CMD_HEADER_25 + SIZE);
        let cmd = &mut msg[MSG_HEADER..];
        put(cmd, 0, b"\x00\x21\x0b\x00");
        cmd[16] = SIZE as u8;
        put(cmd, 20, &req[20..24]); // request ID (random)
        let data = &mut cmd[CMD_HEADER_25..];
        data[5] = 1;
        data[7] = 1;
        data[8] = 1;
        data[12] = 4;
        put(data, 16, b"\xfb\x07\x1f\x00");
        data[30] = 3;
        data[32] = 1;
        msg
    }
}

/// Size of the trailer at the end of a frame. The last chunk has it in place
/// of its number: 0x20, or 0x28 and 0x30 on Wyze cameras.
fn info_size(inner: &[u8]) -> usize {
    let chunks = le16(inner, 4);
    match le16(inner, 6) {
        // Otherwise it can be a real chunk number.
        size @ (0x28 | 0x30) if size + 1 != chunks => size.into(),
        _ => 32,
    }
}

/// Puts packets back in order. It holds a few that came early, then gives up
/// on the missing ones. A packet from behind also takes a slot, as in the
/// reference client: that is how it follows a camera that starts over at 0.
struct ReorderBuffer {
    held: HashMap<u16, Vec<u8>>,
    next: u16,
    size: usize,
}

impl ReorderBuffer {
    fn new(size: usize) -> Self {
        ReorderBuffer {
            held: HashMap::new(),
            next: 0,
            size,
        }
    }

    fn advance(&mut self) {
        self.next = self.next.wrapping_add(1);
    }

    fn push(&mut self, seq: u16, data: &[u8]) {
        self.held.insert(seq, data.to_vec());
    }

    fn pop(&mut self) -> Option<Vec<u8>> {
        loop {
            let found = self.held.remove(&self.next);
            if found.is_none() && self.held.len() < self.size {
                return None;
            }
            self.advance();
            if found.is_some() {
                return found;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Vectors, hex, hexes, unhex};
    use super::*;
    use std::time::Instant;

    // From a Wyze Pan v1 (TUTK/23 SDK 3.1.10.242),
    // IDisposable/docker-wyze-bridge#203.
    const PAN_LOGIN: &str = "0402170a4800000008041200c1bd00000c000000c1bdd3327dbef218\
        00210a00100000000000000000000000240000004107c98f\
        00000000000100010000000004000000fb071f0000000000000000000000030001000000";
    const PAN_COUNTERS: &str = "0402170a2400020008041200c1bd00000c000000c1bdd3327dbef218\
        09000a0001000000ffffffffffff0000000000000e191f77";

    fn session16() -> (Session16, Arc<Inbox>) {
        let inbox = Arc::new(Inbox::new());
        (Session16::new(&[0; 8], inbox.clone()), inbox)
    }

    fn session25() -> (Session25, Arc<Inbox>) {
        let inbox = Arc::new(Inbox::new());
        (Session25::new(&[0; 8], inbox.clone()), inbox)
    }

    #[test]
    fn session_choice() {
        let new = unhex(PAN_LOGIN);
        let mut old = new.clone();
        old[29] = 0x14;
        assert!(!use_session_25(18, &old));
        assert!(use_session_25(23, &new));
        assert!(use_session_25(25, &old));
        assert!(!use_session_25(23, &[]));
    }

    #[test]
    fn s16_rejects_sizes_past_the_buffer() {
        let (mut s, _) = session16();
        s.wait_frame = 1;
        s.wait_chunk = 1;
        s.wait_size = 2048;
        s.wait_data = vec![0; 2048];
        let mut cmd = vec![0; CMD_HEADER_16];
        put(&mut cmd, 0, &[1, 3]);
        put16(&mut cmd, 4, 1);
        put32(&mut cmd, 8, 2220);
        put16(&mut cmd, 12, 1);
        assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::MediaLost);
    }

    #[test]
    fn s16_rejects_short_media() {
        let (mut s, _) = session16();
        assert_eq!(s.read(0, &[1, 3], &mut vec![]), Msg::MediaLost);
        let mut cmd = vec![0; CMD_HEADER_16];
        put(&mut cmd, 0, &[1, 4]);
        put16(&mut cmd, 14, 1);
        assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::MediaLost);
    }

    #[test]
    fn s25_counters_acknowledge_commands() {
        let (mut s, _) = session25();
        s.command(0x100, b"HL");
        let mut cmd = unhex(PAN_COUNTERS)[28..].to_vec();
        assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::Counters); // none received yet
        put16(&mut cmd, 12, 0); // the camera received command 0
        assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::CommandAck);
    }

    // A 0a08 message has 16 bytes (AlexxIT/go2rtc#2248).
    #[test]
    fn s25_answers_0a08() {
        let (mut s, _) = session25();
        let mut out = vec![];
        let cmd = unhex("0a080a000000f8b6941f320001000000");
        assert_eq!(s.read(0, &cmd, &mut out), Msg::Other);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn s25_queues_commands() {
        let (mut s, inbox) = session25();
        let mut cmd = vec![0; CMD_HEADER_25 + 5];
        cmd[1] = 0x70;
        cmd[CMD_HEADER_25] = 7;
        cmd[CMD_HEADER_25 + 4] = b'a';
        assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::Command);
        assert_eq!(inbox.commands.pop(None), Ok((7, b"a".to_vec())));
    }

    #[test]
    fn s25_rejects_short_packets() {
        let (mut s, _) = session25();
        let mut long_header = vec![0; 32];
        put(&mut long_header, 0, &[7, 9]); // flag 8 needs 36 bytes
        for cmd in [vec![], vec![0, 0x70], vec![0; 27], long_header] {
            s.read(0, &cmd, &mut vec![]);
            s.read(1, &cmd, &mut vec![]);
        }
        let mut cmd = vec![0; CMD_HEADER_25 + 4];
        put(&mut cmd, 0, &[7, 1]);
        assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::MediaLost);
    }

    #[test]
    fn s25_trailer_size() {
        for (chunks, marker, want) in [
            (1, 0x20, 32),
            (5, 0x28, 40),
            (5, 0x30, 48),
            (0x29, 0x28, 32), // chunk 40 of 41
            (1, 0, 32),
        ] {
            let (mut s, inbox) = session25();
            let mut cmd = vec![0; CMD_HEADER_25 + 100];
            put(&mut cmd, 0, &[7, 1]);
            cmd[12] = chunks;
            cmd[14] = marker;
            assert_eq!(info_size(&cmd[8..]), want);
            if chunks == 1 {
                assert_eq!(s.read(0, &cmd, &mut vec![]), Msg::MediaFrame);
                let (info, data) = inbox.frames.pop(Some(Instant::now())).unwrap();
                assert_eq!((info.len(), data.len()), (want, 100 - want));
            }
        }
    }

    fn code(msg: Msg) -> u32 {
        match msg {
            Msg::Unknown => 0,
            Msg::ClientStart => 4,
            Msg::ClientStart2 => 5,
            Msg::ClientStartAck2 => 6,
            Msg::Command => 7,
            Msg::CommandAck => 8,
            Msg::Counters => 9,
            Msg::MediaChunk => 10,
            Msg::MediaFrame => 11,
            Msg::MediaReorder => 12,
            Msg::MediaLost => 13,
            Msg::Other => 15,
        }
    }

    /// Clears the clock values in a message to the camera.
    fn no_clock(mut msgs: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        for m in &mut msgs {
            match (m[28], m[29]) {
                (0, 0x70) if m[37] == 0 => put32(m, 48, 0), // Session16 command
                (9, 0) => put16(m, 48, 0),
                _ => {}
            }
        }
        msgs
    }

    // Thousands of messages in, and every reply, command and frame out.
    #[test]
    fn matches_go() {
        let v = Vectors::load("sessions.txt");
        let mut inbox = Arc::new(Inbox::new());
        let mut session = None;
        for (line, r) in v.0.iter().enumerate() {
            let mut out = vec![];
            match r[0].as_str() {
                "new" => {
                    let sid = hex(&r[2]).try_into().unwrap();
                    inbox = Arc::new(Inbox::new());
                    session = Some(match r[1].as_str() {
                        "16" => Session::S16(Session16::new(&sid, inbox.clone())),
                        _ => Session::S25(Session25::new(&sid, inbox.clone())),
                    });
                }
                "start" => {
                    let Some(Session::S16(s)) = &session else {
                        panic!()
                    };
                    let want = hex(&r[2]);
                    let got = s.client_start(r[1] == "1", "admin", "888888", le32(&want, 48));
                    assert_eq!(got, want);
                }
                "send" => {
                    let s = session.as_mut().unwrap();
                    let msg = s.command(r[1].parse().unwrap(), &hex(&r[2]));
                    s.write(0, msg, &mut out);
                    assert_eq!(no_clock(out), no_clock(hexes(&r[3])), "{line}");
                }
                "read" => {
                    let s = session.as_mut().unwrap();
                    let msg = s.read(r[1].parse().unwrap(), &hex(&r[2]), &mut out);
                    let want = r[3].parse::<u32>().unwrap().min(15);
                    assert_eq!(code(msg), want, "{line}");
                    assert_eq!(no_clock(out), no_clock(hexes(&r[4])), "{line}");
                    let now = Some(Instant::now());
                    let commands: Vec<_> = std::iter::from_fn(|| inbox.commands.pop(now).ok())
                        .map(|(ctrl, data)| [&ctrl.to_le_bytes()[..], &data].concat())
                        .collect();
                    assert_eq!(commands, hexes(&r[5]), "{line}");
                    let (infos, datas): (Vec<_>, Vec<_>) =
                        std::iter::from_fn(|| inbox.frames.pop(now).ok()).unzip();
                    assert_eq!(infos, hexes(&r[6]), "{line}");
                    assert_eq!(datas, hexes(&r[7]), "{line}");
                }
                other => panic!("{other}"),
            }
        }
    }
}
