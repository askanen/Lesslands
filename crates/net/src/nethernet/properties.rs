#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use proptest::prelude::*;
use proptest::test_runner::Config;

use super::framing::{
    FramingError, FramingLimits, MAX_FRAGMENTS, Reassembler, fragments, unreliable_frame,
    unreliable_payload,
};
use super::http::{
    Forwarded, HttpError, HttpLimits, MAX_BODY_CEILING, MAX_HEADER_BLOCK, MAX_HEADER_LINE,
    MAX_HEADERS, MAX_NETWORK_ID_LEN, MAX_REQUEST_LINE, NetworkId, Progress, Request, RequestParser,
};
use super::json::push_string;
use super::proxy::{
    Cidr, ForwardingHeader, MAX_FORWARDED_ADDRESS_LEN, MAX_PROXY_V2_HEADER, MAX_TRUSTED_PROXIES,
    PROXY_V2_FIXED_LEN, PROXY_V2_SIGNATURE, ProxyProgress, ProxySource, TrustedProxies,
    last_forwarded_address, parse_proxy_v2,
};
use super::sdp::{
    self, Answer, Candidate, CandidateKind, DEFAULT_REMOTE_MAX_MESSAGE_SIZE, Fingerprint,
    ICE_PWD_LEN, ICE_UFRAG_LEN, IceCredentials, MAX_FOUNDATION_LEN, MAX_MID_LEN,
    OUR_MAX_MESSAGE_SIZE, Offer, SCTP_PORT, SdpError, SdpLimits, Setup,
};
use super::stun::{self, Class, MAGIC_COOKIE, MAX_USERNAME_LEN, TRANSACTION_LEN};

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn blob(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..max)
}

fn flips() -> impl Strategy<Value = Vec<(usize, u8)>> {
    prop::collection::vec((any::<usize>(), any::<u8>()), 0..5)
}

fn mutate(bytes: &[u8], flips: &[(usize, u8)], cut: usize, insert: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, mask) in flips {
        if !out.is_empty() {
            let len = out.len();
            out[at % len] ^= mask;
        }
    }
    if cut.is_multiple_of(3) {
        out.truncate((cut / 3) % (bytes.len() + 1));
    }
    if cut % 3 == 1 && !insert.is_empty() {
        let at = (cut / 3) % (out.len() + 1);
        out.splice(at..at, insert.iter().copied());
    }
    out
}

fn unescape(quoted: &str) -> Option<String> {
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            c if u32::from(c) < 0x20 => return None,
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'b' => out.push('\u{08}'),
                'f' => out.push('\u{0C}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn json_strings_round_trip(s in "(\\PC|[\u{0}-\u{1f}]|\"|\\\\){0,40}") {
        let mut out = String::new();
        push_string(&mut out, &s);
        prop_assert_eq!(unescape(&out), Some(s));
    }

    #[test]
    fn json_strings_never_contain_raw_controls_or_unescaped_quotes(s in "\\PC{0,40}", prefix in "[a-z\"]{0,4}") {
        let mut out = prefix.clone();
        push_string(&mut out, &s);
        let quoted = &out[prefix.len()..];
        prop_assert!(quoted.starts_with('"') && quoted.ends_with('"') && quoted.len() >= 2);
        prop_assert!(quoted.chars().all(|c| u32::from(c) >= 0x20));
    }
}

fn limits() -> impl Strategy<Value = FramingLimits> {
    (2usize..48, 1usize..400)
        .prop_map(|(frame, message)| FramingLimits::new(frame, message).unwrap())
}

