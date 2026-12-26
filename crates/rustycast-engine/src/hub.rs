use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::broadcast::{Receiver, Sender, channel};

use crate::{lock, secs_to_frames};

/// A self-contained piece of encoded audio. A listener can start or continue at any packet.
#[derive(Clone, Debug)]
pub struct Packet {
    pub data: Bytes,
    pub frames: u32,
}

/// Packets a listener may fall behind before it starts to lose some.
const QUEUE: usize = 1024;
/// How long an output without listeners keeps being encoded.
const LINGER: Duration = Duration::from_secs(20);

struct State {
    history: VecDeque<Packet>,
    frames: u64,
    last_used: Option<Instant>,
}

/// Distributes one encoded output to any number of listeners.
pub struct Hub {
    sender: Sender<Packet>,
    state: Mutex<State>,
    burst: u64,
    always_on: bool,
}

pub struct Subscription {
    /// Recent audio, so that players can fill their buffer at once.
    pub burst: Vec<Packet>,
    pub live: Receiver<Packet>,
}

impl Hub {
    pub(crate) fn new(burst_secs: f64, always_on: bool) -> Self {
        Self {
            sender: channel(QUEUE).0,
            state: Mutex::new(State { history: VecDeque::new(), frames: 0, last_used: None }),
            burst: secs_to_frames(burst_secs),
            always_on,
        }
    }

    pub fn subscribe(&self) -> Subscription {
        // Publishing takes the same lock, so nothing is missed or duplicated in between.
        let mut state = lock(&self.state);
        state.last_used = Some(Instant::now());
        Subscription {
            burst: state.history.iter().cloned().collect(),
            live: self.sender.subscribe(),
        }
    }

    pub fn listeners(&self) -> usize {
        self.sender.receiver_count()
    }

    /// Whether anybody needs this output. Encoding for nobody would only cost energy.
    pub(crate) fn is_active(&self) -> bool {
        if self.always_on {
            return true;
        }
        let mut state = lock(&self.state);
        if self.listeners() > 0 {
            state.last_used = Some(Instant::now());
        }
        let active = state.last_used.is_some_and(|t| t.elapsed() < LINGER);
        if !active && !state.history.is_empty() {
            // Would be ancient by the time somebody comes back.
            state.history.clear();
            state.frames = 0;
        }
        active
    }

    pub(crate) fn publish(&self, packet: Packet) {
        let mut state = lock(&self.state);
        if self.burst > 0 {
            state.frames += packet.frames as u64;
            state.history.push_back(packet.clone());
            while let Some(first) = state.history.front()
                && state.frames - first.frames as u64 >= self.burst
            {
                state.frames -= first.frames as u64;
                state.history.pop_front();
            }
        }
        // Fails only when nobody listens.
        let _ = self.sender.send(packet);
    }
}
