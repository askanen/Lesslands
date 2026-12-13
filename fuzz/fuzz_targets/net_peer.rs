#![no_main]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use lesslands_net::nethernet::cert::DtlsIdentity;
use lesslands_net::nethernet::peer::{Peer, PeerEvent, PeerLimits, PeerSetup};
use lesslands_net::nethernet::sdp::{IceCredentials, Offer, SdpLimits};
use libfuzzer_sys::fuzz_target;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::Fingerprint;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, IceCreds, Input, Output, Rtc, RtcConfig};

const CLIENT_UFRAG: &str = "fuzzclientufrag1";
const CLIENT_PWD: &str = "fuzzclientpasswordfuzzclientpwd0";
const SERVER_UFRAG: &str = "fuzzserverufrag1";
const SERVER_PWD: &str = "fuzzserverpasswordfuzzserverpwd0";

struct Fixture {
    server: DtlsIdentity,
    client: DtlsIdentity,
    offer: Offer,
}

fn server_address() -> SocketAddr {
    SocketAddr::from(([198, 51, 100, 1], 19132))
}

fn client_address() -> SocketAddr {
    SocketAddr::from(([203, 0, 113, 10], 50000))
}

fn fixture() -> Option<&'static Fixture> {
    static FIXTURE: OnceLock<Option<Fixture>> = OnceLock::new();
    FIXTURE
        .get_or_init(|| {
            let now = Instant::now();
            let server = DtlsIdentity::generate(now).ok()?;
            let client = DtlsIdentity::generate(now).ok()?;
            let c = client_address();
            let sdp = format!(
                "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\n\
                 m=application {port} UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 {ip}\r\n\
                 a=candidate:1 1 udp 2122260223 {ip} {port} typ host\r\n\
                 a=ice-ufrag:{CLIENT_UFRAG}\r\na=ice-pwd:{CLIENT_PWD}\r\n\
                 a=fingerprint:sha-256 {fp}\r\na=setup:actpass\r\na=mid:0\r\n\
                 a=sctp-port:5000\r\na=max-message-size:262144\r\n",
                ip = c.ip(),
                port = c.port(),
                fp = client.fingerprint().digest_text(),
            );
            let offer = Offer::parse(sdp.as_bytes(), &SdpLimits::default()).ok()?;
            Some(Fixture {
                server,
                client,
                offer,
            })
        })
        .as_ref()
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn chunk(&mut self) -> Option<&'a [u8]> {
        let len = usize::from(self.u16()? % 1600).min(self.0.len());
        let (chunk, rest) = self.0.split_at(len);
        self.0 = rest;
        Some(chunk)
    }
}

struct Client {
    rtc: Rtc,
    timeout: Instant,
    outbox: VecDeque<Vec<u8>>,
    channels: Vec<ChannelId>,
    alive: bool,
}

impl Client {
    fn new(fixture: &Fixture, now: Instant) -> Option<Self> {
        let mut rtc = RtcConfig::new()
            .set_local_ice_credentials(IceCreds {
                ufrag: CLIENT_UFRAG.into(),
                pass: CLIENT_PWD.into(),
            })
            .set_dtls_cert(fixture.client.certificate().clone())
            .build(now);
        rtc.add_local_candidate(Candidate::host(client_address(), "udp").ok()?);
        rtc.add_remote_candidate(Candidate::host(server_address(), "udp").ok()?);
        let mut api = rtc.direct_api();
        api.set_ice_controlling(true);
        api.set_remote_ice_credentials(IceCreds {
            ufrag: SERVER_UFRAG.into(),
            pass: SERVER_PWD.into(),
        });
        api.set_remote_fingerprint(Fingerprint {
            hash_func: "sha-256".into(),
            bytes: fixture.server.fingerprint().0.to_vec(),
        });
        api.start_dtls(false).ok()?;
        api.start_sctp(false).ok()?;
        let reliable = api.create_data_channel(ChannelConfig {
            label: "ReliableDataChannel".into(),
            ordered: true,
            reliability: Reliability::Reliable,
            negotiated: None,
            protocol: String::new(),
        });
        let unreliable = api.create_data_channel(ChannelConfig {
            label: "UnreliableDataChannel".into(),
            ordered: false,
            reliability: Reliability::MaxRetransmits { retransmits: 0 },
            negotiated: None,
            protocol: String::new(),
        });
        let mut client = Self {
            rtc,
            timeout: now,
            outbox: VecDeque::new(),
            channels: vec![reliable, unreliable],
            alive: true,
        };
        client.drain();
        Some(client)
    }

