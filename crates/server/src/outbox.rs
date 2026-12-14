use std::collections::{HashMap, VecDeque};

use lesslands_net::session::{NetCommand, SessionId};
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;

pub const SESSION_LIMIT: usize = 8 * 1024 * 1024;
pub const TOTAL_LIMIT: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overflow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flush {
    Done,
    Pending,
    Closed,
}

#[derive(Debug)]
pub struct Outbox {
    queue: VecDeque<NetCommand>,
    queued: HashMap<SessionId, usize>,
    total: usize,
    session_limit: usize,
    total_limit: usize,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::new(SESSION_LIMIT, TOTAL_LIMIT)
    }
}

impl Outbox {
    pub fn new(session_limit: usize, total_limit: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            queued: HashMap::new(),
            total: 0,
            session_limit,
            total_limit,
        }
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn queued_bytes(&self, session: SessionId) -> usize {
        self.queued.get(&session).copied().unwrap_or(0)
    }

    pub fn send(&mut self, session: SessionId, message: Vec<u8>) -> Result<(), Overflow> {
        let len = message.len();
        let queued = self.queued_bytes(session).saturating_add(len);
        let total = self.total.saturating_add(len);
        if queued > self.session_limit || total > self.total_limit {
            return Err(Overflow);
        }
        self.queued.insert(session, queued);
        self.total = total;
        self.queue.push_back(NetCommand::Send { session, message });
        Ok(())
    }

    pub fn disconnect(&mut self, session: SessionId, farewell: Option<Vec<u8>>) {
        self.queue
            .push_back(NetCommand::Disconnect { session, farewell });
    }

    pub fn strike(&mut self, session: SessionId) {
        self.forget(session);
        self.queue.push_back(NetCommand::Strike { session });
        self.queue.push_back(NetCommand::Disconnect {
            session,
            farewell: None,
        });
    }

    pub fn silence(&mut self, session: SessionId) {
        self.forget(session);
        self.queue.push_back(NetCommand::Silence { session });
    }

    pub fn forget(&mut self, session: SessionId) {
        if self.queued.remove(&session).is_none() {
            return;
        }
        let mut freed = 0usize;
        self.queue.retain(|c| match c {
            NetCommand::Send {
                session: s,
                message,
            } if *s == session => {
                freed = freed.saturating_add(message.len());
                false
            }
            _ => true,
        });
        self.total = self.total.saturating_sub(freed);
    }

    pub fn pop(&mut self) -> Option<NetCommand> {
        let command = self.queue.pop_front()?;
        self.release(&command);
        Some(command)
    }

    pub fn drain(&mut self) -> Vec<NetCommand> {
        let mut out = Vec::with_capacity(self.queue.len());
        while let Some(c) = self.pop() {
            out.push(c);
        }
        out
    }

    pub fn flush(&mut self, commands: &Sender<NetCommand>) -> Flush {
        while let Some(command) = self.queue.pop_front() {
            let len = sent_len(&command);
            match commands.try_send(command) {
                Ok(()) => self.release_len(&len),
                Err(TrySendError::Full(command)) => {
                    self.queue.push_front(command);
                    return Flush::Pending;
                }
                Err(TrySendError::Closed(_)) => return Flush::Closed,
            }
        }
        Flush::Done
    }

    fn release(&mut self, command: &NetCommand) {
        let len = sent_len(command);
        self.release_len(&len);
    }

    fn release_len(&mut self, len: &Option<(SessionId, usize)>) {
        let Some((session, len)) = *len else { return };
        self.total = self.total.saturating_sub(len);
        if let Some(queued) = self.queued.get_mut(&session) {
            *queued = queued.saturating_sub(len);
            if *queued == 0 {
                self.queued.remove(&session);
            }
        }
    }
}

fn sent_len(command: &NetCommand) -> Option<(SessionId, usize)> {
    match command {
        NetCommand::Send { session, message } => Some((*session, message.len())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    fn id(n: u64) -> SessionId {
        SessionId::from_raw(n)
    }

    #[test]
    fn limits_bytes_per_session_and_in_total() {
        let mut out = Outbox::new(10, 15);
        assert_eq!(out.send(id(1), vec![0; 6]), Ok(()));
        assert_eq!(out.send(id(1), vec![0; 5]), Err(Overflow));
        assert_eq!(out.send(id(2), vec![0; 9]), Ok(()));
        assert_eq!(out.send(id(3), vec![0; 1]), Err(Overflow));
        out.forget(id(1));
        assert_eq!(out.queued_bytes(id(1)), 0);
        assert_eq!(out.send(id(3), vec![0; 5]), Ok(()));
        out.silence(id(2));
        assert_eq!(out.len(), 2);
        let drained = out.drain();
        assert!(matches!(drained.first(), Some(NetCommand::Send { .. })));
        assert!(matches!(drained.get(1), Some(NetCommand::Silence { .. })));
        assert_eq!(out.send(id(4), vec![0; 10]), Ok(()));
    }

    #[test]
    fn a_strike_drops_pending_replies_then_disconnects_silently() {
        let mut out = Outbox::default();
        assert_eq!(out.send(id(1), vec![0; 6]), Ok(()));
        assert_eq!(out.send(id(2), vec![0; 6]), Ok(()));
        out.strike(id(1));
        let drained = out.drain();
        assert_eq!(drained.len(), 3);
        assert!(
            matches!(drained.first(), Some(NetCommand::Send { session, .. }) if *session == id(2))
        );
        assert!(
            matches!(drained.get(1), Some(NetCommand::Strike { session }) if *session == id(1))
        );
        assert!(matches!(
            drained.get(2),
            Some(NetCommand::Disconnect { session, farewell: None }) if *session == id(1)
        ));
    }

    #[test]
    fn flush_never_waits_on_a_full_channel() {
        let (tx, mut rx) = mpsc::channel(2);
        let mut out = Outbox::default();
        for n in 0..5 {
            assert_eq!(out.send(id(n), vec![1; 4]), Ok(()));
        }
        assert_eq!(out.flush(&tx), Flush::Pending);
        assert_eq!(out.len(), 3);
        assert!(rx.try_recv().is_ok());
        assert_eq!(out.flush(&tx), Flush::Pending);
        assert_eq!(out.len(), 2);
        while rx.try_recv().is_ok() {}
        assert_eq!(out.flush(&tx), Flush::Done);
        assert!(out.is_empty());
        assert_eq!(out.queued_bytes(id(0)), 0);
        drop(rx);
        out.disconnect(id(1), None);
        assert_eq!(out.flush(&tx), Flush::Closed);
    }
}