fn frame_sequence() -> impl Strategy<Value = Vec<Vec<u8>>> {
    prop::collection::vec(
        (
            prop_oneof![0u8..4, any::<u8>()],
            prop::collection::vec(any::<u8>(), 0..24),
        )
            .prop_map(|(header, mut payload)| {
                payload.insert(0, header);
                payload
            }),
        0..24,
    )
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn framing_limits_validation(frame in 0usize..8, message in 0usize..8) {
        let made = FramingLimits::new(frame, message);
        prop_assert_eq!(made.is_ok(), frame >= 2 && message > 0);
    }

    #[test]
    fn fragments_then_reassembly_round_trip(
        limits in limits(),
        message in prop::collection::vec(any::<u8>(), 1..600),
    ) {
        match fragments(&message, &limits) {
            Err(FramingError::MessageTooLarge { .. }) => prop_assert!(message.len() > limits.max_message()),
            Err(FramingError::TooManyFragments { .. }) => {
                prop_assert!(message.len().div_ceil(limits.max_frame() - 1) > MAX_FRAGMENTS);
            }
            Err(other) => prop_assert!(false, "unexpected {:?}", other),
            Ok(iter) => {
                let frames: Vec<Vec<u8>> = iter.map(|f| f.to_frame()).collect();
                prop_assert!(!frames.is_empty() && frames.len() <= MAX_FRAGMENTS);
                prop_assert!(frames.iter().all(|f| f.len() <= limits.max_frame()));
                prop_assert_eq!(usize::from(frames[0][0]), frames.len() - 1);
                let mut reassembler = Reassembler::new(limits);
                let mut done = None;
                for (i, frame) in frames.iter().enumerate() {
                    let out = reassembler.push(frame).unwrap();
                    if i + 1 < frames.len() {
                        prop_assert!(out.is_none());
                        prop_assert!(!reassembler.is_idle());
                        prop_assert!(reassembler.buffered() <= limits.max_message());
                    } else {
                        done = out;
                    }
                }
                prop_assert_eq!(done.as_deref(), Some(message.as_slice()));
                prop_assert!(reassembler.is_idle());
                prop_assert_eq!(reassembler.buffered(), 0);
            }
        }
    }

    #[test]
    fn unreliable_frames_round_trip(limits in limits(), message in prop::collection::vec(any::<u8>(), 1..60)) {
        match unreliable_frame(&message, &limits) {
            Ok(frame) => {
                prop_assert!(frame.len() <= limits.max_frame());
                prop_assert_eq!(unreliable_payload(&frame, &limits), Ok(message.as_slice()));
            }
            Err(_) => prop_assert!(
                message.len() > limits.max_frame() - 1 || message.len() > limits.max_message()
            ),
        }
    }

    #[test]
    fn unreliable_payload_of_arbitrary_frames_respects_the_limits(
        limits in limits(),
        frame in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        if let Ok(payload) = unreliable_payload(&frame, &limits) {
            prop_assert!(!payload.is_empty());
            prop_assert!(frame.len() <= limits.max_frame());
            prop_assert!(payload.len() <= limits.max_message());
            prop_assert_eq!(frame[0], 0);
        }
    }

    #[test]
    fn reassembly_of_arbitrary_frames_stays_within_its_limits(
        limits in limits(),
        frames in frame_sequence(),
    ) {
        let mut reassembler = Reassembler::new(limits);
        for frame in &frames {
            let result = reassembler.push(frame);
            prop_assert!(reassembler.buffered() <= limits.max_message());
            match result {
                Ok(Some(message)) => {
                    prop_assert!(!message.is_empty());
                    prop_assert!(message.len() <= limits.max_message());
                    prop_assert!(reassembler.is_idle());
                }
                Ok(None) => prop_assert!(!reassembler.is_idle()),
                Err(_) => {
                    prop_assert!(reassembler.is_idle());
                    prop_assert_eq!(reassembler.buffered(), 0);
                }
            }
        }
    }

    #[test]
    fn a_missing_middle_fragment_is_refused(
        message in prop::collection::vec(any::<u8>(), 12..200),
        skip in any::<usize>(),
    ) {
        let limits = FramingLimits::new(5, 4096).unwrap();
        let frames: Vec<Vec<u8>> = fragments(&message, &limits).unwrap().map(|f| f.to_frame()).collect();
        prop_assert!(frames.len() >= 3);
        let missing = 1 + skip % (frames.len() - 2);
        let mut reassembler = Reassembler::new(limits);
        let mut refused = false;
        for (i, frame) in frames.iter().enumerate() {
            if i == missing {
                continue;
            }
            match reassembler.push(frame) {
                Ok(done) => prop_assert!(done.is_none()),
                Err(e) => {
                    let unexpected = matches!(e, FramingError::UnexpectedHeader { .. });
                    prop_assert!(unexpected);
                    refused = true;
                    break;
                }
            }
        }
        prop_assert!(refused);
    }
}

fn token_name() -> impl Strategy<Value = String> {
    "[A-Za-z0-9!#$%&'*+.^_`|~-]{1,16}".prop_filter("reserved", |n| {
        !n.eq_ignore_ascii_case("content-length") && !n.eq_ignore_ascii_case("transfer-encoding")
    })
}

fn header_lines() -> impl Strategy<Value = Vec<(String, String)>> {
    prop::collection::vec((token_name(), "[ -~]{0,30}"), 0..16)
}

fn network_id() -> impl Strategy<Value = String> {
    "[A-Za-z0-9_-]{1,64}"
}

fn render_headers(
    headers: &[(String, String)],
    content_length: Option<usize>,
    at: usize,
) -> String {
    let mut lines: Vec<String> = headers
        .iter()
        .map(|(n, v)| format!("{n}: {v}\r\n"))
        .collect();
    if let Some(len) = content_length {
        lines.insert(at % (lines.len() + 1), format!("Content-Length: {len}\r\n"));
    }
    lines.concat()
}

fn join_request(
    id: &str,
    headers: &[(String, String)],
    at: usize,
    body: &[u8],
    version: &str,
) -> Vec<u8> {
    let mut out = format!("POST /v1/join/{id} {version}\r\n").into_bytes();
    out.extend_from_slice(render_headers(headers, Some(body.len()), at).as_bytes());
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    out
}

fn status_request(
    headers: &[(String, String)],
    at: usize,
    zero_length: bool,
    version: &str,
) -> Vec<u8> {
    let mut out = format!("GET /v1/join {version}\r\n").into_bytes();
    out.extend_from_slice(render_headers(headers, zero_length.then_some(0), at).as_bytes());
    out.extend_from_slice(b"\r\n");
    out
}

fn feed_chunks(
    parser: &mut RequestParser,
    bytes: &[u8],
    sizes: &[usize],
) -> Vec<Result<Progress, HttpError>> {
    let mut results = Vec::new();
    let mut rest = bytes;
    let mut sizes = sizes.iter().cycle();
    while !rest.is_empty() {
        let take = (*sizes.next().unwrap()).clamp(1, rest.len());
        let (chunk, tail) = rest.split_at(take);
        results.push(parser.feed(chunk));
        rest = tail;
    }
    results
}

