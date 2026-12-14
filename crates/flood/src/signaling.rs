use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_net::nethernet::cert::DtlsIdentity;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

use crate::args::{Http, Options};
use crate::authority::{AnyError, Authority, Player, raw_identity, wrap_assertion};
use crate::http::{self, Reply};
use crate::util::{Rng, Tally};

pub const MAX_OPEN: usize = 512;
pub const REPLY_WAIT: Duration = Duration::from_secs(12);
pub const HOLD_LIMIT: Duration = Duration::from_secs(30);
const DRIP: Duration = Duration::from_millis(500);

fn offer(identity: &str, ufrag: &str, port: u16) -> String {
    format!(
        "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\n\
         a=identity:{identity}\r\n\
         m=application {port} UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 127.0.0.2\r\n\
         a=candidate:1 1 udp 2122260223 127.0.0.2 {port} typ host generation 0\r\n\
         a=ice-ufrag:{ufrag}\r\na=ice-pwd:floodpasswordfloodpassword0123\r\n\
         a=fingerprint:sha-256 {fp}\r\na=setup:actpass\r\na=mid:0\r\n\
         a=sctp-port:5000\r\na=max-message-size:262144\r\n",
        fp = ["AB"; 32].join(":"),
    )
}

fn bad_json(rng: &mut Rng) -> Vec<u8> {
    let depth = 2000;
    let samples: [Vec<u8>; 7] = [
        b"{\"assertion\":".to_vec(),
        "[".repeat(depth).into_bytes(),
        b"{\"a\":1,\"a\":2,\"a\":3}".to_vec(),
        format!("{{\"n\":1{}}}", "0".repeat(4000)).into_bytes(),
        b"{\"s\":\"\\ud800\\udfff\\u0000".to_vec(),
        rng.bytes(64),
        format!(
            "{{{}}}",
            (0..3000)
                .map(|i| format!("\"k{i}\":0"))
                .collect::<Vec<_>>()
                .join(",")
        )
        .into_bytes(),
    ];
    samples
        .get(rng.below(samples.len()))
        .cloned()
        .unwrap_or_default()
}

struct Payloads {
    join: Vec<u8>,
}

impl Payloads {
    fn new() -> Result<Self, AnyError> {
        let authority = Authority::new()?;
        let player = Player::new(4242)?;
        let dtls = DtlsIdentity::generate(Instant::now())?;
        let identity = authority.assertion(&player, &dtls)?;
        let offer = format!(
            "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\n\
             a=identity:{identity}\r\n\
             m=application 40000 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 127.0.0.2\r\n\
             a=candidate:1 1 udp 2122260223 127.0.0.2 40000 typ host generation 0\r\n\
             a=ice-ufrag:floodjoin\r\na=ice-pwd:floodpasswordfloodpassword0123\r\n\
             a=fingerprint:sha-256 {}\r\na=setup:actpass\r\na=mid:0\r\n\
             a=sctp-port:5000\r\na=max-message-size:262144\r\n",
            dtls.fingerprint().digest_text()
        );
        Ok(Self {
            join: http::post_join(&offer),
        })
    }
}

fn request(kind: Http, rng: &mut Rng, payloads: &Payloads) -> (&'static str, Vec<u8>) {
    match kind {
        Http::Headers => match rng.below(4) {
            0 => (
                "oversized request line",
                format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(10_000)).into_bytes(),
            ),
            1 => (
                "oversized header line",
                format!(
                    "GET /v1/join HTTP/1.1\r\nX-Pad: {}\r\n\r\n",
                    "b".repeat(8192)
                )
                .into_bytes(),
            ),
            2 => (
                "too many headers",
                format!(
                    "GET /v1/join HTTP/1.1\r\n{}\r\n",
                    (0..200)
                        .map(|i| format!("X-{i}: v\r\n"))
                        .collect::<String>()
                )
                .into_bytes(),
            ),
            _ => (
                "huge Content-Length",
                b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 999999999\r\n\r\nv=0".to_vec(),
            ),
        },
        Http::Json => {
            let body = bad_json(rng);
            match rng.below(3) {
                0 => (
                    "malformed JSON body",
                    http::post("/v1/join/1", "application/json", &body),
                ),
                1 => {
                    let escaped = String::from_utf8_lossy(&body).replace('"', "\\\"");
                    (
                        "malformed JSON in the assertion",
                        http::post_join(&offer(&wrap_assertion(&escaped), &rng.hex(8), 40000)),
                    )
                }
                _ => (
                    "malformed JSON identity",
                    http::post_join(&offer(&raw_identity(&body), &rng.hex(8), 40000)),
                ),
            }
        }
        Http::Join => ("valid POST /v1/join", payloads.join.clone()),
        Http::Connections | Http::Slowloris | Http::Mix => ("", Vec::new()),
    }
}

