use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio::runtime::Runtime;
use tokio::time::timeout;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const MAX_RESPONSE: usize = 256 * 1024;
pub const STATUS: &[u8] = b"GET /v1/join HTTP/1.1\r\nHost: flood\r\n\r\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Status(u16, String),
    Closed,
    Timeout,
    Failed(io::ErrorKind),
}

impl Reply {
    pub fn label(&self) -> String {
        match self {
            Self::Status(code, _) => format!("HTTP {code}"),
            Self::Closed => "closed without a reply".into(),
            Self::Timeout => "no reply before the timeout".into(),
            Self::Failed(kind) => format!("connection failed ({kind})"),
        }
    }
}

pub fn runtime() -> io::Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

pub async fn connect(source: IpAddr, target: SocketAddr) -> io::Result<TcpStream> {
    let socket = if target.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    if !source.is_unspecified() {
        socket.bind(SocketAddr::new(source, 0))?;
    }
    match timeout(CONNECT_TIMEOUT, socket.connect(target)).await {
        Ok(result) => result,
        Err(_) => Err(io::ErrorKind::TimedOut.into()),
    }
}

pub fn parse(raw: &[u8]) -> Reply {
    if raw.is_empty() {
        return Reply::Closed;
    }
    let text = String::from_utf8_lossy(raw);
    let code = text
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Reply::Status(code, body)
}

pub async fn read_reply(stream: &mut TcpStream, wait: Duration) -> Reply {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let read = timeout(wait, async {
        loop {
            match stream.read(&mut buf).await {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    raw.extend_from_slice(buf.get(..n).unwrap_or_default());
                    if raw.len() > MAX_RESPONSE {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    })
    .await;
    match read {
        Err(_) if raw.is_empty() => Reply::Timeout,
        Err(_) | Ok(Ok(())) => parse(&raw),
        Ok(Err(e)) if raw.is_empty() => match e.kind() {
            io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe => Reply::Closed,
            kind => Reply::Failed(kind),
        },
        Ok(Err(_)) => parse(&raw),
    }
}

pub async fn exchange(source: IpAddr, target: SocketAddr, request: &[u8], wait: Duration) -> Reply {
    let mut stream = match connect(source, target).await {
        Ok(s) => s,
        Err(e) => return Reply::Failed(e.kind()),
    };
    if let Err(e) = stream.write_all(request).await {
        return match e.kind() {
            io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe => Reply::Closed,
            kind => Reply::Failed(kind),
        };
    }
    read_reply(&mut stream, wait).await
}

pub fn blocking_exchange(
    source: IpAddr,
    target: SocketAddr,
    request: &[u8],
    wait: Duration,
) -> Reply {
    match runtime() {
        Ok(rt) => rt.block_on(exchange(source, target, request, wait)),
        Err(e) => Reply::Failed(e.kind()),
    }
}

pub fn post_join(offer: &str) -> Vec<u8> {
    post("/v1/join/1234567890", "application/sdp", offer.as_bytes())
}

pub fn post(path: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "POST {path} HTTP/1.1\r\nHost: flood\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

pub fn probe_sources(sources: &[IpAddr], target: SocketAddr) {
    println!("server view of the attacking addresses (GET /v1/join):");
    for &source in sources {
        let reply = blocking_exchange(source, target, STATUS, Duration::from_secs(3));
        let verdict = match &reply {
            Reply::Status(200, _) => "served".to_string(),
            Reply::Closed | Reply::Timeout => format!("blocked ({})", reply.label()),
            other => other.label(),
        };
        println!("  {source:<16} {verdict}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_replies_without_panicking() {
        assert_eq!(parse(b""), Reply::Closed);
        assert_eq!(
            parse(b"HTTP/1.1 429 Too Many\r\n\r\nslow"),
            Reply::Status(429, "slow".into())
        );
        assert_eq!(parse(b"\xff\xfe"), Reply::Status(0, String::new()));
        assert_eq!(parse(b"HTTP/1.1"), Reply::Status(0, String::new()));
    }
}
