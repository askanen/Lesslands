#![forbid(unsafe_code)]

use lesslands_net::nethernet::http::{
    HttpError, HttpLimits, MAX_CONTENT_LENGTH_DIGITS, MAX_HEADER_BLOCK, MAX_HEADER_LINE,
    MAX_HEADERS, MAX_REQUEST_LINE, Progress, Request, RequestParser,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

fn network_id(rng: &mut Rng) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefABCDEF_-";
    let len = match rng.below(10) {
        0 => 0,
        1 => 65 + rng.below(10),
        _ => 1 + rng.below(30),
    };
    let mut id: String = (0..len)
        .map(|_| char::from(ALPHABET[rng.below(ALPHABET.len())]))
        .collect();
    if rng.chance(5) {
        id.push(['.', '%', '~', '/', 'é'][rng.below(5)]);
    }
    id
}

fn request(rng: &mut Rng) -> Vec<u8> {
    let join = rng.chance(60);
    let method = if rng.chance(90) {
        if join { "POST" } else { "GET" }
    } else {
        rng.pick(&[
            "GET",
            "POST",
            "get",
            "PUT",
            "HEAD",
            "OPTIONS",
            "P\u{c9}ST",
            "G(T",
        ])
    };
    let mut path = if join {
        format!("/v1/join/{}", network_id(rng))
    } else {
        "/v1/join".to_string()
    };
    if rng.chance(5) {
        path = rng
            .pick(&[
                "/",
                "/v1",
                "/v1/join/",
                "/V1/join",
                "*",
                "http://h/v1/join",
                "/v1/join%2f",
            ])
            .to_string();
    }
    if rng.chance(4) {
        path.push_str("?x=1");
    }
    let version = if rng.chance(92) {
        rng.pick(&["HTTP/1.1", "HTTP/1.0"])
    } else {
        rng.pick(&["HTTP/2.0", "http/1.1", "HTTP/1.10", "HTTP/0.9", "HTTP/1"])
    };
    let sep = if rng.chance(97) {
        " "
    } else {
        rng.pick(&["  ", "\t"])
    };
    let mut out = Vec::new();
    if rng.chance(2) {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("{method}{sep}{path}{sep}{version}\r\n").as_bytes());

    let body_len = if join || rng.chance(10) {
        if rng.chance(5) { 0 } else { 1 + rng.below(300) }
    } else {
        0
    };
    let mut headers: Vec<String> = Vec::new();
    for _ in 0..rng.below(6) {
        headers.push(
            rng.pick(&[
                "Host: example.org:7551",
                "User-Agent: libhttpclient/1.0.0.0",
                "Accept: */*",
                "Content-Type: application/sdp",
                "Authorization: Bearer abc.def.ghi",
                "X-Empty:",
                "X-Spaces:    padded value   ",
                "X-Tab:\tvalue",
                "Connection: close",
                "X-Weird-Token!#$%&'*+-.^_`|~: ok",
            ])
            .to_string(),
        );
    }
    if body_len > 0 || rng.chance(30) {
        let value = if rng.chance(90) {
            body_len.to_string()
        } else {
            rng.pick(&[
                "+5",
                "5 5",
                "0x10",
                "",
                "-1",
                "00000000005",
                "5,5",
                " 7",
                "99999999",
            ])
            .to_string()
        };
        let name = rng.pick(&["Content-Length", "content-length", "CONTENT-LENGTH"]);
        let at = rng.below(headers.len() + 1);
        headers.insert(at, format!("{name}: {value}"));
        if rng.chance(3) {
            headers.push(format!("Content-Length: {value}"));
        }
    }
    if rng.chance(3) {
        headers.push("Transfer-Encoding: chunked".to_string());
    }
    if rng.chance(3) {
        headers.push("X-Obs: caf\u{e9}".to_string());
    }
    if rng.chance(2) {
        headers.push(" folded continuation".to_string());
    }
    if rng.chance(2) {
        headers.push("Bad Name: x".to_string());
    }
    if rng.chance(2) {
        for i in 0..MAX_HEADERS {
            headers.push(format!("X-Pad-{i}: {i}"));
        }
    }
    if rng.chance(2) {
        headers.push(format!("X-Long: {}", "a".repeat(MAX_HEADER_LINE)));
    }
    for h in headers {
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(if rng.chance(98) { b"\r\n" } else { b"\n" });
    }
    out.extend_from_slice(b"\r\n");
    out.extend((0..body_len).map(|_| b'a' + rng.below(26) as u8));
    if rng.chance(2) {
        out.extend_from_slice(b"GET /v1/join HTTP/1.1\r\n\r\n");
    }
    out
}