fn parser_is_bounded(parser: &RequestParser, max_body: usize) -> bool {
    let (line, body, headers) = parser.retained();
    line <= MAX_HEADER_LINE + 2
        && body <= max_body.min(MAX_BODY_CEILING)
        && headers <= MAX_HEADERS + 1
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn network_ids_accept_exactly_the_documented_alphabet(raw in blob(80)) {
        let valid = !raw.is_empty()
            && raw.len() <= MAX_NETWORK_ID_LEN
            && raw.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        match NetworkId::parse(&raw) {
            Ok(id) => {
                prop_assert!(valid);
                prop_assert_eq!(id.as_str().as_bytes(), raw.as_slice());
            }
            Err(e) => {
                prop_assert!(!valid);
                prop_assert_eq!(e, HttpError::InvalidNetworkId);
            }
        }
    }

    #[test]
    fn valid_join_requests_parse_whatever_the_chunking(
        id in network_id(),
        headers in header_lines(),
        at in any::<usize>(),
        body in prop::collection::vec(any::<u8>(), 1..300),
        version in prop::sample::select(vec!["HTTP/1.1", "HTTP/1.0"]),
        sizes in prop::collection::vec(1usize..40, 1..8),
    ) {
        let bytes = join_request(&id, &headers, at, &body, version);
        let mut parser = RequestParser::new(HttpLimits::default());
        let results = feed_chunks(&mut parser, &bytes, &sizes);
        let (last, before) = results.split_last().unwrap();
        for r in before {
            prop_assert_eq!(r, &Ok(Progress::NeedMore));
        }
        prop_assert_eq!(
            last,
            &Ok(Progress::Complete(Request::Join {
                network_id: NetworkId::parse(id.as_bytes()).unwrap(),
                offer: body,
            }))
        );
        prop_assert!(parser.feed(b"x").is_err());
        prop_assert!(parser.feed(b"").is_err());
    }

    #[test]
    fn valid_status_requests_parse_whatever_the_chunking(
        headers in header_lines(),
        at in any::<usize>(),
        zero_length in any::<bool>(),
        sizes in prop::collection::vec(1usize..40, 1..8),
    ) {
        let bytes = status_request(&headers, at, zero_length, "HTTP/1.1");
        let mut parser = RequestParser::new(HttpLimits::default());
        let results = feed_chunks(&mut parser, &bytes, &sizes);
        let (last, before) = results.split_last().unwrap();
        for r in before {
            prop_assert_eq!(r, &Ok(Progress::NeedMore));
        }
        prop_assert_eq!(last, &Ok(Progress::Complete(Request::Status)));
    }

    #[test]
    fn parser_memory_stays_bounded_on_arbitrary_input(
        chunks in prop::collection::vec(blob(120), 0..12),
        max_body in 0usize..2_000_000,
    ) {
        let mut parser = RequestParser::new(HttpLimits { max_body });
        let mut failed = false;
        for chunk in &chunks {
            let result = parser.feed(chunk);
            prop_assert!(parser_is_bounded(&parser, max_body));
            if failed {
                prop_assert!(result.is_err());
            }
            if let Ok(Progress::Complete(request)) = &result {
                if let Request::Join { offer, .. } = request {
                    prop_assert!(!offer.is_empty() && offer.len() <= max_body.min(MAX_BODY_CEILING));
                }
                failed = true;
            }
            failed |= result.is_err();
        }
    }

    #[test]
    fn mutated_requests_never_break_the_parser_bounds(
        id in network_id(),
        headers in header_lines(),
        body in prop::collection::vec(any::<u8>(), 1..120),
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(4),
        sizes in prop::collection::vec(1usize..60, 1..6),
        max_body in 1usize..200,
    ) {
        let valid = join_request(&id, &headers, 0, &body, "HTTP/1.1");
        let mutated = mutate(&valid, &flips, cut, &insert);
        let mut parser = RequestParser::new(HttpLimits { max_body });
        let mut finished = false;
        for result in feed_chunks(&mut parser, &mutated, &sizes) {
            prop_assert!(parser_is_bounded(&parser, max_body));
            if finished {
                prop_assert!(result.is_err());
            }
            match result {
                Ok(Progress::Complete(Request::Join { network_id, offer })) => {
                    prop_assert!(offer.len() <= max_body && !offer.is_empty());
                    prop_assert!(NetworkId::parse(network_id.as_str().as_bytes()).is_ok());
                    finished = true;
                }
                Ok(Progress::Complete(Request::Status)) => finished = true,
                Ok(Progress::NeedMore) => {}
                Err(_) => finished = true,
            }
        }
    }

    #[test]
    fn header_count_is_capped(count in 0usize..48) {
        let headers: Vec<(String, String)> = (0..count).map(|i| (format!("X{i}"), "v".into())).collect();
        let bytes = status_request(&headers, 0, false, "HTTP/1.1");
        let mut parser = RequestParser::new(HttpLimits::default());
        let result = parser.feed(&bytes);
        if count <= MAX_HEADERS {
            prop_assert_eq!(result, Ok(Progress::Complete(Request::Status)));
        } else {
            prop_assert_eq!(result, Err(HttpError::TooManyHeaders));
        }
    }

    #[test]
    fn request_line_length_is_capped(extra in 0usize..600) {
        let line = format!("GET /{} HTTP/1.1", "a".repeat(extra));
        let mut parser = RequestParser::new(HttpLimits::default());
        let result = parser.feed(format!("{line}\r\n\r\n").as_bytes());
        if line.len() > MAX_REQUEST_LINE {
            prop_assert_eq!(result, Err(HttpError::RequestLineTooLong));
        } else {
            prop_assert_eq!(result, Err(HttpError::NotFound));
        }
    }

    #[test]
    fn header_line_and_block_lengths_are_capped(value_len in 0usize..1200, lines in 1usize..8) {
        let one = format!("X: {}\r\n", "v".repeat(value_len));
        let mut bytes = b"GET /v1/join HTTP/1.1\r\n".to_vec();
        for _ in 0..lines {
            bytes.extend_from_slice(one.as_bytes());
        }
        bytes.extend_from_slice(b"\r\n");
        let mut parser = RequestParser::new(HttpLimits::default());
        let result = parser.feed(&bytes);
        let content = one.len() - 2;
        let block = one.len() * lines + 2;
        if content > MAX_HEADER_LINE {
            prop_assert_eq!(result, Err(HttpError::HeaderLineTooLong));
        } else if block > MAX_HEADER_BLOCK || lines > MAX_HEADERS {
            prop_assert!(matches!(
                result,
                Err(HttpError::HeaderBlockTooLarge | HttpError::TooManyHeaders)
            ));
        } else {
            prop_assert_eq!(result, Ok(Progress::Complete(Request::Status)));
        }
    }

    #[test]
    fn declared_body_length_is_capped_before_the_body_arrives(
        declared in 0usize..2_000_000,
        max_body in 1usize..300,
    ) {
        let head = format!("POST /v1/join/abc HTTP/1.1\r\nContent-Length: {declared}\r\n\r\n");
        let mut parser = RequestParser::new(HttpLimits { max_body });
        let result = parser.feed(head.as_bytes());
        match declared {
            0 => prop_assert_eq!(result, Err(HttpError::EmptyBody)),
            d if d > max_body => prop_assert_eq!(result, Err(HttpError::BodyTooLarge { len: d, max: max_body })),
            _ => prop_assert_eq!(result, Ok(Progress::NeedMore)),
        }
    }

    #[test]
    fn content_length_lexemes_never_panic_or_overflow(lexeme in "[0-9a-zA-Z +\\-]{0,12}") {
        let head = format!("POST /v1/join/abc HTTP/1.1\r\nContent-Length: {lexeme}\r\n\r\n");
        let mut parser = RequestParser::new(HttpLimits::default());
        let _ = parser.feed(head.as_bytes());
        prop_assert!(parser_is_bounded(&parser, HttpLimits::default().max_body));
    }
}

