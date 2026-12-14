#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use lesslands_auth::{AUDIENCE, ISSUER, Jwks};
use lesslands_net::nethernet::cert::DtlsIdentity;
use lesslands_net::nethernet::endpoint::{Endpoint, EndpointConfig, Reply};
use lesslands_net::nethernet::framing::{self, FramingLimits, Reassembler};
use lesslands_net::nethernet::http::{GameType, HttpLimits, Motd, Progress, RequestParser};
use lesslands_net::nethernet::identity::{IdentityKey, ServerIdentity, fingerprint_payload};
use lesslands_net::nethernet::sdp::{Offer, SdpLimits};
use lesslands_net::session::{DisconnectReason, NetCommand, NetEvent, SessionId};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use rsa::sha2::{Digest, Sha256, Sha384};
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::Fingerprint as RtcFingerprint;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceCreds, Input, Output, Rtc, RtcConfig};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const NOW_UNIX: u64 = 1_765_600_000;
const CLIENT_UFRAG: &str = "cLiEnTuFrAg1";
const CLIENT_PWD: &str = "clientpasswordclientpassword0123";
const PLAYER_XUID: u64 = 2_535_400_000_000_042;
const RSA_PRIMES: [&str; 2] = [
    "f4d11af82c17546fae83d4bafefbffe47f10f82818b290ea38ec2525c295edc3\
     43da80fea69399b3c1579b90a94d80d4409d58e66fdac6815cf46cbc8958d5d1\
     44a661bb0210e525df6780c30f70efcb04dadcaec4e8251647044863c50fb30a\
     24a3716036d11239caa1d2742dff16abfe64257841ec4d7d6f288ec97b31434b",
    "c296ec6edff6f0885e890becbeb6ed4976cc4ef4cb4bd5b01a14adc63e99da22\
     11512addf362ed1f628d206d667d7d7e9768a967abf7f9b5d4c7805d3f686cb7\
     a8c95ca06c69e00d0bc5cfecca541cff53e65db1509830c0c5787dee012cfde5\
     8d32da92ac99da2510b6c91334f04fa7158fb68682592ca92ecc01cae184541d",
];

const P384_SPKI_PREFIX: [u8; 23] = [
    0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b,
    0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
];

fn player_key(seed: u8) -> Result<SigningKey, p384::ecdsa::Error> {
    let mut secret = Sha384::new()
        .chain_update(b"lesslands-net-test-player")
        .chain_update([seed])
        .finalize();
    if let Some(first) = secret.first_mut() {
        *first = 0x01;
    }
    SigningKey::from_slice(&secret)
}

fn server_address() -> SocketAddr {
    SocketAddr::from(([198, 51, 100, 1], 19132))
}

fn client_address() -> SocketAddr {
    SocketAddr::from(([203, 0, 113, 10], 50000))
}

fn b64url(bytes: &[u8]) -> String {
    Base64UrlUnpadded::encode_string(bytes)
}

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|pair| std::str::from_utf8(pair).ok())
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

struct Authority {
    rsa: PrivateKey,
    jwks: Arc<Jwks>,
}