fn mutate(rng: &mut Rng, input: &mut Vec<u8>) {
    const NOISE: &[u8] = b"\r\n \t:/?%\x00\x7f\x80\xff\x16aZ0";
    for _ in 0..rng.below(3) + 1 {
        if input.is_empty() {
            return;
        }
        let at = rng.below(input.len());
        match rng.below(3) {
            0 => {
                input.remove(at);
            }
            1 => input[at] = NOISE[rng.below(NOISE.len())],
            _ => input.insert(at, NOISE[rng.below(NOISE.len())]),
        }
    }
}

fn ours(input: &[u8], split: Option<usize>) -> Result<Progress, HttpError> {
    let mut parser = RequestParser::new(HttpLimits::default());
    match split {
        Some(at) if at < input.len() => {
            let (a, b) = input.split_at(at);
            match parser.feed(a)? {
                Progress::NeedMore => parser.feed(b),
                done => Ok(done),
            }
        }
        _ => parser.feed(input),
    }
}

struct Theirs<'a> {
    method: String,
    path: String,
    version: u8,
    headers: Vec<(String, &'a [u8])>,
    head_len: usize,
}

enum Oracle<'a> {
    Complete(Theirs<'a>),
    Partial,
    Invalid,
}

fn theirs(input: &[u8]) -> Oracle<'_> {
    let mut storage = [httparse::EMPTY_HEADER; 128];
    let mut req = httparse::Request::new(&mut storage);
    match req.parse(input) {
        Ok(httparse::Status::Complete(head_len)) => Oracle::Complete(Theirs {
            method: req.method.unwrap_or_default().to_string(),
            path: req.path.unwrap_or_default().to_string(),
            version: req.version.unwrap_or(9),
            headers: req
                .headers
                .iter()
                .map(|h| (h.name.to_ascii_lowercase(), h.value))
                .collect(),
            head_len,
        }),
        Ok(httparse::Status::Partial) => Oracle::Partial,
        Err(_) => Oracle::Invalid,
    }
}

fn header_lines(input: &[u8], head_len: usize) -> impl Iterator<Item = &[u8]> {
    input
        .get(..head_len)
        .unwrap_or_default()
        .split(|&b| b == b'\n')
        .skip(1)
}