async fn hold(source: IpAddr, target: SocketAddr, drip: Option<Vec<u8>>, tally: Tally) {
    let started = Instant::now();
    let mut stream = match http::connect(source, target).await {
        Ok(s) => s,
        Err(e) => {
            tally.bump(format!("connect failed ({})", e.kind()));
            return;
        }
    };
    let label = if drip.is_some() {
        "slowloris"
    } else {
        "idle connection"
    };
    let ended = match drip {
        None => http::read_reply(&mut stream, HOLD_LIMIT).await,
        Some(bytes) => {
            let mut ended = Reply::Timeout;
            for b in bytes {
                if stream.write_all(&[b]).await.is_err() {
                    ended = Reply::Closed;
                    break;
                }
                if started.elapsed() > HOLD_LIMIT {
                    break;
                }
                let reply = http::read_reply(&mut stream, DRIP).await;
                if reply != Reply::Timeout {
                    ended = reply;
                    break;
                }
            }
            ended
        }
    };
    let held = started.elapsed();
    let bucket = match held.as_millis() {
        0..=99 => "under 0.1 s".to_string(),
        ms => format!("about {} s", ms.div_ceil(1000)),
    };
    match ended {
        Reply::Timeout => tally.bump(format!(
            "{label}: still open after {} s",
            HOLD_LIMIT.as_secs()
        )),
        other => tally.bump(format!("{label}: {} {bucket}", other.label())),
    }
}

async fn send(
    source: IpAddr,
    target: SocketAddr,
    label: &'static str,
    bytes: Vec<u8>,
    tally: Tally,
) {
    let reply = http::exchange(source, target, &bytes, REPLY_WAIT).await;
    tally.bump(format!("{label}: {}", reply.label()));
}

pub fn run(opts: &Options, mode: Http, tally: &Tally) -> Result<(), AnyError> {
    let payloads = Arc::new(Payloads::new()?);
    let rt = http::runtime()?;
    let target = opts.signaling();
    let opts = opts.clone();
    let tally = tally.clone();
    rt.block_on(async move {
        let open = Arc::new(Semaphore::new(MAX_OPEN));
        let mut rng = Rng::seeded(2);
        let kinds = [
            Http::Connections,
            Http::Slowloris,
            Http::Headers,
            Http::Json,
            Http::Join,
        ];
        let start = tokio::time::Instant::now();
        let interval = Duration::from_secs(1) / opts.rate;
        let mut n: u32 = 0;
        let mut tasks = Vec::new();
        while start.elapsed() < opts.duration {
            tokio::time::sleep_until(start + interval.saturating_mul(n)).await;
            let kind = match mode {
                Http::Mix => kinds
                    .get(n as usize % kinds.len())
                    .copied()
                    .unwrap_or(Http::Join),
                other => other,
            };
            let Ok(permit) = Arc::clone(&open).try_acquire_owned() else {
                tally.bump("skipped: the flood tool's own cap on open connections");
                n = n.saturating_add(1);
                continue;
            };
            let source = opts.source(n as usize);
            let t = tally.clone();
            let task = match kind {
                Http::Connections => tokio::spawn(async move {
                    hold(source, target, None, t).await;
                    drop(permit);
                }),
                Http::Slowloris => {
                    let bytes = format!(
                        "POST /v1/join/1 HTTP/1.1\r\nHost: flood\r\nX-Slow: {}\r\n",
                        "s".repeat(200)
                    )
                    .into_bytes();
                    tokio::spawn(async move {
                        hold(source, target, Some(bytes), t).await;
                        drop(permit);
                    })
                }
                other => {
                    let (label, bytes) = request(other, &mut rng, &payloads);
                    tokio::spawn(async move {
                        send(source, target, label, bytes, t).await;
                        drop(permit);
                    })
                }
            };
            tasks.push(task);
            tasks.retain(|t| !t.is_finished());
            n = n.saturating_add(1);
        }
        for task in tasks {
            let _ = tokio::time::timeout(HOLD_LIMIT, task).await;
        }
    });
    Ok(())
}