impl Authority {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let [p, q] = RSA_PRIMES;
        let rsa = PrivateKey::from_p_q(
            BoxedUint::from_be_slice(&hex(p), 1024)?,
            BoxedUint::from_be_slice(&hex(q), 1024)?,
            BoxedUint::from(65_537u64),
        )?;
        let public = rsa.as_public_key();
        let e: Vec<u8> = public
            .e()
            .to_be_bytes()
            .iter()
            .copied()
            .skip_while(|b| *b == 0)
            .collect();
        let json = format!(
            r#"{{"keys":[{{"kty":"RSA","kid":"K1","n":"{}","e":"{}"}}]}}"#,
            b64url(&public.n().to_be_bytes()),
            b64url(&e)
        );
        Ok(Self {
            rsa,
            jwks: Arc::new(Jwks::from_json(json.as_bytes())?),
        })
    }

    fn assertion(
        &self,
        player: &SigningKey,
        dtls: &DtlsIdentity,
    ) -> Result<String, Box<dyn std::error::Error>> {
        self.assertion_at(player, dtls, NOW_UNIX)
    }

    fn assertion_at(
        &self,
        player: &SigningKey,
        dtls: &DtlsIdentity,
        issued: u64,
    ) -> Result<String, Box<dyn std::error::Error>> {
        self.assertion_as(player, dtls, issued, PLAYER_XUID)
    }

    fn assertion_as(
        &self,
        player: &SigningKey,
        dtls: &DtlsIdentity,
        issued: u64,
        xuid: u64,
    ) -> Result<String, Box<dyn std::error::Error>> {
        self.assertion_signed(player, dtls, issued, xuid, "K1")
    }

    fn assertion_signed(
        &self,
        player: &SigningKey,
        dtls: &DtlsIdentity,
        issued: u64,
        xuid: u64,
        kid: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let point = player.verifying_key().to_sec1_point(false);
        let mut der = P384_SPKI_PREFIX.to_vec();
        der.extend_from_slice(point.as_bytes());
        let cpk = Base64::encode_string(&der);
        let claims = format!(
            r#"{{"iss":"{ISSUER}","aud":"{AUDIENCE}","exp":{},"nbf":{issued},"iat":{issued},"cpk":"{cpk}","xid":"{xuid}","xname":"Alex Test"}}"#,
            issued + 3600
        );
        let input = format!(
            "{}.{}",
            b64url(format!(r#"{{"alg":"RS256","kid":"{kid}"}}"#).as_bytes()),
            b64url(claims.as_bytes())
        );
        let token = format!(
            "{input}.{}",
            b64url(&self.rsa.pkcs1v15_sign::<Sha256>(input.as_bytes())?)
        );
        let header = b64url(br#"{"alg":"ES384"}"#);
        let payload = fingerprint_payload(&[dtls.fingerprint()]);
        let signing_input = format!("{header}.{}", b64url(payload.as_bytes()));
        let signature: Signature = player.sign(signing_input.as_bytes());
        let detached = format!("{header}..{}", b64url(&signature.to_bytes()));
        let inner = format!(r#"{{"fingerprints":"{detached}","token":"{token}"}}"#);
        let outer = format!(
            r#"{{"assertion":"{}","idp":{{"domain":"auth.example","protocol":"default"}}}}"#,
            inner.replace('"', "\\\"")
        );
        Ok(Base64::encode_string(outer.as_bytes()))
    }
}

fn offer_sdp(dtls: &DtlsIdentity, identity: &str) -> String {
    offer_from(client_address(), dtls, identity)
}

fn offer_from(c: SocketAddr, dtls: &DtlsIdentity, identity: &str) -> String {
    format!(
        "v=0\r\no=- 4611686018427387904 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
         a=group:BUNDLE 0\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS\r\n\
         a=identity:{identity}\r\n\
         m=application {port} UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 {ip}\r\n\
         a=candidate:1 1 udp 2122260223 {ip} {port} typ host generation 0 network-id 1\r\n\
         a=ice-ufrag:{CLIENT_UFRAG}\r\na=ice-pwd:{CLIENT_PWD}\r\na=ice-options:trickle\r\n\
         a=fingerprint:sha-256 {fp}\r\na=setup:actpass\r\na=mid:0\r\n\
         a=sctp-port:5000\r\na=max-message-size:262144\r\n",
        ip = c.ip(),
        port = c.port(),
        fp = dtls.fingerprint().digest_text(),
    )
}

fn post(offer: &str) -> Vec<u8> {
    format!(
        "POST /v1/join/1234567890 HTTP/1.1\r\nHost: play.example\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{offer}",
        offer.len()
    )
    .into_bytes()
}

fn parse_answer(raw: &[u8]) -> Result<Offer, Box<dyn std::error::Error>> {
    let (status, body) = split_response(raw).ok_or("bad response")?;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("a=setup:active\r\n"));
    assert!(body.contains("a=identity:"));
    Ok(Offer::parse(
        body.replace("a=setup:active", "a=setup:actpass").as_bytes(),
        &SdpLimits {
            allow_loopback: true,
            ..SdpLimits::default()
        },
    )?)
}

struct ClientRtc {
    rtc: Rtc,
    reliable: ChannelId,
    unreliable: ChannelId,
}

fn client_rtc(
    answer: &Offer,
    dtls: &DtlsIdentity,
    local: SocketAddr,
    now: Instant,
) -> Result<ClientRtc, Box<dyn std::error::Error>> {
    let remote = answer.candidates.first().ok_or("no candidate")?.address;
    let mut rtc = RtcConfig::new()
        .set_local_ice_credentials(IceCreds {
            ufrag: CLIENT_UFRAG.into(),
            pass: CLIENT_PWD.into(),
        })
        .set_dtls_cert(dtls.certificate().clone())
        .build(now);
    rtc.add_local_candidate(Candidate::host(local, "udp")?);
    rtc.add_remote_candidate(Candidate::host(remote, "udp")?);
    let mut api = rtc.direct_api();
    api.set_ice_controlling(true);
    api.set_remote_ice_credentials(IceCreds {
        ufrag: answer.ice_ufrag.clone(),
        pass: answer.ice_pwd.clone(),
    });
    api.set_remote_fingerprint(RtcFingerprint {
        hash_func: "sha-256".into(),
        bytes: answer.fingerprint.0.to_vec(),
    });
    api.start_dtls(false)?;
    api.start_sctp(false)?;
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
    Ok(ClientRtc {
        rtc,
        reliable,
        unreliable,
    })
}

fn split_response(raw: &[u8]) -> Option<(u16, String)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((status, body.to_string()))
}

fn endpoint_config() -> EndpointConfig {
    EndpointConfig::new(
        vec![server_address()],
        Motd {
            name: "Lesslands test".into(),
            protocol: 2259,
            version: "1.26.70".into(),
            level: "flat".into(),
            players: 0,
            max_players: 20,
            game_type: GameType::Survival,
        },
    )
}

struct Harness {
    now: Instant,
    endpoint: Endpoint,
    server_ufrag: String,
    client: Rtc,
    client_timeout: Instant,
    to_server: VecDeque<(SocketAddr, Vec<u8>)>,
    server_events: Vec<NetEvent>,
    reliable: ChannelId,
    unreliable: ChannelId,
    opened: Vec<ChannelId>,
    reassembler: Reassembler,
    received: Vec<Vec<u8>>,
    client_closed: bool,
}

impl Harness {
    fn join_with(config: EndpointConfig) -> Result<Self, Box<dyn std::error::Error>> {
        let now = Instant::now();
        let authority = Authority::new()?;
        let server = ServerIdentity::new(IdentityKey::generate()?, "self")?;
        let mut endpoint = Endpoint::new(config, server, now)?;
        endpoint.set_jwks(Some(Arc::clone(&authority.jwks)));

        let client_dtls = DtlsIdentity::generate(now)?;
        let player = player_key(1)?;
        let identity = authority.assertion(&player, &client_dtls)?;
        let offer = offer_sdp(&client_dtls, &identity);

        let mut parser = RequestParser::new(HttpLimits::default());
        let Progress::Complete(request) = parser.feed(&post(&offer))? else {
            return Err("request not complete".into());
        };
        let Reply::Respond(raw) =
            endpoint.handle_request(client_address().ip(), request, now, NOW_UNIX)
        else {
            return Err("silent reply".into());
        };
        let answer = parse_answer(&raw)?;
        assert_eq!(answer.fingerprint, endpoint.dtls_fingerprint());
        assert_eq!(
            answer.candidates.first().map(|c| c.address),
            Some(server_address())
        );
        let ClientRtc {
            rtc: client,
            reliable,
            unreliable,
        } = client_rtc(&answer, &client_dtls, client_address(), now)?;

        let mut harness = Self {
            now,
            endpoint,
            server_ufrag: answer.ice_ufrag.clone(),
            client,
            client_timeout: now,
            to_server: VecDeque::new(),
            server_events: Vec::new(),
            reliable,
            unreliable,
            opened: Vec::new(),
            reassembler: Reassembler::new(FramingLimits::default()),
            received: Vec::new(),
            client_closed: false,
        };
        harness.drain_client()?;
        harness.collect_server()?;
        Ok(harness)
    }

    fn drain_client(&mut self) -> TestResult {
        loop {
            match self.client.poll_output()? {
                Output::Timeout(t) => {
                    self.client_timeout = t;
                    return Ok(());
                }
                Output::Transmit(t) => {
                    assert_eq!(t.destination, server_address());
                    self.to_server.push_back((t.source, t.contents.into()));
                }
                Output::Event(Event::ChannelOpen(id, _)) => self.opened.push(id),
                Output::Event(Event::ChannelData(data)) => {
                    assert_eq!(data.id, self.reliable);
                    if let Some(message) = self.reassembler.push(&data.data)? {
                        self.received.push(message.into_owned());
                    }
                }
                Output::Event(Event::Closed) => self.client_closed = true,
                Output::Event(_) => {}
            }
        }
    }

    fn collect_server(&mut self) -> TestResult {
        let mut datagrams = Vec::new();
        while let Some(d) = self.endpoint.poll_transmit() {
            datagrams.push(d);
        }
        while let Some(event) = self.endpoint.poll_event() {
            self.server_events.push(event);
        }
        for d in datagrams {
            assert_eq!(d.destination, client_address());
            let receive = Receive::new(
                Protocol::Udp,
                server_address(),
                client_address(),
                &d.contents,
            )?;
            self.client
                .handle_input(Input::Receive(self.now, receive))?;
            self.drain_client()?;
        }
        Ok(())
    }

    fn step(&mut self) -> TestResult {
        let moved = !self.to_server.is_empty();
        while let Some((source, data)) = self.to_server.pop_front() {
            self.endpoint.handle_datagram(source, &data, self.now);
        }
        self.collect_server()?;
        if !moved && self.to_server.is_empty() {
            let next = self
                .client_timeout
                .min(self.endpoint.poll_timeout())
                .max(self.now + Duration::from_millis(1));
            self.now = next;
            self.client.handle_input(Input::Timeout(self.now))?;
            self.drain_client()?;
            self.endpoint.handle_timeout(self.now);
            self.collect_server()?;
        }
        Ok(())
    }

    fn run_until(&mut self, mut done: impl FnMut(&Self) -> bool, limit: usize) -> TestResult {
        for _ in 0..limit {
            if done(self) {
                return Ok(());
            }
            self.step()?;
        }
        Err("condition not reached".into())
    }

    fn connected(&self) -> Option<SessionId> {
        self.server_events.iter().find_map(|e| match e {
            NetEvent::Connected { session, .. } => Some(*session),
            _ => None,
        })
    }

    fn server_messages(&self) -> Vec<&[u8]> {
        self.server_events
            .iter()
            .filter_map(|e| match e {
                NetEvent::Message { message, .. } => Some(message.as_slice()),
                _ => None,
            })
            .collect()
    }

    fn disconnected(&self) -> Option<DisconnectReason> {
        self.server_events.iter().find_map(|e| match e {
            NetEvent::Disconnected { reason, .. } => Some(*reason),
            _ => None,
        })
    }

    fn client_send(&mut self, channel: ChannelId, message: &[u8]) -> TestResult {
        let limits = FramingLimits::new(65_536, 4 * 1024 * 1024)?;
        for fragment in framing::fragments(message, &limits)? {
            let frame = fragment.to_frame();
            let mut written = false;
            for _ in 0..2000 {
                let mut ch = self.client.channel(channel).ok_or("client channel")?;
                written = ch.write(true, &frame)?;
                self.drain_client()?;
                if written {
                    break;
                }
                self.step()?;
            }
            if !written {
                return Err("client channel stayed full".into());
            }
        }
        Ok(())
    }

    fn connect() -> Result<(Self, SessionId), Box<dyn std::error::Error>> {
        Self::connect_with(endpoint_config())
    }

    fn connect_with(
        config: EndpointConfig,
    ) -> Result<(Self, SessionId), Box<dyn std::error::Error>> {
        let mut h = Self::join_with(config)?;
        h.run_until(|h| h.connected().is_some() && h.opened.len() == 2, 2000)?;
        let session = h.connected().ok_or("not connected")?;
        Ok((h, session))
    }
}

fn strict_strikes() -> EndpointConfig {
    let mut config = endpoint_config();
    config.strikes.threshold = 1;
    config
}

fn stun_request(username: &str, transaction: u8) -> Vec<u8> {
    let name = username.as_bytes();
    let mut body = 0x0006u16.to_be_bytes().to_vec();
    body.extend_from_slice(&u16::try_from(name.len()).unwrap_or(0).to_be_bytes());
    body.extend_from_slice(name);
    while !body.len().is_multiple_of(4) {
        body.push(0);
    }
    let mut out = 0x0001u16.to_be_bytes().to_vec();
    out.extend_from_slice(&u16::try_from(body.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(&[0x21, 0x12, 0xA4, 0x42]);
    out.extend_from_slice(&[transaction; 12]);
    out.extend_from_slice(&body);
    out
}

#[test]
fn client_and_server_exchange_game_messages() -> TestResult {
    let (mut h, session) = Harness::connect()?;
    match h.server_events.first() {
        Some(NetEvent::Connected {
            address, identity, ..
        }) => {
            assert_eq!(*address, client_address());
            assert_eq!(identity.xuid, 2_535_400_000_000_042);
            assert_eq!(identity.name, "Alex Test");
        }
        other => return Err(format!("unexpected first event {other:?}").into()),
    }
    assert_eq!(h.endpoint.connected(), 1);

    h.client_send(h.reliable, b"\xc1\x01request network settings")?;
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    h.client_send(h.reliable, &big)?;
    h.client_send(h.unreliable, b"move")?;
    h.run_until(|h| h.server_messages().len() == 3, 2000)?;
    let messages = h.server_messages();
    assert_eq!(
        messages.first().copied(),
        Some(&b"\xc1\x01request network settings"[..])
    );
    assert!(messages.contains(&big.as_slice()));
    assert!(messages.contains(&&b"move"[..]));

    let reply: Vec<u8> = (0..200_000u32).map(|i| (i % 241) as u8).collect();
    h.endpoint.handle_command(
        NetCommand::Send {
            session,
            message: b"start game".to_vec(),
        },
        h.now,
    );
    h.endpoint.handle_command(
        NetCommand::Send {
            session,
            message: reply.clone(),
        },
        h.now,
    );
    h.collect_server()?;
    h.run_until(|h| h.received.len() == 2, 2000)?;
    assert_eq!(
        h.received.first().map(Vec::as_slice),
        Some(&b"start game"[..])
    );
    assert_eq!(h.received.get(1), Some(&reply));

    h.endpoint.handle_command(
        NetCommand::Disconnect {
            session,
            farewell: Some(b"bye".to_vec()),
        },
        h.now,
    );
    h.collect_server()?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::Requested));
    assert_eq!(h.endpoint.connected(), 0);
    h.run_until(
        |h| h.received.len() == 3 && h.endpoint.sessions() == 0,
        2000,
    )?;
    assert_eq!(h.received.get(2).map(Vec::as_slice), Some(&b"bye"[..]));
    let disconnects = h
        .server_events
        .iter()
        .filter(|e| matches!(e, NetEvent::Disconnected { .. }))
        .count();
    assert_eq!(disconnects, 1);
    Ok(())
}

#[test]
fn unexpected_data_channel_ends_the_session() -> TestResult {
    let (mut h, _) = Harness::connect()?;
    h.client.direct_api().create_data_channel(ChannelConfig {
        label: "Evil".into(),
        ..ChannelConfig::default()
    });
    h.drain_client()?;
    h.run_until(|h| h.disconnected().is_some(), 2000)?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::ProtocolError));
    assert_eq!(h.endpoint.sessions(), 0);
    Ok(())
}