fn ice_text(min: usize, max: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".to_vec(),
        ),
        min..=max,
    )
    .prop_map(|bytes| String::from_utf8(bytes).unwrap())
}

fn usable_ip() -> impl Strategy<Value = IpAddr> {
    prop_oneof![
        any::<u32>().prop_map(|v| IpAddr::V4(Ipv4Addr::from(v))),
        any::<u128>().prop_map(|v| IpAddr::V6(Ipv6Addr::from(v))),
    ]
    .prop_filter("usable", |ip| sdp::usable_address(*ip, false) == Some(*ip))
}

fn socket() -> impl Strategy<Value = SocketAddr> {
    (usable_ip(), 1u16..=u16::MAX).prop_map(|(ip, port)| SocketAddr::new(ip, port))
}

fn related() -> impl Strategy<Value = SocketAddr> {
    (usable_ip(), any::<u16>()).prop_map(|(ip, port)| SocketAddr::new(ip, port))
}

fn candidate() -> impl Strategy<Value = Candidate> {
    (
        ice_text(1, MAX_FOUNDATION_LEN),
        any::<u32>(),
        socket(),
        prop_oneof![
            Just((CandidateKind::Host, None)),
            related().prop_map(|r| (CandidateKind::ServerReflexive, Some(r))),
            related().prop_map(|r| (CandidateKind::PeerReflexive, Some(r))),
        ],
    )
        .prop_map(
            |(foundation, priority, address, (kind, related))| Candidate {
                foundation,
                priority,
                address,
                kind,
                related,
            },
        )
}

fn kind_name(kind: CandidateKind) -> &'static str {
    match kind {
        CandidateKind::Host => "host",
        CandidateKind::ServerReflexive => "srflx",
        CandidateKind::PeerReflexive => "prflx",
    }
}

fn candidate_line(c: &Candidate, extension: bool) -> String {
    let mut line = format!(
        "a=candidate:{} 1 udp {} {} {} typ {}",
        c.foundation,
        c.priority,
        c.address.ip(),
        c.address.port(),
        kind_name(c.kind)
    );
    if let Some(r) = c.related {
        line.push_str(&format!(" raddr {} rport {}", r.ip(), r.port()));
    }
    if extension {
        line.push_str(" generation 0 network-id 1");
    }
    line
}

#[derive(Debug, Clone)]
struct OfferSpec {
    ufrag: String,
    pwd: String,
    fingerprint: [u8; 32],
    setup: Setup,
    mid: String,
    sctp_port: u16,
    max_message_size: Option<u32>,
    candidates: Vec<Candidate>,
    junk_candidates: usize,
    unknown_attributes: usize,
    identity: Option<String>,
    crlf: bool,
    final_newline: bool,
}

fn offer_spec() -> impl Strategy<Value = OfferSpec> {
    (
        (
            ice_text(ICE_UFRAG_LEN.0, ICE_UFRAG_LEN.1),
            ice_text(ICE_PWD_LEN.0, ICE_PWD_LEN.1),
            any::<[u8; 32]>(),
            prop_oneof![Just(Setup::ActPass), Just(Setup::Passive)],
            "[A-Za-z0-9]{1,32}",
            1u16..=u16::MAX,
            prop_oneof![Just(None), Just(Some(0)), (2u32..=u32::MAX).prop_map(Some)],
        ),
        (
            prop::collection::vec(candidate(), 0..12),
            0usize..3,
            0usize..4,
            proptest::option::of("[A-Za-z0-9+/=]{1,200}"),
            any::<bool>(),
            any::<bool>(),
        ),
    )
        .prop_map(
            |(
                (ufrag, pwd, fingerprint, setup, mid, sctp_port, max_message_size),
                (candidates, junk_candidates, unknown_attributes, identity, crlf, final_newline),
            )| OfferSpec {
                ufrag,
                pwd,
                fingerprint,
                setup,
                mid,
                sctp_port,
                max_message_size,
                candidates,
                junk_candidates,
                unknown_attributes,
                identity,
                crlf,
                final_newline,
            },
        )
}

