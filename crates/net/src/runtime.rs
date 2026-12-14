use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lesslands_auth::Jwks;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::timeout_at;

use crate::nethernet::endpoint::{Endpoint, EndpointConfig, Reply};
use crate::nethernet::http::{
    FIRST_BYTE_TIMEOUT, HEADER_TIMEOUT, HttpLimits, Progress, REQUEST_TIMEOUT, Request,
    RequestParser,
};
use crate::nethernet::identity::ServerIdentity;
use crate::session::{NetCommand, NetEvent};
use crate::slots::{Admitted, SlotId, SlotLimits, Slots};

pub const DEFAULT_MAX_SIGNALING_CONNECTIONS: usize = 256;
pub const DEFAULT_MAX_SIGNALING_PER_ADDRESS: usize = 4;
pub const DEFAULT_MAX_SIGNALING_PER_PREFIX48: usize = 16;
pub const DEFAULT_INBOX: usize = 4096;
pub const RECEIVE_BUFFER: usize = 2048;
const READ_CHUNK: usize = 4096;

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
            udp: UdpSocket::bind(udp).await?,
            signaling: TcpListener::bind(signaling).await?,
        })
    }

    pub fn udp_address(&self) -> io::Result<SocketAddr> {
        self.udp.local_addr()
    }

    pub fn signaling_address(&self) -> io::Result<SocketAddr> {
        self.signaling.local_addr()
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
        client: IpAddr,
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
    let mut endpoint =
        Endpoint::new(config.endpoint, identity, Instant::now()).map_err(io::Error::other)?;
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
        let mut receiver_gone = false;
        while let Some(event) = endpoint.poll_event() {
            if events.send(event).await.is_err() {
                receiver_gone = true;
                break;
            }
        }
        if receiver_gone {
            break;
        }
        let deadline = tokio::time::Instant::from_std(endpoint.poll_timeout());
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
                let answer = endpoint.handle_request(client, request, now, unix_now());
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
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        lock(&self.slots).release(self.id);
    }
}

async fn accept_signaling(
    listener: TcpListener,
    limits: HttpLimits,
    slot_limits: SlotLimits,
    inbox: mpsc::Sender<Inbox>,
) {
    let slots: SharedSlots = Arc::new(Mutex::new(Slots::new(slot_limits)));
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            tokio::task::yield_now().await;
            continue;
        };
        let admitted = lock(&slots).admit(Some(peer.ip()), Instant::now());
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
        let task = tokio::spawn(serve(stream, peer.ip(), limits, inbox.clone(), guard));
        lock(&slots).set_handle(id, task.abort_handle());
    }
}

async fn serve(
    mut stream: TcpStream,
    client: IpAddr,
    limits: HttpLimits,
    inbox: mpsc::Sender<Inbox>,
    slot: SlotGuard,
) {
    let opened = tokio::time::Instant::now();
    let first_byte = opened + FIRST_BYTE_TIMEOUT;
    let headers = opened + HEADER_TIMEOUT;
    let deadline = opened + REQUEST_TIMEOUT;
    let mut parser = RequestParser::new(limits);
    let mut buf = [0u8; READ_CHUNK];
    let mut received = false;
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
        let progress = parser.feed(buf.get(..len).unwrap_or_default());
        if parser.headers_complete() {
            slot.headers_read();
        }
        match progress {
            Ok(Progress::NeedMore) => {}
            Ok(Progress::Complete(request)) => break request,
            Err(error) => {
                if error.is_strike()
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