#[test]
fn bad_framing_ends_the_session() -> TestResult {
    let (mut h, _) = Harness::connect()?;
    let mut ch = h.client.channel(h.unreliable).ok_or("channel")?;
    assert!(ch.write(true, &[3, 1, 2, 3])?);
    h.drain_client()?;
    h.run_until(|h| h.disconnected().is_some(), 2000)?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::ProtocolError));
    Ok(())
}

#[test]
fn silence_sends_nothing_more() -> TestResult {
    let (mut h, session) = Harness::connect()?;
    h.endpoint
        .handle_command(NetCommand::Silence { session }, h.now);
    assert!(h.endpoint.poll_transmit().is_none());
    h.collect_server()?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::Silenced));
    assert_eq!(h.endpoint.sessions(), 0);
    h.client_send(h.reliable, b"late")?;
    while let Some((source, data)) = h.to_server.pop_front() {
        h.endpoint.handle_datagram(source, &data, h.now);
    }
    assert!(h.endpoint.poll_transmit().is_none());
    assert!(h.endpoint.poll_event().is_none());
    Ok(())
}

#[test]
fn strike_command_blocks_the_proven_address() -> TestResult {
    let (mut h, session) = Harness::connect()?;
    for _ in 1..16 {
        h.endpoint
            .handle_command(NetCommand::Strike { session }, h.now);
    }
    assert!(!h.endpoint.is_blocked(client_address().ip(), h.now));
    assert_eq!(h.endpoint.sessions(), 1);
    h.endpoint
        .handle_command(NetCommand::Strike { session }, h.now);
    assert!(h.endpoint.is_blocked(client_address().ip(), h.now));
    h.collect_server()?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::Blocked));
    assert_eq!(h.endpoint.sessions(), 0);
    h.endpoint
        .handle_command(NetCommand::Strike { session }, h.now);
    Ok(())
}