fn render(spec: &OfferSpec) -> String {
    let mut lines = vec![
        "v=0".to_string(),
        "o=- 4611686018427387904 2 IN IP4 127.0.0.1".to_string(),
        "s=-".to_string(),
        "t=0 0".to_string(),
        "a=group:BUNDLE 0".to_string(),
    ];
    if let Some(identity) = &spec.identity {
        lines.push(format!("a=identity:{identity}"));
    }
    lines.push("m=application 50000 UDP/DTLS/SCTP webrtc-datachannel".to_string());
    lines.push("c=IN IP4 192.168.1.100".to_string());
    for (i, c) in spec.candidates.iter().enumerate() {
        lines.push(candidate_line(c, i % 2 == 0));
    }
    for _ in 0..spec.junk_candidates {
        lines.push("a=candidate:1 2 udp 1 1.2.3.4 5 typ host".to_string());
    }
    for i in 0..spec.unknown_attributes {
        lines.push(format!("a=x-unknown{i}:value"));
    }
    lines.push(format!("a=ice-ufrag:{}", spec.ufrag));
    lines.push(format!("a=ice-pwd:{}", spec.pwd));
    lines.push(format!(
        "a=fingerprint:sha-256 {}",
        Fingerprint(spec.fingerprint).digest_text()
    ));
    lines.push(format!(
        "a=setup:{}",
        match spec.setup {
            Setup::ActPass => "actpass",
            Setup::Passive => "passive",
        }
    ));
    lines.push(format!("a=mid:{}", spec.mid));
    lines.push(format!("a=sctp-port:{}", spec.sctp_port));
    if let Some(size) = spec.max_message_size {
        lines.push(format!("a=max-message-size:{size}"));
    }
    let eol = if spec.crlf { "\r\n" } else { "\n" };
    let mut text = lines.join(eol);
    if spec.final_newline {
        text.push_str(eol);
    }
    text
}

fn offer_is_bounded(offer: &Offer, limits: &SdpLimits) -> bool {
    let ice = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    };
    (ICE_UFRAG_LEN.0..=ICE_UFRAG_LEN.1).contains(&offer.ice_ufrag.len())
        && ice(&offer.ice_ufrag)
        && (ICE_PWD_LEN.0..=ICE_PWD_LEN.1).contains(&offer.ice_pwd.len())
        && ice(&offer.ice_pwd)
        && !offer.mid.is_empty()
        && offer.mid.len() <= MAX_MID_LEN
        && offer.mid.bytes().all(|b| b.is_ascii_alphanumeric())
        && offer.sctp_port != 0
        && offer.max_message_size <= OUR_MAX_MESSAGE_SIZE
        && offer.max_message_size != 0
        && offer.candidates.len() <= limits.max_candidates
        && offer
            .identity
            .as_ref()
            .is_none_or(|i| !i.is_empty() && i.len() <= limits.max_identity_len)
        && offer.candidates.iter().all(|c| {
            let ip = c.address.ip();
            c.address.port() != 0
                && ip == ip.to_canonical()
                && !ip.is_unspecified()
                && !ip.is_multicast()
                && (limits.allow_loopback || !ip.is_loopback())
                && !matches!(ip, IpAddr::V4(v4) if v4.octets()[0] == 0 || v4.is_broadcast())
                && !c.foundation.is_empty()
                && c.foundation.len() <= MAX_FOUNDATION_LEN
                && c.foundation
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        })
}

fn sdp_limits() -> impl Strategy<Value = SdpLimits> {
    (
        1usize..4096,
        1usize..80,
        1usize..600,
        1usize..400,
        0usize..12,
        any::<bool>(),
    )
        .prop_map(
            |(
                max_bytes,
                max_lines,
                max_line_len,
                max_identity_len,
                max_candidates,
                allow_loopback,
            )| {
                SdpLimits {
                    max_bytes,
                    max_lines,
                    max_line_len,
                    max_identity_len,
                    max_candidates,
                    allow_loopback,
                }
            },
        )
}

