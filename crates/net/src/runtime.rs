use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lesslands_auth::Jwks;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::timeout_at;

use crate::nethernet::endpoint::{Endpoint, EndpointConfig, Reply};
use crate::nethernet::http::{
    FIRST_BYTE_TIMEOUT, Forwarded, HEADER_TIMEOUT, HttpLimits, Progress, REQUEST_TIMEOUT, Request,
    RequestParser,
};
use crate::nethernet::identity::ServerIdentity;
use crate::nethernet::proxy::{
    ForwardingHeader, ProxyProgress, ProxySource, TrustedProxies, parse_proxy_v2,
};
use crate::session::{NetCommand, NetEvent};
use crate::slots::{Admitted, SlotId, SlotLimits, Slots};

pub const DEFAULT_MAX_SIGNALING_CONNECTIONS: usize = 256;
pub const DEFAULT_MAX_SIGNALING_PER_ADDRESS: usize = 4;
pub const DEFAULT_MAX_SIGNALING_PER_PREFIX48: usize = 16;
pub const DEFAULT_INBOX: usize = 4096;
pub const RECEIVE_BUFFER: usize = 2048;
const READ_CHUNK: usize = 4096;
const EVENT_RETRY: Duration = Duration::from_millis(5);
const LISTEN_BACKLOG: i32 = 1024;
const ACCEPT_BACKOFF_MIN: Duration = Duration::from_millis(10);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub endpoint: EndpointConfig,
    pub http: HttpLimits,
    pub max_signaling_connections: usize,
    pub max_signaling_per_address: usize,
    pub max_signaling_per_prefix48: usize,
    pub inbox: usize,
}

impl RuntimeConfig {
    pub fn new(endpoint: EndpointConfig) -> Self {
        Self {
            endpoint,
            http: HttpLimits::default(),
            max_signaling_connections: DEFAULT_MAX_SIGNALING_CONNECTIONS,
            max_signaling_per_address: DEFAULT_MAX_SIGNALING_PER_ADDRESS,
            max_signaling_per_prefix48: DEFAULT_MAX_SIGNALING_PER_PREFIX48,
            inbox: DEFAULT_INBOX,
        }
    }
}

#[derive(Debug)]
pub struct Sockets {
    udp: UdpSocket,
    signaling: TcpListener,
}

impl Sockets {
    pub async fn bind(udp: SocketAddr, signaling: SocketAddr) -> io::Result<Self> {
        Ok(Self {
            udp: bind_udp(udp)?,
            signaling: bind_tcp(signaling)?,
        })
    }

    pub fn udp_address(&self) -> io::Result<SocketAddr> {
        self.udp.local_addr()
    }

    pub fn signaling_address(&self) -> io::Result<SocketAddr> {
        self.signaling.local_addr()
    }
}