#[test]
fn join_refusals() -> TestResult {
    let now = Instant::now();
    let authority = Authority::new()?;
    let server = ServerIdentity::new(IdentityKey::generate()?, "self")?;
    let mut endpoint = Endpoint::new(endpoint_config(), server, now)?;
    let client_dtls = DtlsIdentity::generate(now)?;
    let player = player_key(1)?;
    let identity = authority.assertion(&player, &client_dtls)?;
    let ip: IpAddr = [203, 0, 113, 77].into();
    let status = |endpoint: &mut Endpoint, raw: &[u8], at: Instant| -> Option<u16> {
        let mut parser = RequestParser::new(HttpLimits::default());
        let Ok(Progress::Complete(request)) = parser.feed(raw) else {
            return None;
        };
        match endpoint.handle_request(ip, request, at, NOW_UNIX) {
            Reply::Respond(raw) => split_response(&raw).map(|(s, _)| s),
            Reply::Silent => Some(0),
        }
    };

    let get = b"GET /v1/join HTTP/1.1\r\nHost: x\r\n\r\n";
    assert_eq!(status(&mut endpoint, get, now), Some(200));
    let good = post(&offer_sdp(&client_dtls, &identity));
    assert_eq!(status(&mut endpoint, &good, now), Some(503));

    endpoint.set_jwks(Some(Arc::clone(&authority.jwks)));
    let later = now + Duration::from_secs(10);
    let other_dtls = DtlsIdentity::generate(now)?;
    let wrong_fingerprint = post(&offer_sdp(&other_dtls, &identity));
    assert_eq!(status(&mut endpoint, &wrong_fingerprint, later), Some(403));
    let garbage = post("v=0\r\nm=audio 9 RTP/AVP 0\r\n");
    assert_eq!(
        status(&mut endpoint, &garbage, later + Duration::from_secs(1)),
        Some(400)
    );
    assert_eq!(
        status(&mut endpoint, &good, later + Duration::from_secs(2)),
        Some(200)
    );
    assert_eq!(
        status(&mut endpoint, &good, later + Duration::from_secs(3)),
        Some(200)
    );
    assert_eq!(
        status(&mut endpoint, &good, later + Duration::from_secs(4)),
        Some(429)
    );
    assert_eq!(endpoint.sessions(), 2);
    endpoint.handle_timeout(later + Duration::from_secs(30));
    assert_eq!(endpoint.sessions(), 0);
    assert!(endpoint.poll_event().is_none());
    Ok(())
}

#[test]
fn unroutable_datagrams_never_strike() -> TestResult {
    let (mut h, session) = Harness::connect_with(strict_strikes())?;
    let victim = client_address().ip();
    let routed_to_peer = stun_request(&format!("{}:{CLIENT_UFRAG}", h.server_ufrag), 7);
    let unknown_peer = stun_request("nobody:client", 8);
    let garbage: [&[u8]; 6] = [
        &[0xFF],
        &[0x80, 0x60, 0, 1],
        &[23, 0xFE, 0xFD, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0],
        &[],
        &[0x42; 1600],
        &unknown_peer,
    ];
    for port in 1..=1000u16 {
        let source = SocketAddr::new(victim, port);
        for datagram in garbage {
            h.endpoint.handle_datagram(source, datagram, h.now);
        }
        h.endpoint.handle_datagram(source, &routed_to_peer, h.now);
    }
    assert!(!h.endpoint.is_blocked(victim, h.now));
    h.collect_server()?;
    assert_eq!(h.disconnected(), None);
    assert_eq!(h.endpoint.sessions(), 1);
    h.client_send(h.reliable, b"still here")?;
    h.run_until(|h| h.server_messages().contains(&&b"still here"[..]), 2000)?;
    h.endpoint.handle_command(
        NetCommand::Send {
            session,
            message: b"pong".to_vec(),
        },
        h.now,
    );
    h.collect_server()?;
    h.run_until(|h| !h.received.is_empty(), 2000)?;
    Ok(())
}

#[test]
fn authenticated_violations_strike_the_proven_address() -> TestResult {
    let (mut h, _) = Harness::connect_with(strict_strikes())?;
    let mut ch = h.client.channel(h.unreliable).ok_or("channel")?;
    assert!(ch.write(true, &[3, 1, 2, 3])?);
    h.drain_client()?;
    h.run_until(|h| h.disconnected().is_some(), 2000)?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::ProtocolError));
    assert!(h.endpoint.is_blocked(client_address().ip(), h.now));
    Ok(())
}

#[test]
fn silence_does_not_strike() -> TestResult {
    let (mut h, session) = Harness::connect_with(strict_strikes())?;
    h.endpoint
        .handle_command(NetCommand::Silence { session }, h.now);
    h.collect_server()?;
    assert_eq!(h.disconnected(), Some(DisconnectReason::Silenced));
    assert!(!h.endpoint.is_blocked(client_address().ip(), h.now));
    Ok(())
}

#[test]
fn strike_after_the_session_ended_still_counts() -> TestResult {
    let (mut h, session) = Harness::connect_with(strict_strikes())?;
    h.endpoint.handle_command(
        NetCommand::Disconnect {
            session,
            farewell: None,
        },
        h.now,
    );
    h.run_until(|h| h.endpoint.sessions() == 0, 2000)?;
    assert!(!h.endpoint.is_blocked(client_address().ip(), h.now));
    h.endpoint
        .handle_command(NetCommand::Strike { session }, h.now);
    assert!(h.endpoint.is_blocked(client_address().ip(), h.now));
    Ok(())
}