    fn drain(&mut self) {
        while self.alive {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.timeout = t;
                    return;
                }
                Ok(Output::Transmit(t)) => {
                    if self.outbox.len() < 256 {
                        self.outbox.push_back(t.contents.into());
                    }
                }
                Ok(Output::Event(_)) => {}
                Err(_) => self.alive = false,
            }
        }
    }

    fn receive(&mut self, datagram: &[u8], now: Instant) {
        if !self.alive {
            return;
        }
        let Ok(receive) = Receive::new(Protocol::Udp, server_address(), client_address(), datagram)
        else {
            return;
        };
        if self.rtc.handle_input(Input::Receive(now, receive)).is_err() {
            self.alive = false;
        }
        self.drain();
    }

    fn tick(&mut self, now: Instant) {
        if self.alive && now >= self.timeout {
            if self.rtc.handle_input(Input::Timeout(now)).is_err() {
                self.alive = false;
            }
            self.drain();
        }
    }

    fn write(&mut self, index: u8, binary: bool, data: &[u8]) {
        let Some(&id) = self.channels.get(usize::from(index) % self.channels.len()) else {
            return;
        };
        if let Some(mut channel) = self.rtc.channel(id) {
            let _ = channel.write(binary, data);
        }
        self.drain();
    }

    fn open_channel(&mut self, label: &[u8], flags: u8) {
        let label = String::from_utf8_lossy(label).into_owned();
        let reliability = match flags % 3 {
            0 => Reliability::Reliable,
            1 => Reliability::MaxRetransmits {
                retransmits: u16::from(flags >> 2),
            },
            _ => Reliability::MaxPacketLifetime {
                lifetime: u16::from(flags >> 2),
            },
        };
        let id = self.rtc.direct_api().create_data_channel(ChannelConfig {
            label,
            ordered: flags & 0x80 != 0,
            reliability,
            negotiated: None,
            protocol: String::new(),
        });
        if self.channels.len() < 8 {
            self.channels.push(id);
        }
        self.drain();
    }
}

fn deliver(peer: &mut Peer, client: &mut Client, now: Instant, budget: &mut usize) {
    while let Some(datagram) = peer.poll_transmit() {
        assert!(datagram.contents.len() <= 1500);
        assert_eq!(datagram.destination, client_address());
        if *budget > 0 {
            *budget -= 1;
            client.receive(&datagram.contents, now);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some(fixture) = fixture() else {
        return;
    };
    let start = Instant::now();
    let mut now = start;
    let ice = IceCredentials {
        ufrag: SERVER_UFRAG.into(),
        pwd: SERVER_PWD.into(),
    };
    let limits = PeerLimits::default();
    let Ok((mut peer, _)) = Peer::new(
        PeerSetup {
            offer: &fixture.offer,
            ice: &ice,
            certificate: fixture.server.certificate(),
            local: &[server_address()],
            limits,
        },
        now,
    ) else {
        panic!("peer setup failed");
    };
    let Some(mut client) = Client::new(fixture, now) else {
        return;
    };
    let mut input = Bytes(data);
    let mut budget = 4096usize;
    let mut opened = false;

    while let Some(op) = input.byte() {
        match op % 10 {
            0 => {
                if let Some(d) = client.outbox.pop_front() {
                    let _ = peer.handle_input(client_address(), &d, now);
                }
            }
            1 => {
                let (Some(at), Some(xor)) = (input.u16(), input.byte()) else {
                    break;
                };
                if let Some(mut d) = client.outbox.pop_front() {
                    if !d.is_empty() {
                        let i = usize::from(at) % d.len();
                        if let Some(b) = d.get_mut(i) {
                            *b ^= xor.max(1);
                        }
                        if at & 0x8000 != 0 {
                            d.truncate(i);
                        }
                    }
                    let _ = peer.handle_input(client_address(), &d, now);
                }
            }
            2 => {
                let Some(raw) = input.chunk() else {
                    break;
                };
                let _ = peer.handle_input(client_address(), raw, now);
            }
            3 => {
                let (Some(port), Some(raw)) = (input.u16(), input.chunk()) else {
                    break;
                };
                let source = SocketAddr::from(([203, 0, 113, (port >> 8) as u8], port));
                let _ = peer.handle_input(source, raw, now);
            }
            4 => {
                let Some(ms) = input.u16() else {
                    break;
                };
                now += Duration::from_millis(u64::from(ms));
                client.tick(now);
                peer.handle_timeout(now);
            }
            5 => deliver(&mut peer, &mut client, now, &mut budget),
            6 => {
                let Some(raw) = input.chunk() else {
                    break;
                };
                let _ = peer.send(raw, now);
            }
            7 => {
                let (Some(index), Some(raw)) = (input.byte(), input.chunk()) else {
                    break;
                };
                client.write(index, index & 0x80 != 0, raw);
            }
            8 => {
                let (Some(flags), Some(label)) = (input.byte(), input.chunk()) else {
                    break;
                };
                client.open_channel(label, flags);
            }
            _ => {
                let next = peer
                    .poll_timeout()
                    .map_or(client.timeout, |t| t.min(client.timeout));
                now = now.max(next);
                client.tick(now);
                peer.handle_timeout(now);
            }
        }
        while let Some(event) = peer.poll_event() {
            match event {
                PeerEvent::Open => {
                    assert!(!opened);
                    opened = true;
                }
                PeerEvent::Message(m) => assert!(m.len() <= limits.framing.max_message()),
                PeerEvent::Closed(_) => assert!(peer.is_closed()),
            }
        }
        assert!(peer.queued_bytes() <= limits.max_send_queue);
        if peer.is_closed() {
            assert!(peer.poll_timeout().is_none());
        }
        if now.duration_since(start) > Duration::from_secs(600) {
            break;
        }
    }
    peer.abort();
    assert!(peer.poll_transmit().is_none());
    assert!(peer.poll_event().is_none());
});