fn answer_candidates() -> impl Strategy<Value = Vec<Candidate>> {
    prop::collection::vec(candidate(), 1..16)
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn sdp_offers_round_trip(spec in offer_spec()) {
        let text = render(&spec);
        let limits = SdpLimits::default();
        let offer = Offer::parse(text.as_bytes(), &limits);
        let lines = text.lines().count();
        if lines > limits.max_lines {
            prop_assert_eq!(offer.map(drop), Err(SdpError::TooManyLines { max: limits.max_lines }));
            return Ok(());
        }
        let offer = offer.unwrap();
        prop_assert_eq!(&offer.ice_ufrag, &spec.ufrag);
        prop_assert_eq!(&offer.ice_pwd, &spec.pwd);
        prop_assert_eq!(offer.fingerprint, Fingerprint(spec.fingerprint));
        prop_assert_eq!(offer.setup, spec.setup);
        prop_assert_eq!(&offer.mid, &spec.mid);
        prop_assert_eq!(offer.sctp_port, spec.sctp_port);
        let remote = match spec.max_message_size {
            None => DEFAULT_REMOTE_MAX_MESSAGE_SIZE,
            Some(0) => OUR_MAX_MESSAGE_SIZE,
            Some(n) => n,
        };
        prop_assert_eq!(offer.max_message_size, remote.min(OUR_MAX_MESSAGE_SIZE));
        let kept = spec.candidates.len().min(limits.max_candidates);
        prop_assert_eq!(&offer.candidates[..], &spec.candidates[..kept]);
        prop_assert_eq!(
            offer.ignored_candidates,
            spec.candidates.len() - kept + spec.junk_candidates
        );
        prop_assert_eq!(offer.ignored_attributes, spec.unknown_attributes);
        prop_assert_eq!(&offer.identity, &spec.identity);
        prop_assert!(offer_is_bounded(&offer, &limits));
    }

    #[test]
    fn sdp_parse_of_arbitrary_bytes_never_panics_and_respects_its_limits(
        data in blob(300),
        limits in sdp_limits(),
    ) {
        if let Ok(offer) = Offer::parse(&data, &limits) {
            prop_assert!(data.len() <= limits.max_bytes);
            prop_assert!(offer_is_bounded(&offer, &limits));
        }
    }

    #[test]
    fn sdp_parse_of_mutated_offers_respects_its_limits(
        spec in offer_spec(),
        flips in flips(),
        cut in any::<usize>(),
        insert in prop::collection::vec(prop::sample::select(b"\r\n=: aBz09+/-.".to_vec()), 0..4),
        limits in sdp_limits(),
    ) {
        let mutated = mutate(render(&spec).as_bytes(), &flips, cut, &insert);
        match Offer::parse(&mutated, &limits) {
            Ok(offer) => {
                prop_assert!(mutated.len() <= limits.max_bytes);
                prop_assert!(offer_is_bounded(&offer, &limits));
            }
            Err(SdpError::TooLarge { len, max }) => {
                prop_assert_eq!(len, mutated.len());
                prop_assert_eq!(max, limits.max_bytes);
            }
            Err(_) => {}
        }
    }

    #[test]
    fn sdp_line_and_size_limits_are_enforced(spec in offer_spec(), max_bytes in 1usize..2000, max_lines in 1usize..40) {
        let text = render(&spec);
        let limits = SdpLimits { max_bytes, max_lines, ..SdpLimits::default() };
        let parsed = Offer::parse(text.as_bytes(), &limits);
        if text.len() > max_bytes {
            prop_assert_eq!(parsed.map(drop), Err(SdpError::TooLarge { len: text.len(), max: max_bytes }));
        } else if text.lines().count() > max_lines {
            let refused = matches!(
                parsed,
                Err(SdpError::TooManyLines { .. } | SdpError::LineTooLong { .. })
            );
            prop_assert!(refused);
        }
    }

    #[test]
    fn answers_round_trip_through_the_offer_parser(
        ufrag in ice_text(ICE_UFRAG_LEN.0, ICE_UFRAG_LEN.1),
        pwd in ice_text(ICE_PWD_LEN.0, ICE_PWD_LEN.1),
        fingerprint in any::<[u8; 32]>(),
        identity in "[A-Za-z0-9+/=]{1,300}",
        mid in "[A-Za-z0-9]{1,32}",
        session_id in any::<u64>(),
        candidates in answer_candidates(),
    ) {
        let ice = IceCredentials { ufrag: ufrag.clone(), pwd: pwd.clone() };
        let answer = Answer {
            session_id,
            ice: &ice,
            fingerprint: Fingerprint(fingerprint),
            identity: &identity,
            mid: &mid,
            candidates: &candidates,
        };
        let sdp = answer.to_sdp().unwrap();
        prop_assert_eq!(
            Offer::parse(sdp.as_bytes(), &SdpLimits::default()).map(drop),
            Err(SdpError::ActiveSetup)
        );
        let limits = SdpLimits { max_candidates: 16, ..SdpLimits::default() };
        let offer = Offer::parse(
            sdp.replace("a=setup:active", "a=setup:actpass").as_bytes(),
            &limits,
        )
        .unwrap();
        prop_assert_eq!(offer.ice_ufrag, ufrag);
        prop_assert_eq!(offer.ice_pwd, pwd);
        prop_assert_eq!(offer.fingerprint, Fingerprint(fingerprint));
        prop_assert_eq!(offer.mid, mid);
        prop_assert_eq!(offer.identity, Some(identity));
        prop_assert_eq!(offer.sctp_port, SCTP_PORT);
        prop_assert_eq!(offer.candidates, candidates);
        prop_assert_eq!(offer.ignored_candidates, 0);
    }

    #[test]
    fn answers_refuse_invalid_local_values(
        ufrag in "\\PC{0,80}",
        pwd in "\\PC{0,140}",
        mid in "\\PC{0,40}",
        identity in "\\PC{0,40}",
        candidates in answer_candidates(),
    ) {
        let ice = IceCredentials { ufrag: ufrag.clone(), pwd: pwd.clone() };
        let answer = Answer {
            session_id: 1,
            ice: &ice,
            fingerprint: Fingerprint([0; 32]),
            identity: &identity,
            mid: &mid,
            candidates: &candidates,
        };
        let ice_ok = |s: &str, (min, max): (usize, usize)| {
            (min..=max).contains(&s.len())
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        };
        let valid = ice_ok(&ufrag, ICE_UFRAG_LEN)
            && ice_ok(&pwd, ICE_PWD_LEN)
            && !mid.is_empty()
            && mid.len() <= MAX_MID_LEN
            && mid.bytes().all(|b| b.is_ascii_alphanumeric())
            && !identity.is_empty()
            && identity.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
        prop_assert_eq!(answer.to_sdp().is_ok(), valid);
    }
}

