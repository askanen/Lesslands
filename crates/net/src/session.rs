use std::fmt;
use std::net::SocketAddr;

use lesslands_auth::VerifiedIdentity;

pub use lesslands_types::SessionId;

#[derive(Debug)]
pub enum NetEvent {
    Connected {
        session: SessionId,
        address: SocketAddr,
        identity: Box<VerifiedIdentity>,
    },
    Message {
        session: SessionId,
        message: Vec<u8>,
    },
    Disconnected {
        session: SessionId,
        reason: DisconnectReason,
    },
}

#[derive(Debug)]
pub enum NetCommand {
    Send {
        session: SessionId,
        message: Vec<u8>,
    },
    Disconnect {
        session: SessionId,
        farewell: Option<Vec<u8>>,
    },
    Silence {
        session: SessionId,
    },
    Strike {
        session: SessionId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    Closed,
    TimedOut,
    Requested,
    Silenced,
    ProtocolError,
    Overloaded,
    Blocked,
    Shutdown,
}

impl fmt::Display for DisconnectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Closed => "closed by the client",
            Self::TimedOut => "timed out",
            Self::Requested => "disconnected by the server",
            Self::Silenced => "dropped silently",
            Self::ProtocolError => "transport protocol error",
            Self::Overloaded => "over a transport budget",
            Self::Blocked => "address blocked",
            Self::Shutdown => "server shutting down",
        })
    }
}