fn open_socket(address: SocketAddr, kind: Type, protocol: Protocol) -> io::Result<Socket> {
    let socket = Socket::new(Domain::for_address(address), kind, Some(protocol))?;
    if address.is_ipv6() {
        socket.set_only_v6(false)?;
    }
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn bind_udp(address: SocketAddr) -> io::Result<UdpSocket> {
    let socket = open_socket(address, Type::DGRAM, Protocol::UDP)?;
    socket.bind(&address.into())?;
    UdpSocket::from_std(socket.into())
}

fn bind_tcp(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = open_socket(address, Type::STREAM, Protocol::TCP)?;
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    socket.bind(&address.into())?;
    socket.listen(LISTEN_BACKLOG)?;
    TcpListener::from_std(socket.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Backoff {
    delay: Duration,
}

impl Backoff {
    const fn new() -> Self {
        Self {
            delay: Duration::ZERO,
        }
    }

    fn failed(&mut self) -> Duration {
        self.delay = self
            .delay
            .saturating_mul(2)
            .clamp(ACCEPT_BACKOFF_MIN, ACCEPT_BACKOFF_MAX);
        self.delay
    }

    fn succeeded(&mut self) {
        self.delay = Duration::ZERO;
    }
}

#[derive(Debug)]
pub struct Channels {
    pub commands: mpsc::Receiver<NetCommand>,
    pub events: mpsc::Sender<NetEvent>,
    pub jwks: watch::Receiver<Option<Arc<Jwks>>>,
}

enum Inbox {
    Datagram {
        source: SocketAddr,
        data: Vec<u8>,
    },
    Request {
        client: Option<IpAddr>,
        request: Request,
        reply: oneshot::Sender<Reply>,
    },
    Strike(IpAddr),
    Command(NetCommand),
    Jwks(Option<Arc<Jwks>>),
    Stop,
}

struct Tasks(Vec<JoinHandle<()>>);

impl Drop for Tasks {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

pub async fn run(
    config: RuntimeConfig,
    sockets: Sockets,
    identity: ServerIdentity,
    channels: Channels,
) -> io::Result<()> {
    let mut endpoint = Endpoint::new(config.endpoint.clone(), identity, Instant::now())
        .map_err(io::Error::other)?;
    let Channels {
        commands,
        events,
        jwks,
    } = channels;
    endpoint.set_jwks(jwks.borrow().clone());
    let udp = Arc::new(sockets.udp);
    let dual_stack = udp.local_addr()?.is_ipv6();
    let (inbox_tx, mut inbox) = mpsc::channel(config.inbox.max(1));
    let _tasks = Tasks(vec![
        tokio::spawn(receive_datagrams(Arc::clone(&udp), inbox_tx.clone())),
        tokio::spawn(accept_signaling(
            sockets.signaling,
            config.http,
            config.endpoint.trusted_proxies.clone(),
            SlotLimits {
                total: config.max_signaling_connections,
                per_address: config.max_signaling_per_address,
                per_prefix48: config.max_signaling_per_prefix48,
            },
            inbox_tx.clone(),
        )),
        tokio::spawn(forward_commands(commands, inbox_tx.clone())),
        tokio::spawn(watch_jwks(jwks, inbox_tx)),
    ]);

    loop {
        while let Some(datagram) = endpoint.poll_transmit() {
            let target = socket_target(datagram.destination, dual_stack);
            let _ = udp.send_to(&datagram.contents, target).await;
        }
        let mut backlog = false;
        let mut receiver_gone = false;
        while endpoint.has_events() {
            match events.try_reserve() {
                Ok(permit) => {
                    if let Some(event) = endpoint.poll_event() {
                        permit.send(event);
                    }
                }
                Err(TrySendError::Full(())) => {
                    backlog = true;
                    break;
                }
                Err(TrySendError::Closed(())) => {
                    receiver_gone = true;
                    break;
                }
            }
        }
        if receiver_gone {
            break;
        }
        let mut wake = endpoint.poll_timeout();
        if backlog {
            wake = wake.min(Instant::now() + EVENT_RETRY);
        }
        let deadline = tokio::time::Instant::from_std(wake);
        let input = match timeout_at(deadline, inbox.recv()).await {
            Err(_) => {
                endpoint.handle_timeout(Instant::now());
                continue;
            }
            Ok(None | Some(Inbox::Stop)) => break,
            Ok(Some(input)) => input,
        };
        let now = Instant::now();
        match input {
            Inbox::Datagram { source, data } => endpoint.handle_datagram(source, &data, now),
            Inbox::Request {
                client,
                request,
                reply,
            } => {
                let answer = match client {
                    Some(client) => endpoint.handle_request(client, request, now, unix_now()),
                    None => endpoint.handle_unattributed_request(request),
                };
                let _ = reply.send(answer);
            }
            Inbox::Strike(ip) => endpoint.strike(ip, now),
            Inbox::Command(command) => endpoint.handle_command(command, now),
            Inbox::Jwks(set) => endpoint.set_jwks(set),
            Inbox::Stop => break,
        }
    }

    endpoint.shutdown(Instant::now());
    while let Some(datagram) = endpoint.poll_transmit() {
        let target = socket_target(datagram.destination, dual_stack);
        let _ = udp.send_to(&datagram.contents, target).await;
    }
    while let Some(event) = endpoint.poll_event() {
        if events.try_send(event).is_err() {
            break;
        }
    }
    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn socket_target(destination: SocketAddr, dual_stack: bool) -> SocketAddr {
    match destination.ip() {
        IpAddr::V4(v4) if dual_stack => {
            SocketAddr::new(IpAddr::V6(v4.to_ipv6_mapped()), destination.port())
        }
        _ => destination,
    }
}

async fn receive_datagrams(udp: Arc<UdpSocket>, inbox: mpsc::Sender<Inbox>) {
    let mut buf = vec![0u8; RECEIVE_BUFFER];
    loop {
        match udp.recv_from(&mut buf).await {
            Ok((len, source)) => {
                let data = buf.get(..len).unwrap_or_default().to_vec();
                if inbox.send(Inbox::Datagram { source, data }).await.is_err() {
                    return;
                }
            }
            Err(_) => tokio::task::yield_now().await,
        }
    }
}

async fn forward_commands(mut commands: mpsc::Receiver<NetCommand>, inbox: mpsc::Sender<Inbox>) {
    while let Some(command) = commands.recv().await {
        if inbox.send(Inbox::Command(command)).await.is_err() {
            return;
        }
    }
    let _ = inbox.send(Inbox::Stop).await;
}

async fn watch_jwks(mut jwks: watch::Receiver<Option<Arc<Jwks>>>, inbox: mpsc::Sender<Inbox>) {
    while jwks.changed().await.is_ok() {
        let current = jwks.borrow_and_update().clone();
        if inbox.send(Inbox::Jwks(current)).await.is_err() {
            return;
        }
    }
}

type SharedSlots = Arc<Mutex<Slots<AbortHandle>>>;

fn lock(slots: &SharedSlots) -> MutexGuard<'_, Slots<AbortHandle>> {
    slots.lock().unwrap_or_else(PoisonError::into_inner)
}

struct SlotGuard {
    id: SlotId,
    slots: SharedSlots,
}

impl SlotGuard {
    fn headers_read(&self) {
        lock(&self.slots).headers_read(self.id);
    }

    fn assign(&self, client: IpAddr) -> bool {
        lock(&self.slots).assign(self.id, client)
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        lock(&self.slots).release(self.id);
    }
}

#[derive(Debug, Clone, Copy)]
struct Origin {
    peer: IpAddr,
    proxy: Option<ForwardingHeader>,
}

async fn accept_signaling(
    listener: TcpListener,
    limits: HttpLimits,
    proxies: TrustedProxies,
    slot_limits: SlotLimits,
    inbox: mpsc::Sender<Inbox>,
) {
    let slots: SharedSlots = Arc::new(Mutex::new(Slots::new(slot_limits)));
    let mut backoff = Backoff::new();
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            tokio::time::sleep(backoff.failed()).await;
            continue;
        };
        backoff.succeeded();
        let peer = peer.ip().to_canonical();
        let origin = Origin {
            peer,
            proxy: proxies.contains(peer).then(|| proxies.header()),
        };
        let owner = origin.proxy.is_none().then_some(peer);
        let admitted = lock(&slots).admit(owner, Instant::now());
        let Some(Admitted { id, evicted }) = admitted else {
            continue;
        };
        if let Some(evicted) = evicted {
            evicted.abort();
        }
        let guard = SlotGuard {
            id,
            slots: Arc::clone(&slots),
        };
        let task = tokio::spawn(serve(stream, origin, limits, inbox.clone(), guard));
        lock(&slots).set_handle(id, task.abort_handle());
    }
}

async fn serve<S>(
    mut stream: S,
    origin: Origin,
    limits: HttpLimits,
    inbox: mpsc::Sender<Inbox>,
    slot: SlotGuard,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let opened = tokio::time::Instant::now();
    let first_byte = opened + FIRST_BYTE_TIMEOUT;
    let headers = opened + HEADER_TIMEOUT;
    let deadline = opened + REQUEST_TIMEOUT;
    let mut parser = RequestParser::new(limits);
    let mut buf = [0u8; READ_CHUNK];
    let mut received = false;
    let mut client = origin.proxy.is_none().then_some(origin.peer);
    let mut prelude = (origin.proxy == Some(ForwardingHeader::ProxyV2)).then(Vec::new);
    let request = loop {
        let wait = if !received {
            first_byte
        } else if !parser.headers_complete() {
            headers
        } else {
            deadline
        };
        let len = match timeout_at(wait, stream.read(&mut buf)).await {
            Ok(Ok(len)) if len > 0 => len,
            _ => return,
        };
        received = true;
        let chunk = buf.get(..len).unwrap_or_default();
        let held;
        let input = match prelude.as_mut() {
            None => chunk,
            Some(pending) => {
                pending.extend_from_slice(chunk);
                let start = match parse_proxy_v2(pending) {
                    Ok(ProxyProgress::NeedMore) => continue,
                    Ok(ProxyProgress::Absent) => 0,
                    Ok(ProxyProgress::Complete { source, len }) => {
                        if let ProxySource::Client(ip) = source {
                            if !slot.assign(ip) {
                                return;
                            }
                            client = Some(ip);
                        }
                        len
                    }
                    Err(_) => return,
                };
                held = prelude.take().unwrap_or_default();
                held.get(start..).unwrap_or_default()
            }
        };
        let progress = parser.feed(input);
        if parser.headers_complete() {
            slot.headers_read();
            if origin.proxy == Some(ForwardingHeader::XForwardedFor)
                && client.is_none()
                && let Forwarded::Client(ip) = parser.forwarded_for()
            {
                if !slot.assign(ip) {
                    return;
                }
                client = Some(ip);
            }
        }
        match progress {
            Ok(Progress::NeedMore) => {}
            Ok(Progress::Complete(request)) => break request,
            Err(error) => {
                if error.is_strike()
                    && let Some(client) = client
                    && !matches!(
                        timeout_at(deadline, inbox.send(Inbox::Strike(client))).await,
                        Ok(Ok(()))
                    )
                {
                    return;
                }
                if let Some(response) = error.response() {
                    let _ = timeout_at(deadline, stream.write_all(&response)).await;
                }
                let _ = timeout_at(deadline, stream.shutdown()).await;
                return;
            }
        }
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    let message = Inbox::Request {
        client,
        request,
        reply: reply_tx,
    };
    if !matches!(timeout_at(deadline, inbox.send(message)).await, Ok(Ok(()))) {
        return;
    }
    if let Ok(Ok(Reply::Respond(response))) = timeout_at(deadline, reply_rx).await {
        let _ = timeout_at(deadline, stream.write_all(&response)).await;
        let _ = timeout_at(deadline, stream.shutdown()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nethernet::proxy::PROXY_V2_SIGNATURE;
    use std::net::Ipv4Addr;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[derive(Debug, PartialEq, Eq)]
    enum Seen {
        Strike(IpAddr),
        Request(Option<IpAddr>),
    }

    fn ip(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(a, b, c, d))
    }

    fn proxy() -> IpAddr {
        ip(127, 0, 0, 1)
    }

    fn proxy_v2(source: Ipv4Addr, command: u8) -> Vec<u8> {
        let mut out = PROXY_V2_SIGNATURE.to_vec();
        out.extend_from_slice(&[0x20 | command, 0x11, 0, 12]);
        out.extend_from_slice(&source.octets());
        out.extend_from_slice(&[192, 0, 2, 1, 0x30, 0x39, 0x4A, 0xBC]);
        out
    }

    fn exchange(
        origin: Origin,
        input: Vec<u8>,
    ) -> Result<(Vec<Seen>, Vec<u8>), Box<dyn std::error::Error>> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async move {
            let (inbox_tx, mut inbox_rx) = mpsc::channel(16);
            let slots: SharedSlots = Arc::new(Mutex::new(Slots::new(SlotLimits {
                total: 8,
                per_address: 4,
                per_prefix48: 16,
            })));
            let owner = origin.proxy.is_none().then_some(origin.peer);
            let id = lock(&slots)
                .admit(owner, Instant::now())
                .ok_or("refused")?
                .id;
            let guard = SlotGuard {
                id,
                slots: Arc::clone(&slots),
            };
            let (mut client, server) = tokio::io::duplex(16 * 1024);
            client.write_all(&input).await?;
            client.shutdown().await?;
            let task = tokio::spawn(serve(
                server,
                origin,
                HttpLimits::default(),
                inbox_tx,
                guard,
            ));
            let mut seen = Vec::new();
            while let Some(message) = inbox_rx.recv().await {
                match message {
                    Inbox::Strike(ip) => seen.push(Seen::Strike(ip)),
                    Inbox::Request { client, reply, .. } => {
                        seen.push(Seen::Request(client));
                        let _ = reply.send(Reply::Respond(b"HTTP/1.1 200 OK\r\n\r\n".to_vec()));
                    }
                    _ => {}
                }
            }
            task.await?;
            let mut response = Vec::new();
            client.read_to_end(&mut response).await?;
            assert!(lock(&slots).release(id).is_none());
            Ok((seen, response))
        })
    }

    fn get(extra: &str) -> Vec<u8> {
        format!("GET /v1/join HTTP/1.1\r\nHost: x\r\n{extra}\r\n").into_bytes()
    }

    #[test]
    fn accept_errors_back_off_up_to_a_ceiling() {
        let mut backoff = Backoff::new();
        let delays: Vec<u64> = (0..6)
            .map(|_| u64::try_from(backoff.failed().as_millis()).unwrap_or(u64::MAX))
            .collect();
        assert_eq!(delays, [10, 20, 40, 80, 100, 100]);
        backoff.succeeded();
        assert_eq!(backoff.failed(), ACCEPT_BACKOFF_MIN);
    }

    #[test]
    #[ignore = "binds UDP and TCP sockets on every interface"]
    fn ipv6_sockets_are_dual_stack() -> TestResult {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            let any = SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 0));
            if std::net::UdpSocket::bind("[::1]:0").is_err() {
                return Ok(());
            }
            let sockets = Sockets::bind(any, any).await?;
            assert!(!socket2::SockRef::from(&sockets.udp).only_v6()?);
            assert!(!socket2::SockRef::from(&sockets.signaling).only_v6()?);
            let port = sockets.udp_address()?.port();
            let probe = std::net::UdpSocket::bind("127.0.0.1:0")?;
            probe.send_to(b"v4", ("127.0.0.1", port))?;
            let mut buf = [0u8; 8];
            let (len, from) = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                sockets.udp.recv_from(&mut buf),
            )
            .await??;
            assert_eq!(buf.get(..len), Some(&b"v4"[..]));
            assert_eq!(from.ip().to_canonical(), IpAddr::from([127, 0, 0, 1]));
            let tcp = sockets.signaling_address()?.port();
            assert!(std::net::TcpStream::connect(("127.0.0.1", tcp)).is_ok());
            Ok(())
        })
    }

    #[test]
    fn untrusted_peers_are_their_own_client_whatever_they_forward() -> TestResult {
        let peer = ip(203, 0, 113, 5);
        let origin = Origin { peer, proxy: None };
        let (seen, _) = exchange(origin, get("X-Forwarded-For: 198.51.100.1\r\n"))?;
        assert_eq!(seen, vec![Seen::Request(Some(peer))]);
        let mut forged = proxy_v2(Ipv4Addr::new(198, 51, 100, 1), 1);
        forged.extend_from_slice(&get(""));
        let (seen, _) = exchange(origin, forged)?;
        assert_eq!(seen, vec![Seen::Strike(peer)]);
        Ok(())
    }

    #[test]
    fn forwarded_for_from_a_trusted_proxy_names_the_client() -> TestResult {
        let origin = Origin {
            peer: proxy(),
            proxy: Some(ForwardingHeader::XForwardedFor),
        };
        let (seen, response) = exchange(
            origin,
            get("X-Forwarded-For: 10.0.0.1\r\nX-Forwarded-For: 10.0.0.2, 198.51.100.2\r\n"),
        )?;
        assert_eq!(seen, vec![Seen::Request(Some(ip(198, 51, 100, 2)))]);
        assert!(response.starts_with(b"HTTP/1.1 200"));

        let (seen, _) = exchange(origin, get(""))?;
        assert_eq!(seen, vec![Seen::Request(None)]);
        let (seen, _) = exchange(origin, get("X-Forwarded-For: unknown\r\n"))?;
        assert_eq!(seen, vec![Seen::Request(None)]);

        let empty_join = b"POST /v1/join/1 HTTP/1.1\r\nX-Forwarded-For: 198.51.100.3\r\nContent-Length: 0\r\n\r\n";
        let (seen, response) = exchange(origin, empty_join.to_vec())?;
        assert_eq!(seen, vec![Seen::Strike(ip(198, 51, 100, 3))]);
        assert!(response.starts_with(b"HTTP/1.1 400"));
        Ok(())
    }

    #[test]
    fn a_trusted_proxy_is_never_struck_for_its_clients() -> TestResult {
        let xff = Origin {
            peer: proxy(),
            proxy: Some(ForwardingHeader::XForwardedFor),
        };
        let (seen, _) = exchange(xff, b"GET /v1/join?x HTTP/1.1\r\n\r\n".to_vec())?;
        assert!(seen.is_empty());
        let (seen, _) = exchange(
            xff,
            b"GET /v1/join HTTP/1.1\r\nX-Forwarded-For: 198.51.100.9\r\nbad header\r\n\r\n"
                .to_vec(),
        )?;
        assert!(seen.is_empty());
        let mut v2_in_xff_mode = proxy_v2(Ipv4Addr::new(198, 51, 100, 1), 1);
        v2_in_xff_mode.extend_from_slice(&get(""));
        let (seen, _) = exchange(xff, v2_in_xff_mode)?;
        assert!(seen.is_empty());

        let v2 = Origin {
            peer: proxy(),
            proxy: Some(ForwardingHeader::ProxyV2),
        };
        let (seen, _) = exchange(v2, b"GET /v1/join?x HTTP/1.1\r\n\r\n".to_vec())?;
        assert!(seen.is_empty());
        let mut bad_version = proxy_v2(Ipv4Addr::new(198, 51, 100, 1), 1);
        if let Some(byte) = bad_version.get_mut(12) {
            *byte = 0x11;
        }
        bad_version.extend_from_slice(&get(""));
        let (seen, response) = exchange(v2, bad_version)?;
        assert!(seen.is_empty() && response.is_empty());
        Ok(())
    }

    #[test]
    fn proxy_v2_header_names_the_client() -> TestResult {
        let origin = Origin {
            peer: proxy(),
            proxy: Some(ForwardingHeader::ProxyV2),
        };
        let client = Ipv4Addr::new(198, 51, 100, 7);
        let mut bad = proxy_v2(client, 1);
        bad.extend_from_slice(b"GET /v1/join?x HTTP/1.1\r\n\r\n");
        let (seen, _) = exchange(origin, bad)?;
        assert_eq!(seen, vec![Seen::Strike(IpAddr::V4(client))]);

        let mut good = proxy_v2(client, 1);
        good.extend_from_slice(&get("X-Forwarded-For: 192.0.2.99\r\n"));
        let (seen, _) = exchange(origin, good)?;
        assert_eq!(seen, vec![Seen::Request(Some(IpAddr::V4(client)))]);

        let mut local = proxy_v2(client, 0);
        local.extend_from_slice(&get(""));
        let (seen, _) = exchange(origin, local)?;
        assert_eq!(seen, vec![Seen::Request(None)]);

        let (seen, _) = exchange(origin, get(""))?;
        assert_eq!(seen, vec![Seen::Request(None)]);
        Ok(())
    }
}