#[test]
#[ignore = "binds UDP and TCP sockets on 127.0.0.1"]
fn runtime_over_local_sockets() -> TestResult {
    use std::io::{ErrorKind, Read, Write};
    use std::time::{SystemTime, UNIX_EPOCH};

    use lesslands_net::runtime::{self, Channels, RuntimeConfig, Sockets};
    use tokio::sync::{mpsc, watch};

    let authority = Authority::new()?;
    let (address_tx, address_rx) = std::sync::mpsc::channel();
    let (command_tx, command_rx) = mpsc::channel(64);
    let (event_tx, mut event_rx) = mpsc::channel(64);
    let (_jwks_tx, jwks_rx) = watch::channel(Some(Arc::clone(&authority.jwks)));
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async move {
            let loopback = SocketAddr::from(([127, 0, 0, 1], 0));
            let sockets = Sockets::bind(loopback, loopback).await?;
            let udp = sockets.udp_address()?;
            let _ = address_tx.send((udp, sockets.signaling_address()?));
            let mut config = endpoint_config();
            config.advertised = vec![udp];
            config.sdp.allow_loopback = true;
            let key = IdentityKey::generate().map_err(std::io::Error::other)?;
            let identity = ServerIdentity::new(key, "self").map_err(std::io::Error::other)?;
            let channels = Channels {
                commands: command_rx,
                events: event_tx,
                jwks: jwks_rx,
            };
            runtime::run(RuntimeConfig::new(config), sockets, identity, channels).await
        })
    });
    let (udp, signaling) = address_rx.recv_timeout(Duration::from_secs(10))?;

    let socket = std::net::UdpSocket::bind("127.0.0.1:0")?;
    let local = socket.local_addr()?;
    let client_dtls = DtlsIdentity::generate(Instant::now())?;
    let unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let identity = authority.assertion_at(&player_key(2)?, &client_dtls, unix)?;
    let mut http = std::net::TcpStream::connect(signaling)?;
    http.write_all(&post(&offer_from(local, &client_dtls, &identity)))?;
    let mut raw = Vec::new();
    http.read_to_end(&mut raw)?;
    let answer = parse_answer(&raw)?;
    assert_eq!(answer.candidates.first().map(|c| c.address), Some(udp));

    let ClientRtc {
        mut rtc,
        reliable,
        unreliable,
    } = client_rtc(&answer, &client_dtls, local, Instant::now())?;
    let limits = FramingLimits::new(65_536, 4 * 1024 * 1024)?;
    let mut reassembler = Reassembler::new(FramingLimits::default());
    let mut opened = 0;
    let mut session = None;
    let mut server_got = false;
    let mut client_got = false;
    let mut sent = false;
    let mut buf = vec![0u8; 2048];
    let deadline = Instant::now() + Duration::from_secs(20);
    while !(server_got && client_got) {
        if Instant::now() > deadline {
            return Err("runtime exchange timed out".into());
        }
        let timeout = loop {
            match rtc.poll_output()? {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => {
                    socket.send_to(&t.contents, t.destination)?;
                }
                Output::Event(Event::ChannelOpen(..)) => opened += 1,
                Output::Event(Event::ChannelData(data)) => {
                    if let Some(message) = reassembler.push(&data.data)? {
                        assert_eq!(&*message, b"pong");
                        client_got = true;
                    }
                }
                Output::Event(_) => {}
            }
        };
        while let Ok(event) = event_rx.try_recv() {
            match event {
                NetEvent::Connected { session: id, .. } => {
                    session = Some(id);
                    command_tx.blocking_send(NetCommand::Send {
                        session: id,
                        message: b"pong".to_vec(),
                    })?;
                }
                NetEvent::Message { message, .. } => {
                    assert_eq!(message, b"ping");
                    server_got = true;
                }
                NetEvent::Disconnected { reason, .. } => {
                    return Err(format!("disconnected: {reason}").into());
                }
            }
        }
        if opened == 2 && session.is_some() && !sent {
            sent = true;
            for fragment in framing::fragments(b"ping", &limits)? {
                let mut channel = rtc.channel(reliable).ok_or("channel")?;
                assert!(channel.write(true, &fragment.to_frame())?);
            }
            assert!(rtc.channel(unreliable).is_some());
            continue;
        }
        let wait = timeout
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(1), Duration::from_millis(50));
        socket.set_read_timeout(Some(wait))?;
        match socket.recv_from(&mut buf) {
            Ok((len, from)) => {
                let data = buf.get(..len).ok_or("length")?;
                let receive = Receive::new(Protocol::Udp, from, local, data)?;
                rtc.handle_input(Input::Receive(Instant::now(), receive))?;
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                rtc.handle_input(Input::Timeout(Instant::now()))?;
            }
            Err(e) => return Err(e.into()),
        }
    }

    drop(command_tx);
    server.join().map_err(|_| "server thread panicked")??;
    let mut shutdown = false;
    while let Ok(event) = event_rx.try_recv() {
        shutdown |= matches!(
            event,
            NetEvent::Disconnected {
                reason: DisconnectReason::Shutdown,
                ..
            }
        );
    }
    assert!(shutdown);
    Ok(())
}

struct TestClient {
    rtc: Rtc,
    reliable: ChannelId,
    address: SocketAddr,
    timeout: Instant,
    opened: usize,
}

struct Network {
    now: Instant,
    authority: Authority,
    endpoint: Endpoint,
    clients: Vec<TestClient>,
    to_server: VecDeque<(SocketAddr, Vec<u8>)>,
    events: Vec<NetEvent>,
    hold_events: bool,
    mute_server: bool,
}

impl Network {
    fn new(config: EndpointConfig) -> Result<Self, Box<dyn std::error::Error>> {
        let now = Instant::now();
        let authority = Authority::new()?;
        let server = ServerIdentity::new(IdentityKey::generate()?, "self")?;
        let mut endpoint = Endpoint::new(config, server, now)?;
        endpoint.set_jwks(Some(Arc::clone(&authority.jwks)));
        Ok(Self {
            now,
            authority,
            endpoint,
            clients: Vec::new(),
            to_server: VecDeque::new(),
            events: Vec::new(),
            hold_events: false,
            mute_server: false,
        })
    }

    fn offer(
        &self,
        udp: SocketAddr,
        player: u8,
        xuid: u64,
    ) -> Result<(Vec<u8>, DtlsIdentity), Box<dyn std::error::Error>> {
        let dtls = DtlsIdentity::generate(self.now)?;
        let identity = self
            .authority
            .assertion_as(&player_key(player)?, &dtls, NOW_UNIX, xuid)?;
        Ok((post(&offer_from(udp, &dtls, &identity)), dtls))
    }

    fn request(
        &mut self,
        signaling: IpAddr,
        raw: &[u8],
    ) -> Result<u16, Box<dyn std::error::Error>> {
        let mut parser = RequestParser::new(HttpLimits::default());
        let Progress::Complete(request) = parser.feed(raw)? else {
            return Err("request not complete".into());
        };
        Ok(
            match self
                .endpoint
                .handle_request(signaling, request, self.now, NOW_UNIX)
            {
                Reply::Respond(raw) => split_response(&raw).map_or(1, |(s, _)| s),
                Reply::Silent => 0,
            },
        )
    }

    fn join(
        &mut self,
        signaling: IpAddr,
        udp: SocketAddr,
        player: u8,
        xuid: u64,
    ) -> Result<usize, Box<dyn std::error::Error>> {
        let (raw, dtls) = self.offer(udp, player, xuid)?;
        let mut parser = RequestParser::new(HttpLimits::default());
        let Progress::Complete(request) = parser.feed(&raw)? else {
            return Err("request not complete".into());
        };
        let Reply::Respond(answer) = self
            .endpoint
            .handle_request(signaling, request, self.now, NOW_UNIX)
        else {
            return Err("silent reply".into());
        };
        let answer = parse_answer(&answer)?;
        let ClientRtc { rtc, reliable, .. } = client_rtc(&answer, &dtls, udp, self.now)?;
        self.clients.push(TestClient {
            rtc,
            reliable,
            address: udp,
            timeout: self.now,
            opened: 0,
        });
        let index = self.clients.len() - 1;
        self.drain(index)?;
        Ok(index)
    }

    fn drain(&mut self, index: usize) -> TestResult {
        let client = self.clients.get_mut(index).ok_or("client")?;
        loop {
            match client.rtc.poll_output()? {
                Output::Timeout(t) => {
                    client.timeout = t;
                    return Ok(());
                }
                Output::Transmit(t) => self
                    .to_server
                    .push_back((client.address, t.contents.into())),
                Output::Event(Event::ChannelOpen(..)) => client.opened += 1,
                Output::Event(_) => {}
            }
        }
    }

    fn step(&mut self) -> TestResult {
        let moved = !self.to_server.is_empty();
        while let Some((source, data)) = self.to_server.pop_front() {
            self.endpoint.handle_datagram(source, &data, self.now);
        }
        self.deliver()?;
        if !moved && self.to_server.is_empty() {
            let mut next = self.endpoint.poll_timeout();
            for c in &self.clients {
                next = next.min(c.timeout);
            }
            self.now = next.max(self.now + Duration::from_millis(1));
            for index in 0..self.clients.len() {
                let now = self.now;
                if let Some(c) = self.clients.get_mut(index) {
                    c.rtc.handle_input(Input::Timeout(now))?;
                }
                self.drain(index)?;
            }
            self.endpoint.handle_timeout(self.now);
            self.deliver()?;
        }
        Ok(())
    }