fn valid_route(method: &str, target: &str) -> bool {
    let path = target.split('?').next().unwrap_or_default();
    match path.strip_prefix("/v1/join/") {
        Some(id) => {
            method == "POST"
                && (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        }
        None => method == "GET" && path == "/v1/join",
    }
}

fn justified(err: &HttpError, input: &[u8], t: &Theirs<'_>) -> bool {
    let request_line = input
        .split(|&b| b == b'\n')
        .next()
        .unwrap_or_default()
        .strip_suffix(b"\r")
        .unwrap_or_default();
    let lengths: Vec<&[u8]> = t
        .headers
        .iter()
        .filter(|(n, _)| n == "content-length")
        .map(|(_, v)| *v)
        .collect();
    let declared = lengths
        .first()
        .and_then(|v| std::str::from_utf8(v.trim_ascii()).ok())
        .and_then(|v| v.parse::<usize>().ok());
    match err {
        HttpError::NotFound | HttpError::MethodNotAllowed { .. } | HttpError::InvalidNetworkId => {
            !valid_route(&t.method, &t.path)
        }
        HttpError::RequestLineTooLong => request_line.len() > MAX_REQUEST_LINE,
        HttpError::HeaderLineTooLong => {
            header_lines(input, t.head_len).any(|l| l.len() > MAX_HEADER_LINE + 1)
        }
        HttpError::TooManyHeaders => t.headers.len() > MAX_HEADERS,
        HttpError::HeaderBlockTooLarge => t.head_len > MAX_HEADER_BLOCK,
        HttpError::BadLineEnding => {
            input.starts_with(b"\r\n")
                || input.starts_with(b"\n")
                || input
                    .get(..t.head_len)
                    .unwrap_or_default()
                    .windows(2)
                    .enumerate()
                    .any(|(i, w)| w[1] == b'\n' && w[0] != b'\r' || (i == 0 && w[0] == b'\n'))
        }
        HttpError::InvalidByte => {
            t.headers.iter().any(|(_, v)| v.iter().any(|&b| b >= 0x80))
                || request_line.iter().any(|&b| b >= 0x80)
        }
        HttpError::MalformedRequestLine => {
            input.starts_with(b"\r\n")
                || input.starts_with(b"\n")
                || request_line.contains(&b'\t')
                || !t.path.starts_with('/')
        }
        HttpError::UnsupportedVersion => t.version > 1,
        HttpError::TransferEncoding => t.headers.iter().any(|(n, _)| n == "transfer-encoding"),
        HttpError::DuplicateContentLength => lengths.len() > 1,
        HttpError::InvalidContentLength => lengths.iter().any(|v| {
            let v = v.trim_ascii();
            v.is_empty() || v.len() > MAX_CONTENT_LENGTH_DIGITS || !v.iter().all(u8::is_ascii_digit)
        }),
        HttpError::MissingContentLength => lengths.is_empty(),
        HttpError::EmptyBody => declared == Some(0),
        HttpError::BodyNotAllowed => declared.is_some_and(|n| n > 0),
        HttpError::BodyTooLarge { .. } => declared.is_some_and(|n| n > 32 * 1024),
        HttpError::Pipelined => {
            declared.map_or(input.len() > t.head_len, |n| input.len() > t.head_len + n)
        }
        HttpError::TlsClientHello => input.first() == Some(&0x16),
        HttpError::MalformedHeader | HttpError::ObsoleteLineFolding | HttpError::Closed => false,
    }
}

#[derive(Default, Debug)]
struct Tally {
    both_complete: usize,
    both_reject: usize,
    ours_stricter: usize,
    ours_waits_on_invalid: usize,
}

fn check(input: &[u8], split: Option<usize>, tally: &mut Tally) {
    let shown = String::from_utf8_lossy(input);
    let oracle = theirs(input);
    match (ours(input, split), oracle) {
        (Ok(Progress::Complete(req)), Oracle::Complete(t)) => {
            let declared = t
                .headers
                .iter()
                .find(|(n, _)| n == "content-length")
                .and_then(|(_, v)| std::str::from_utf8(v.trim_ascii()).ok())
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            assert_eq!(t.head_len + declared, input.len(), "{shown:?}");
            let path = t.path.split('?').next().unwrap_or_default();
            match req {
                Request::Status => {
                    assert_eq!((t.method.as_str(), path), ("GET", "/v1/join"));
                }
                Request::Join { network_id, offer } => {
                    assert_eq!(t.method, "POST", "{shown:?}");
                    assert_eq!(path, format!("/v1/join/{}", network_id.as_str()));
                    assert_eq!(offer.as_slice(), &input[t.head_len..], "{shown:?}");
                }
            }
            tally.both_complete += 1;
        }
        (Ok(Progress::Complete(req)), _) => {
            panic!("ours completes {req:?} where httparse does not: {shown:?}")
        }
        (Ok(Progress::NeedMore), Oracle::Complete(t)) => {
            let declared = t
                .headers
                .iter()
                .find(|(n, _)| n == "content-length")
                .and_then(|(_, v)| std::str::from_utf8(v.trim_ascii()).ok())
                .and_then(|v| v.parse::<usize>().ok());
            assert!(
                declared.is_some_and(|n| input.len() < t.head_len + n),
                "ours waits for more on a complete request: {shown:?}"
            );
        }
        (Ok(Progress::NeedMore), Oracle::Partial) => {}
        (Ok(Progress::NeedMore), Oracle::Invalid) => {
            let mut more = input.to_vec();
            more.extend_from_slice(b"\r\n\r\n");
            more.extend_from_slice(&[b'x'; 40_000]);
            let later = ours(&more, None);
            assert!(
                later.is_err() && later != Err(HttpError::Pipelined),
                "ours accepted a head httparse rejects ({later:?}): {shown:?}"
            );
            tally.ours_waits_on_invalid += 1;
        }
        (Err(_), Oracle::Invalid | Oracle::Partial) => tally.both_reject += 1,
        (Err(e), Oracle::Complete(t)) => {
            assert!(
                justified(&e, input, &t),
                "ours rejects a request httparse accepts with {e:?}: {shown:?}"
            );
            tally.ours_stricter += 1;
        }
    }
}

#[test]
fn generated_requests_agree_with_httparse() {
    let mut rng = Rng(0x477_0001);
    let mut tally = Tally::default();
    for _ in 0..20_000 {
        let input = request(&mut rng);
        let split = rng.chance(50).then(|| rng.below(input.len() + 1));
        check(&input, split, &mut tally);
    }
    assert!(
        tally.both_complete > 5000 && tally.ours_stricter > 1000,
        "{tally:?}"
    );
}

#[test]
fn mutated_requests_agree_with_httparse() {
    let mut rng = Rng(0x477_0002);
    let mut tally = Tally::default();
    for _ in 0..40_000 {
        let mut input = request(&mut rng);
        mutate(&mut rng, &mut input);
        check(&input, None, &mut tally);
    }
    assert!(tally.both_reject > 5000, "{tally:?}");
}

#[test]
fn prefixes_of_accepted_requests_wait_for_more() {
    let mut rng = Rng(0x477_0003);
    let mut checked = 0;
    for _ in 0..5000 {
        let input = request(&mut rng);
        if !matches!(ours(&input, None), Ok(Progress::Complete(_))) {
            continue;
        }
        let cut = rng.below(input.len());
        let prefix = &input[..cut];
        assert_eq!(ours(prefix, None), Ok(Progress::NeedMore), "{cut}");
        let head_done = matches!(theirs(prefix), Oracle::Complete(_));
        let head_len = match theirs(&input) {
            Oracle::Complete(t) => t.head_len,
            _ => panic!("httparse rejects an accepted request"),
        };
        assert_eq!(head_done, cut >= head_len);
        checked += 1;
    }
    assert!(checked > 1000);
}