fn stun_message(
    message_type: u16,
    transaction: [u8; TRANSACTION_LEN],
    attributes: &[(u16, Vec<u8>)],
) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, value) in attributes {
        body.extend_from_slice(&kind.to_be_bytes());
        body.extend_from_slice(&(value.len() as u16).to_be_bytes());
        body.extend_from_slice(value);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    let mut out = message_type.to_be_bytes().to_vec();
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(&MAGIC_COOKIE);
    out.extend_from_slice(&transaction);
    out.extend_from_slice(&body);
    out
}

fn xor_mapped(addr: SocketAddr, transaction: &[u8; TRANSACTION_LEN]) -> Vec<u8> {
    let mut key = [0u8; 16];
    key[..4].copy_from_slice(&MAGIC_COOKIE);
    key[4..].copy_from_slice(transaction);
    let port = addr.port() ^ 0x2112;
    let mut out = vec![0, if addr.is_ipv4() { 1 } else { 2 }];
    out.extend_from_slice(&port.to_be_bytes());
    let octets: Vec<u8> = match addr.ip() {
        IpAddr::V4(v) => v.octets().to_vec(),
        IpAddr::V6(v) => v.octets().to_vec(),
    };
    out.extend(octets.iter().zip(key).map(|(o, k)| o ^ k));
    out
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn stun_messages_round_trip(
        class in prop::sample::select(vec![(0x0001u16, Class::Request), (0x0101, Class::Success), (0x0111, Class::Error)]),
        transaction in any::<[u8; TRANSACTION_LEN]>(),
        username in proptest::option::of(prop::collection::vec(any::<u8>(), 1..=MAX_USERNAME_LEN)),
        mapped in proptest::option::of((any::<IpAddr>(), any::<u16>())),
        unknown in prop::collection::vec((0x8000u16..0x8100, blob(10)), 0..3),
    ) {
        let (message_type, class) = class;
        let mapped = mapped.map(|(ip, port)| SocketAddr::new(ip, port));
        let mut attributes: Vec<(u16, Vec<u8>)> = unknown;
        if let Some(u) = &username {
            attributes.insert(0, (0x0006, u.clone()));
        }
        if let Some(m) = mapped {
            attributes.push((0x0020, xor_mapped(m, &transaction)));
        }
        let datagram = stun_message(message_type, transaction, &attributes);
        let info = stun::inspect(&datagram);
        if class == Class::Request && username.is_none() {
            prop_assert!(info.is_none());
        } else if datagram.len() > stun::HEADER_LEN + stun::MAX_BODY_LEN {
            prop_assert!(info.is_none());
        } else {
            let info = info.unwrap();
            prop_assert_eq!(info.class, class);
            prop_assert_eq!(info.transaction, transaction);
            prop_assert_eq!(info.username, username.as_deref());
            prop_assert_eq!(info.mapped, mapped);
        }
    }

    #[test]
    fn stun_inspect_of_arbitrary_datagrams_respects_its_bounds(data in blob(1600)) {
        if let Some(info) = stun::inspect(&data) {
            prop_assert!(data.len() >= stun::HEADER_LEN && data.len() <= stun::MAX_DATAGRAM);
            prop_assert!(info.username.is_none_or(|u| !u.is_empty() && u.len() <= MAX_USERNAME_LEN));
        }
        let _ = stun::kind(&data);
    }

    #[test]
    fn stun_inspect_of_mutated_messages_never_panics(
        transaction in any::<[u8; TRANSACTION_LEN]>(),
        username in prop::collection::vec(any::<u8>(), 1..40),
        mapped in (any::<IpAddr>(), any::<u16>()),
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(4),
    ) {
        let addr = SocketAddr::new(mapped.0, mapped.1);
        let datagram = stun_message(
            0x0001,
            transaction,
            &[(0x0006, username), (0x0020, xor_mapped(addr, &transaction))],
        );
        let mutated = mutate(&datagram, &flips, cut, &insert);
        if let Some(info) = stun::inspect(&mutated) {
            prop_assert!(info.username.is_none_or(|u| u.len() <= MAX_USERNAME_LEN));
        }
    }
}

fn proxy_v2_header(source: IpAddr, command: u8, transport: u8, tlvs: &[u8]) -> Vec<u8> {
    let (family, mut block) = match source {
        IpAddr::V4(v4) => (
            0x10,
            [v4.octets().to_vec(), vec![192, 0, 2, 1, 1, 2, 3, 4]].concat(),
        ),
        IpAddr::V6(v6) => (
            0x20,
            [
                v6.octets().to_vec(),
                Ipv6Addr::LOCALHOST.octets().to_vec(),
                vec![1, 2, 3, 4],
            ]
            .concat(),
        ),
    };
    block.extend_from_slice(tlvs);
    let mut out = PROXY_V2_SIGNATURE.to_vec();
    out.push(0x20 | command);
    out.push(family | transport);
    out.extend_from_slice(&u16::try_from(block.len()).unwrap().to_be_bytes());
    out.extend_from_slice(&block);
    out
}