    fn deliver(&mut self) -> TestResult {
        let mut datagrams = Vec::new();
        while let Some(d) = self.endpoint.poll_transmit() {
            datagrams.push(d);
        }
        while !self.hold_events
            && let Some(event) = self.endpoint.poll_event()
        {
            self.events.push(event);
        }
        if self.mute_server {
            return Ok(());
        }
        for d in datagrams {
            let Some(index) = self.clients.iter().position(|c| c.address == d.destination) else {
                continue;
            };
            let now = self.now;
            if let Some(c) = self.clients.get_mut(index) {
                let receive =
                    Receive::new(Protocol::Udp, server_address(), c.address, &d.contents)?;
                c.rtc.handle_input(Input::Receive(now, receive))?;
            }
            self.drain(index)?;
        }
        Ok(())
    }

    fn run_until(&mut self, mut done: impl FnMut(&Self) -> bool, limit: usize) -> TestResult {
        for _ in 0..limit {
            if done(self) {
                return Ok(());
            }
            self.step()?;
        }
        Err("condition not reached".into())
    }

    fn client_sends(&mut self, index: usize, message: &[u8]) -> TestResult {
        let limits = FramingLimits::new(65_536, 4 * 1024 * 1024)?;
        let client = self.clients.get_mut(index).ok_or("client")?;
        for fragment in framing::fragments(message, &limits)? {
            let mut channel = client.rtc.channel(client.reliable).ok_or("channel")?;
            if !channel.write(true, &fragment.to_frame())? {
                return Err("client send buffer full".into());
            }
        }
        self.drain(index)
    }

    fn session_of(&self, index: usize) -> Option<SessionId> {
        let address = self.clients.get(index)?.address;
        self.events.iter().find_map(|e| match e {
            NetEvent::Connected {
                session,
                address: a,
                ..
            } if *a == address => Some(*session),
            _ => None,
        })
    }

    fn ended(&self, session: SessionId) -> Option<DisconnectReason> {
        self.events.iter().find_map(|e| match e {
            NetEvent::Disconnected { session: s, reason } if *s == session => Some(*reason),
            _ => None,
        })
    }

    fn connect(
        &mut self,
        signaling: IpAddr,
        udp: SocketAddr,
        player: u8,
        xuid: u64,
    ) -> Result<SessionId, Box<dyn std::error::Error>> {
        let index = self.join(signaling, udp, player, xuid)?;
        self.run_until(
            |n| {
                n.session_of(index).is_some() && n.clients.get(index).is_some_and(|c| c.opened == 2)
            },
            4000,
        )?;
        self.session_of(index).ok_or_else(|| "not connected".into())
    }
}

#[test]
fn strikes_for_one_session_spare_another_with_the_same_signaling_address() -> TestResult {
    let mut net = Network::new(endpoint_config())?;
    let shared: IpAddr = [127, 0, 0, 1].into();
    let a = net.connect(shared, SocketAddr::from(([203, 0, 113, 10], 50000)), 1, 1)?;
    let b = net.connect(shared, SocketAddr::from(([203, 0, 113, 11], 50000)), 2, 2)?;
    for _ in 0..20 {
        net.endpoint
            .handle_command(NetCommand::Strike { session: a }, net.now);
    }
    net.deliver()?;
    assert_eq!(net.ended(a), Some(DisconnectReason::Blocked));
    assert_eq!(net.ended(b), None);
    assert!(net.endpoint.is_blocked([203, 0, 113, 10].into(), net.now));
    assert!(!net.endpoint.is_blocked(shared, net.now));
    assert_eq!(net.endpoint.connected(), 1);
    net.now += Duration::from_secs(5);
    let (raw, _) = net.offer(SocketAddr::from(([203, 0, 113, 12], 50000)), 3, 3)?;
    assert_eq!(net.request(shared, &raw)?, 200);
    Ok(())
}

#[test]
fn a_trusted_proxy_is_never_struck() -> TestResult {
    use lesslands_net::nethernet::proxy::{ForwardingHeader, TrustedProxies};
    let mut config = endpoint_config();
    config.trusted_proxies =
        TrustedProxies::parse("127.0.0.1, 10.0.0.0/8", ForwardingHeader::ProxyV2)?;
    let mut net = Network::new(config)?;
    let proxy: IpAddr = [10, 1, 2, 3].into();
    let session = net.connect(proxy, client_address(), 1, 1)?;
    for _ in 0..40 {
        net.endpoint.strike(proxy, net.now);
        net.endpoint.strike("::ffff:127.0.0.1".parse()?, net.now);
    }
    net.deliver()?;
    assert!(!net.endpoint.is_blocked(proxy, net.now));
    assert!(!net.endpoint.is_blocked([127, 0, 0, 1].into(), net.now));
    assert_eq!(net.ended(session), None);
    for _ in 0..16 {
        net.endpoint
            .handle_command(NetCommand::Strike { session }, net.now);
    }
    net.deliver()?;
    assert_eq!(net.ended(session), Some(DisconnectReason::Blocked));
    assert!(net.endpoint.is_blocked(client_address().ip(), net.now));
    assert!(!net.endpoint.is_blocked(proxy, net.now));

    let get = b"GET /v1/join HTTP/1.1\r\nHost: x\r\n\r\n";
    let mut parser = RequestParser::new(HttpLimits::default());
    let Progress::Complete(status) = parser.feed(get)? else {
        return Err("incomplete".into());
    };
    let Reply::Respond(raw) = net.endpoint.handle_unattributed_request(status) else {
        return Err("silent".into());
    };
    assert_eq!(split_response(&raw).map(|(s, _)| s), Some(200));
    let (offer, _) = net.offer(client_address(), 2, 2)?;
    let mut parser = RequestParser::new(HttpLimits::default());
    let Progress::Complete(join) = parser.feed(&offer)? else {
        return Err("incomplete".into());
    };
    let Reply::Respond(raw) = net.endpoint.handle_unattributed_request(join) else {
        return Err("silent".into());
    };
    assert_eq!(split_response(&raw).map(|(s, _)| s), Some(400));
    Ok(())
}

#[test]
fn rejected_offers_leave_the_global_join_budget_alone() -> TestResult {
    let mut net = Network::new(endpoint_config())?;
    let garbage = post("v=0\r\nm=audio 9 RTP/AVP 0\r\n");
    let dtls = DtlsIdentity::generate(net.now)?;
    let unknown_kid = net
        .authority
        .assertion_signed(&player_key(9)?, &dtls, NOW_UNIX, 9, "K2")?;
    let forged = post(&offer_sdp(&dtls, &unknown_kid));
    let not_identity = post(&offer_sdp(&dtls, "bm90IGpzb24"));
    for i in 0..=255u8 {
        let from = IpAddr::from([198, 18, 0, i]);
        assert_eq!(net.request(from, &garbage)?, 400);
        let from = IpAddr::from([198, 18, 1, i]);
        assert_eq!(net.request(from, &forged)?, 403);
        let from = IpAddr::from([198, 18, 2, i]);
        assert_eq!(net.request(from, &not_identity)?, 403);
    }
    let (good, _) = net.offer(client_address(), 1, 1)?;
    assert_eq!(net.request([203, 0, 113, 99].into(), &good)?, 200);
    Ok(())
}

#[test]
fn unknown_key_ids_are_struck() -> TestResult {
    let mut net = Network::new(endpoint_config())?;
    let dtls = DtlsIdentity::generate(net.now)?;
    let forged = net
        .authority
        .assertion_signed(&player_key(9)?, &dtls, NOW_UNIX, 9, "K2")?;
    let forged = post(&offer_sdp(&dtls, &forged));
    let from: IpAddr = [198, 18, 0, 1].into();
    let mut statuses = Vec::new();
    for _ in 0..40 {
        statuses.push(net.request(from, &forged)?);
        net.now += Duration::from_secs(1);
    }
    assert_eq!(statuses.iter().filter(|s| **s == 403).count(), 16);
    assert!(net.endpoint.is_blocked(from, net.now));
    Ok(())
}

#[test]
fn one_account_cannot_fill_the_half_open_table() -> TestResult {
    let mut net = Network::new(endpoint_config())?;
    let (replayed, _) = net.offer(client_address(), 1, 1)?;
    let mut accepted = 0;
    for i in 0..64u8 {
        for _ in 0..2 {
            match net.request(IpAddr::from([198, 18, 0, i]), &replayed)? {
                200 => accepted += 1,
                429 => {}
                other => return Err(format!("unexpected status {other}").into()),
            }
        }
    }
    assert_eq!(accepted, 2);
    assert_eq!(net.endpoint.sessions(), 2);
    let (other, _) = net.offer(SocketAddr::from(([203, 0, 113, 50], 50000)), 2, 2)?;
    assert_eq!(net.request([203, 0, 113, 50].into(), &other)?, 200);
    net.now += Duration::from_secs(11);
    net.endpoint.handle_timeout(net.now);
    assert_eq!(net.endpoint.sessions(), 0);
    assert_eq!(net.request([198, 18, 1, 1].into(), &replayed)?, 200);
    Ok(())
}

#[test]
fn hostile_candidates_receive_no_connectivity_checks() -> TestResult {
    let mut config = endpoint_config();
    config
        .advertised
        .push(SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1], 19132)));
    let mut net = Network::new(config)?;
    let mut destinations = Vec::new();
    for (i, target) in [
        "[::ffff:127.0.0.1]:50000",
        "[::ffff:224.0.0.1]:50000",
        "[::ffff:0.0.0.0]:50000",
        "0.1.2.3:50000",
    ]
    .into_iter()
    .enumerate()
    {
        let target: SocketAddr = target.parse()?;
        let player = u8::try_from(i)? + 1;
        let (raw, _) = net.offer(target, player, u64::from(player))?;
        assert_eq!(net.request(IpAddr::from([203, 0, 113, player]), &raw)?, 200);
    }
    for _ in 0..100 {
        net.now += Duration::from_millis(100);
        net.endpoint.handle_timeout(net.now);
        while let Some(d) = net.endpoint.poll_transmit() {
            destinations.push(d.destination);
        }
    }
    assert!(destinations.is_empty(), "{destinations:?}");
    Ok(())
}

#[test]
fn a_stalled_consumer_costs_the_heaviest_sender_its_session() -> TestResult {
    let mut config = endpoint_config();
    config.max_queued_events = 64;
    let mut net = Network::new(config)?;
    let quiet = net.connect([203, 0, 113, 1].into(), client_address(), 1, 1)?;
    let noisy = net.connect(
        [203, 0, 113, 2].into(),
        SocketAddr::from(([203, 0, 113, 2], 50000)),
        2,
        2,
    )?;
    net.hold_events = true;
    net.client_sends(0, b"hello")?;
    net.run_until(|n| n.endpoint.queued_events() > 0, 200)?;
    let mut most = 0;
    for _ in 0..300 {
        net.client_sends(1, &[7u8; 200])?;
        net.step()?;
        most = most.max(net.endpoint.queued_events());
        if net.endpoint.sessions() < 2 {
            break;
        }
    }
    assert!(most <= 65, "{most}");
    net.hold_events = false;
    net.deliver()?;
    assert_eq!(net.ended(noisy), Some(DisconnectReason::Overloaded));
    assert_eq!(net.ended(quiet), None);
    assert!(net.events.iter().any(
        |e| matches!(e, NetEvent::Message { session, message } if *session == quiet && message == b"hello")
    ));
    assert_eq!(net.endpoint.connected(), 1);
    Ok(())
}

#[test]
fn unread_send_queues_share_one_global_cap() -> TestResult {
    let mut config = endpoint_config();
    config.max_total_send_queue = 1024 * 1024;
    let mut net = Network::new(config)?;
    let small = net.connect([203, 0, 113, 1].into(), client_address(), 1, 1)?;
    let big = net.connect(
        [203, 0, 113, 2].into(),
        SocketAddr::from(([203, 0, 113, 2], 50000)),
        2,
        2,
    )?;
    net.mute_server = true;
    let chunk = vec![1u8; 60_000];
    for _ in 0..6 {
        net.endpoint.handle_command(
            NetCommand::Send {
                session: small,
                message: chunk.clone(),
            },
            net.now,
        );
    }
    for _ in 0..40 {
        net.endpoint.handle_command(
            NetCommand::Send {
                session: big,
                message: chunk.clone(),
            },
            net.now,
        );
        assert!(net.endpoint.queued_send_bytes() <= 1024 * 1024);
    }
    net.deliver()?;
    assert_eq!(net.ended(big), Some(DisconnectReason::Overloaded));
    assert_eq!(net.ended(small), None);
    assert!(net.endpoint.queued_send_bytes() > 0);
    Ok(())
}

struct LocalRuntime {
    signaling: SocketAddr,
    held: Option<tokio::sync::mpsc::Receiver<NetEvent>>,
    commands: Option<tokio::sync::mpsc::Sender<NetCommand>>,
    server: Option<std::thread::JoinHandle<std::io::Result<()>>>,
    drain: Option<std::thread::JoinHandle<()>>,
}

impl LocalRuntime {
    fn start(
        configure: impl FnOnce(&mut lesslands_net::runtime::RuntimeConfig) + Send + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with(None, configure)
    }

    fn start_with(
        held_events: Option<usize>,
        configure: impl FnOnce(&mut lesslands_net::runtime::RuntimeConfig) + Send + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        use lesslands_net::runtime::{self, Channels, RuntimeConfig, Sockets};
        use tokio::sync::{mpsc, watch};

        let authority = Authority::new()?;
        let (address_tx, address_rx) = std::sync::mpsc::channel();
        let (command_tx, command_rx) = mpsc::channel(64);
        let (event_tx, mut event_rx) = mpsc::channel(held_events.unwrap_or(4096));
        let jwks = Some(Arc::clone(&authority.jwks));
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(async move {
                let (_jwks_tx, jwks_rx) = watch::channel(jwks);
                let loopback = SocketAddr::from(([127, 0, 0, 1], 0));
                let sockets = Sockets::bind(loopback, loopback).await?;
                let udp = sockets.udp_address()?;
                let _ = address_tx.send(sockets.signaling_address()?);
                let mut endpoint = endpoint_config();
                endpoint.advertised = vec![udp];
                endpoint.sdp.allow_loopback = true;
                let mut config = RuntimeConfig::new(endpoint);
                configure(&mut config);
                let key = IdentityKey::generate().map_err(std::io::Error::other)?;
                let identity = ServerIdentity::new(key, "self").map_err(std::io::Error::other)?;
                let channels = Channels {
                    commands: command_rx,
                    events: event_tx,
                    jwks: jwks_rx,
                };
                runtime::run(config, sockets, identity, channels).await
            })
        });
        let (held, drain) = if held_events.is_some() {
            (Some(event_rx), None)
        } else {
            let drain = std::thread::spawn(move || while event_rx.blocking_recv().is_some() {});
            (None, Some(drain))
        };
        let signaling = address_rx.recv_timeout(Duration::from_secs(10))?;
        Ok(Self {
            signaling,
            held,
            commands: Some(command_tx),
            server: Some(server),
            drain,
        })
    }
}