fn bounded_progress(data: &[u8]) -> Result<(), TestCaseError> {
    match parse_proxy_v2(data) {
        Ok(ProxyProgress::Complete { len, source }) => {
            prop_assert!(
                len >= PROXY_V2_FIXED_LEN && len <= data.len() && len <= MAX_PROXY_V2_HEADER
            );
            prop_assert!(data.starts_with(&PROXY_V2_SIGNATURE));
            if let ProxySource::Client(ip) = source {
                prop_assert_eq!(ip, ip.to_canonical());
            }
        }
        Ok(ProxyProgress::NeedMore) => prop_assert!(data.len() < MAX_PROXY_V2_HEADER),
        Ok(ProxyProgress::Absent) => {
            let seen = data.len().min(PROXY_V2_SIGNATURE.len());
            prop_assert_ne!(&data[..seen], &PROXY_V2_SIGNATURE[..seen]);
        }
        Err(_) => prop_assert!(data.len() >= PROXY_V2_FIXED_LEN),
    }
    Ok(())
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn proxy_v2_parse_of_arbitrary_bytes_stays_within_its_bounds(data in blob(1200), signed in any::<bool>()) {
        let data = if signed { [PROXY_V2_SIGNATURE.to_vec(), data].concat() } else { data };
        bounded_progress(&data)?;
    }

    #[test]
    fn proxy_v2_headers_round_trip_and_prefixes_need_more(
        source in any::<IpAddr>(),
        transport in 0u8..=2,
        tlvs in blob(200),
        trailing in blob(64),
    ) {
        let header = proxy_v2_header(source, 1, transport, &tlvs);
        let whole = [header.clone(), trailing].concat();
        prop_assert_eq!(
            parse_proxy_v2(&whole),
            Ok(ProxyProgress::Complete { source: ProxySource::Client(source.to_canonical()), len: header.len() })
        );
        for cut in 0..header.len() {
            prop_assert_eq!(parse_proxy_v2(&header[..cut]), Ok(ProxyProgress::NeedMore));
        }
        let local = proxy_v2_header(source, 0, transport, &tlvs);
        prop_assert_eq!(
            parse_proxy_v2(&local),
            Ok(ProxyProgress::Complete { source: ProxySource::Unknown, len: local.len() })
        );
    }

    #[test]
    fn proxy_v2_mutated_headers_stay_within_their_bounds(
        source in any::<IpAddr>(),
        tlvs in blob(40),
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(4),
    ) {
        let header = proxy_v2_header(source, 1, 1, &tlvs);
        bounded_progress(&mutate(&header, &flips, cut, &insert))?;
    }

    #[test]
    fn forwarded_for_returns_the_last_hop(
        hops in prop::collection::vec(any::<IpAddr>(), 1..6),
        pad in "[ \t]{0,2}",
        port in prop::option::of(any::<u16>()),
    ) {
        let mut rendered: Vec<String> = hops.iter().map(ToString::to_string).collect();
        let last = *hops.last().unwrap();
        if let Some(port) = port {
            *rendered.last_mut().unwrap() = SocketAddr::new(last, port).to_string();
        }
        let value = rendered.join(&format!(",{pad}"));
        prop_assert_eq!(last_forwarded_address(value.as_bytes()), Some(last.to_canonical()));
        let request = format!("GET /v1/join HTTP/1.1\r\nX-Forwarded-For: forged\r\nX-Forwarded-For: {value}\r\n\r\n");
        let mut parser = RequestParser::new(HttpLimits::default());
        prop_assert_eq!(parser.feed(request.as_bytes()), Ok(Progress::Complete(Request::Status)));
        prop_assert_eq!(parser.forwarded_for(), Forwarded::Client(last.to_canonical()));
    }

    #[test]
    fn forwarded_for_of_arbitrary_values_never_panics(data in blob(200)) {
        if let Some(ip) = last_forwarded_address(&data) {
            let last = data.rsplit(|&b| b == b',').next().unwrap().trim_ascii();
            prop_assert!(!last.is_empty() && last.len() <= MAX_FORWARDED_ADDRESS_LEN);
            prop_assert_eq!(ip, ip.to_canonical());
        }
    }

    #[test]
    fn cidr_matching_agrees_with_masking(network in any::<u32>(), prefix in 0u8..=32, probe in any::<u32>()) {
        let cidr = Cidr::new(IpAddr::V4(Ipv4Addr::from(network)), prefix).unwrap();
        let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - u32::from(prefix)) };
        prop_assert_eq!(cidr.contains(IpAddr::V4(Ipv4Addr::from(probe))), network & mask == probe & mask);
        prop_assert!(cidr.contains(cidr.network()));
        prop_assert!(cidr.contains(IpAddr::V6(Ipv4Addr::from(network).to_ipv6_mapped())));
        prop_assert_eq!(cidr.to_string().parse::<Cidr>(), Ok(cidr));
    }

    #[test]
    fn cidr_v6_matching_agrees_with_masking(network in any::<u128>(), prefix in 0u8..=128, probe in any::<u128>()) {
        let address = Ipv6Addr::from(network);
        prop_assume!(address.to_ipv4_mapped().is_none());
        let cidr = Cidr::new(IpAddr::V6(address), prefix).unwrap();
        let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - u32::from(prefix)) };
        let probe = Ipv6Addr::from(probe);
        prop_assume!(probe.to_ipv4_mapped().is_none());
        prop_assert_eq!(cidr.contains(IpAddr::V6(probe)), network & mask == probe.to_bits() & mask);
    }

    #[test]
    fn trusted_proxy_lists_of_arbitrary_text_stay_bounded(text in "[0-9a-f:./, ]{0,300}") {
        if let Ok(list) = TrustedProxies::parse(&text, ForwardingHeader::XForwardedFor) {
            prop_assert!(list.ranges().len() <= MAX_TRUSTED_PROXIES);
            for range in list.ranges() {
                prop_assert!(range.contains(range.network()));
            }
        }
    }
}