impl Drop for LocalRuntime {
    fn drop(&mut self) {
        self.commands = None;
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
        if let Some(drain) = self.drain.take() {
            let _ = drain.join();
        }
    }
}

async fn connect_from(
    source: IpAddr,
    target: SocketAddr,
) -> std::io::Result<tokio::net::TcpStream> {
    let socket = tokio::net::TcpSocket::new_v4()?;
    socket.bind(SocketAddr::new(source, 0))?;
    socket.connect(target).await
}

async fn status_from(source: IpAddr, target: SocketAddr) -> std::io::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = connect_from(source, target).await?;
    stream
        .write_all(b"GET /v1/join HTTP/1.1\r\nHost: x\r\n\r\n")
        .await?;
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut out)).await;
    Ok(out)
}

async fn closed_after(stream: &mut tokio::net::TcpStream, limit: Duration) -> Option<Duration> {
    use tokio::io::AsyncReadExt;
    let started = Instant::now();
    let mut buf = [0u8; 64];
    match tokio::time::timeout(limit, stream.read(&mut buf)).await {
        Ok(Ok(0) | Err(_)) => Some(started.elapsed()),
        _ => None,
    }
}

#[test]
#[ignore = "binds sockets on 127.0.0.0/8"]
fn idle_and_slow_signaling_connections_cannot_hold_the_slots() -> TestResult {
    use tokio::io::AsyncWriteExt;

    let server = LocalRuntime::start(|_| {})?;
    let signaling = server.signaling;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let before = status_from([127, 0, 0, 5].into(), signaling).await?;
        assert!(split_response(&before).is_some_and(|(s, _)| s == 200));

        let mut idle = Vec::new();
        for i in 0..64u8 {
            for _ in 0..4 {
                idle.push(connect_from([127, 4, 0, i + 1].into(), signaling).await?);
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = Instant::now();
        let during = status_from([127, 0, 0, 6].into(), signaling).await?;
        assert!(split_response(&during).is_some_and(|(s, _)| s == 200));
        assert!(started.elapsed() < Duration::from_secs(1));
        drop(idle);

        let mut silent = connect_from([127, 0, 0, 7].into(), signaling).await?;
        let closed = closed_after(&mut silent, Duration::from_secs(4)).await;
        assert!(
            closed.is_some_and(|d| d < Duration::from_secs(3)),
            "{closed:?}"
        );

        let mut slow = connect_from([127, 0, 0, 8].into(), signaling).await?;
        let started = Instant::now();
        let mut cut = None;
        for byte in b"GET /v1/join HTTP/1.1\r\nHost: slow-loris.example\r\n"
            .iter()
            .cycle()
            .take(40)
        {
            if slow.write_all(std::slice::from_ref(byte)).await.is_err() {
                cut = Some(started.elapsed());
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let cut = match cut {
            Some(cut) => Some(cut),
            None => closed_after(&mut slow, Duration::from_secs(1))
                .await
                .map(|_| started.elapsed()),
        };
        assert!(
            cut.is_some_and(|d| d < Duration::from_secs(7)),
            "slow request still open: {cut:?}"
        );
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    drop(server);
    Ok(())
}

struct UdpClient {
    rtc: Rtc,
    reliable: ChannelId,
    socket: std::net::UdpSocket,
    local: SocketAddr,
    opened: usize,
}

impl UdpClient {
    fn join(signaling: SocketAddr, player: u8) -> Result<Self, Box<dyn std::error::Error>> {
        use std::io::{Read, Write};
        use std::time::{SystemTime, UNIX_EPOCH};

        let authority = Authority::new()?;
        let socket = std::net::UdpSocket::bind("127.0.0.1:0")?;
        let local = socket.local_addr()?;
        let dtls = DtlsIdentity::generate(Instant::now())?;
        let unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let identity =
            authority.assertion_as(&player_key(player)?, &dtls, unix, u64::from(player))?;
        let mut http = std::net::TcpStream::connect(signaling)?;
        http.write_all(&post(&offer_from(local, &dtls, &identity)))?;
        let mut raw = Vec::new();
        http.read_to_end(&mut raw)?;
        let answer = parse_answer(&raw)?;
        let ClientRtc { rtc, reliable, .. } = client_rtc(&answer, &dtls, local, Instant::now())?;
        Ok(Self {
            rtc,
            reliable,
            socket,
            local,
            opened: 0,
        })
    }

    fn pump(&mut self, budget: Duration) -> TestResult {
        use std::io::ErrorKind;
        let until = Instant::now() + budget;
        let mut buf = vec![0u8; 2048];
        loop {
            let timeout = loop {
                match self.rtc.poll_output()? {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        self.socket.send_to(&t.contents, t.destination)?;
                    }
                    Output::Event(Event::ChannelOpen(..)) => self.opened += 1,
                    Output::Event(_) => {}
                }
            };
            let now = Instant::now();
            if now >= until {
                return Ok(());
            }
            let wait = timeout
                .min(until)
                .saturating_duration_since(now)
                .clamp(Duration::from_millis(1), Duration::from_millis(20));
            self.socket.set_read_timeout(Some(wait))?;
            match self.socket.recv_from(&mut buf) {
                Ok((len, from)) => {
                    let data = buf.get(..len).ok_or("length")?;
                    let receive = Receive::new(Protocol::Udp, from, self.local, data)?;
                    self.rtc
                        .handle_input(Input::Receive(Instant::now(), receive))?;
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    self.rtc.handle_input(Input::Timeout(Instant::now()))?;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn send(&mut self, message: &[u8]) -> Result<bool, Box<dyn std::error::Error>> {
        let limits = FramingLimits::new(65_536, 4 * 1024 * 1024)?;
        for fragment in framing::fragments(message, &limits)? {
            let mut channel = self.rtc.channel(self.reliable).ok_or("channel")?;
            if !channel.write(true, &fragment.to_frame())? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn blocking_status(source: IpAddr, target: SocketAddr) -> Result<u16, Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let raw = rt.block_on(status_from(source, target))?;
    Ok(split_response(&raw).map_or(0, |(s, _)| s))
}

#[test]
#[ignore = "binds sockets on 127.0.0.0/8"]
fn a_stalled_event_consumer_does_not_stall_the_network() -> TestResult {
    let mut server = LocalRuntime::start_with(Some(1), |config| {
        config.endpoint.max_queued_events = 32;
    })?;
    let mut client = UdpClient::join(server.signaling, 3)?;
    let opened = Instant::now();
    while client.opened < 2 {
        if opened.elapsed() > Duration::from_secs(10) {
            return Err("channels never opened".into());
        }
        client.pump(Duration::from_millis(20))?;
    }
    for _ in 0..200 {
        client.send(&[5u8; 100])?;
        client.pump(Duration::from_millis(2))?;
    }
    client.pump(Duration::from_millis(300))?;
    let started = Instant::now();
    assert_eq!(
        blocking_status([127, 0, 0, 9].into(), server.signaling)?,
        200
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    let mut events = Vec::new();
    if let Some(mut held) = server.held.take() {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match held.try_recv() {
                Ok(event) => events.push(event),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
            if events
                .iter()
                .any(|e| matches!(e, NetEvent::Disconnected { .. }))
            {
                break;
            }
        }
        server.held = Some(held);
    }
    assert!(events.iter().any(|e| matches!(
        e,
        NetEvent::Disconnected {
            reason: DisconnectReason::Overloaded,
            ..
        }
    )));
    Ok(())
}
