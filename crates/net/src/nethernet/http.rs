use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use super::json;
use super::proxy;

pub const MAX_REQUEST_LINE: usize = 256;
pub const MAX_HEADER_LINE: usize = 1024;
pub const MAX_HEADERS: usize = 32;
pub const MAX_HEADER_BLOCK: usize = 4096;
pub const DEFAULT_MAX_BODY: usize = 32 * 1024;
pub const MAX_BODY_CEILING: usize = 1024 * 1024;
pub const MAX_CONTENT_LENGTH_DIGITS: usize = 7;
pub const MAX_NETWORK_ID_LEN: usize = 64;
pub const FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(2);
pub const HEADER_TIMEOUT: Duration = Duration::from_secs(5);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub const TLS_HANDSHAKE_RECORD: u8 = 0x16;
pub const TLS_HANDSHAKE_FAILURE_ALERT: [u8; 7] = [0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28];

const STATUS_PATH: &[u8] = b"/v1/join";
const JOIN_PREFIX: &[u8] = b"/v1/join/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpLimits {
    pub max_body: usize,
}

impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            max_body: DEFAULT_MAX_BODY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetworkId(String);

impl NetworkId {
    pub fn parse(raw: &[u8]) -> Result<Self, HttpError> {
        let valid = !raw.is_empty()
            && raw.len() <= MAX_NETWORK_ID_LEN
            && raw
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !valid {
            return Err(HttpError::InvalidNetworkId);
        }
        String::from_utf8(raw.to_vec())
            .map(Self)
            .map_err(|_| HttpError::InvalidNetworkId)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NetworkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Status,
    Join {
        network_id: NetworkId,
        offer: Vec<u8>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forwarded {
    Absent,
    Client(IpAddr),
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    NeedMore,
    Complete(Request),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusCode {
    Ok,
    BadRequest,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    LengthRequired,
    PayloadTooLarge,
    TooManyRequests,
    HeaderFieldsTooLarge,
    InternalServerError,
    NotImplemented,
    ServiceUnavailable,
    VersionNotSupported,
}

impl StatusCode {
    pub fn code(self) -> u16 {
        match self {
            Self::Ok => 200,
            Self::BadRequest => 400,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::LengthRequired => 411,
            Self::PayloadTooLarge => 413,
            Self::TooManyRequests => 429,
            Self::HeaderFieldsTooLarge => 431,
            Self::InternalServerError => 500,
            Self::NotImplemented => 501,
            Self::ServiceUnavailable => 503,
            Self::VersionNotSupported => 505,
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::BadRequest => "Bad Request",
            Self::Forbidden => "Forbidden",
            Self::NotFound => "Not Found",
            Self::MethodNotAllowed => "Method Not Allowed",
            Self::LengthRequired => "Length Required",
            Self::PayloadTooLarge => "Content Too Large",
            Self::TooManyRequests => "Too Many Requests",
            Self::HeaderFieldsTooLarge => "Request Header Fields Too Large",
            Self::InternalServerError => "Internal Server Error",
            Self::NotImplemented => "Not Implemented",
            Self::ServiceUnavailable => "Service Unavailable",
            Self::VersionNotSupported => "HTTP Version Not Supported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    TlsClientHello,
    RequestLineTooLong,
    HeaderLineTooLong,
    TooManyHeaders,
    HeaderBlockTooLarge,
    BadLineEnding,
    InvalidByte,
    MalformedRequestLine,
    UnsupportedVersion,
    NotFound,
    MethodNotAllowed { allowed: Method },
    InvalidNetworkId,
    MalformedHeader,
    ObsoleteLineFolding,
    TransferEncoding,
    DuplicateContentLength,
    InvalidContentLength,
    MissingContentLength,
    BodyNotAllowed,
    EmptyBody,
    BodyTooLarge { len: usize, max: usize },
    Pipelined,
    Closed,
}

impl HttpError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NotFound,
            Self::MethodNotAllowed { .. } => StatusCode::MethodNotAllowed,
            Self::RequestLineTooLong
            | Self::HeaderLineTooLong
            | Self::TooManyHeaders
            | Self::HeaderBlockTooLarge => StatusCode::HeaderFieldsTooLarge,
            Self::UnsupportedVersion => StatusCode::VersionNotSupported,
            Self::TransferEncoding => StatusCode::NotImplemented,
            Self::MissingContentLength => StatusCode::LengthRequired,
            Self::BodyTooLarge { .. } => StatusCode::PayloadTooLarge,
            _ => StatusCode::BadRequest,
        }
    }

    pub fn is_strike(&self) -> bool {
        !matches!(
            self,
            Self::TlsClientHello | Self::NotFound | Self::MethodNotAllowed { .. } | Self::Closed
        )
    }

    pub fn response(&self) -> Option<Vec<u8>> {
        match self {
            Self::TlsClientHello => Some(TLS_HANDSHAKE_FAILURE_ALERT.to_vec()),
            Self::Closed => None,
            Self::MethodNotAllowed { allowed } => Some(write_response(
                StatusCode::MethodNotAllowed,
                Some(allowed.as_str()),
                None,
                b"",
            )),
            other => Some(error_response(other.status())),
        }
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TlsClientHello => f.write_str("TLS client hello on plain HTTP"),
            Self::RequestLineTooLong => f.write_str("request line too long"),
            Self::HeaderLineTooLong => f.write_str("header line too long"),
            Self::TooManyHeaders => f.write_str("too many headers"),
            Self::HeaderBlockTooLarge => f.write_str("header block too large"),
            Self::BadLineEnding => f.write_str("line not terminated by CRLF"),
            Self::InvalidByte => f.write_str("invalid byte"),
            Self::MalformedRequestLine => f.write_str("malformed request line"),
            Self::UnsupportedVersion => f.write_str("unsupported HTTP version"),
            Self::NotFound => f.write_str("unknown path"),
            Self::MethodNotAllowed { allowed } => {
                write!(f, "method not allowed, expected {}", allowed.as_str())
            }
            Self::InvalidNetworkId => f.write_str("invalid network id"),
            Self::MalformedHeader => f.write_str("malformed header"),
            Self::ObsoleteLineFolding => f.write_str("obsolete line folding"),
            Self::TransferEncoding => f.write_str("transfer-encoding not supported"),
            Self::DuplicateContentLength => f.write_str("duplicate content-length"),
            Self::InvalidContentLength => f.write_str("invalid content-length"),
            Self::MissingContentLength => f.write_str("missing content-length"),
            Self::BodyNotAllowed => f.write_str("body not allowed"),
            Self::EmptyBody => f.write_str("empty body"),
            Self::BodyTooLarge { len, max } => write!(f, "body of {len} bytes exceeds {max}"),
            Self::Pipelined => f.write_str("bytes after the request"),
            Self::Closed => f.write_str("parser already finished"),
        }
    }
}

impl std::error::Error for HttpError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    RequestLine,
    Headers,
    Body,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Status,
    Join(NetworkId),
}

#[derive(Debug)]
pub struct RequestParser {
    max_body: usize,
    state: State,
    line: Vec<u8>,
    header_bytes: usize,
    header_count: usize,
    headers_done: bool,
    forwarded: Forwarded,
    target: Option<Target>,
    content_length: Option<usize>,
    body: Vec<u8>,
}

impl RequestParser {
    pub fn new(limits: HttpLimits) -> Self {
        Self {
            max_body: limits.max_body.min(MAX_BODY_CEILING),
            state: State::RequestLine,
            line: Vec::new(),
            header_bytes: 0,
            header_count: 0,
            headers_done: false,
            forwarded: Forwarded::Absent,
            target: None,
            content_length: None,
            body: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn retained(&self) -> (usize, usize, usize) {
        (self.line.len(), self.body.len(), self.header_count)
    }

    pub fn headers_complete(&self) -> bool {
        self.headers_done
    }

    pub fn forwarded_for(&self) -> Forwarded {
        if self.headers_done {
            self.forwarded
        } else {
            Forwarded::Absent
        }
    }

    pub fn feed(&mut self, input: &[u8]) -> Result<Progress, HttpError> {
        let result = self.advance(input);
        if result.is_err() && self.state != State::Done {
            self.state = State::Failed;
            self.line = Vec::new();
            self.body = Vec::new();
        }
        result
    }

    fn advance(&mut self, mut input: &[u8]) -> Result<Progress, HttpError> {
        loop {
            match self.state {
                State::Failed => return Err(HttpError::Closed),
                State::Done => {
                    return Err(if input.is_empty() {
                        HttpError::Closed
                    } else {
                        HttpError::Pipelined
                    });
                }
                State::RequestLine | State::Headers => {
                    if input.is_empty() {
                        return Ok(Progress::NeedMore);
                    }
                    if self.state == State::RequestLine
                        && self.line.is_empty()
                        && input.first() == Some(&TLS_HANDSHAKE_RECORD)
                    {
                        return Err(HttpError::TlsClientHello);
                    }
                    let Some(line_len) = self.take_line(&mut input)? else {
                        return Ok(Progress::NeedMore);
                    };
                    let line = std::mem::take(&mut self.line);
                    let content = line_content(&line)?;
                    if self.state == State::RequestLine {
                        self.target = Some(parse_request_line(content)?);
                        self.state = State::Headers;
                    } else {
                        self.header_bytes = self.header_bytes.saturating_add(line_len);
                        if self.header_bytes > MAX_HEADER_BLOCK {
                            return Err(HttpError::HeaderBlockTooLarge);
                        }
                        if content.is_empty() {
                            self.headers_done = true;
                            if let Some(request) = self.end_of_headers()? {
                                return self.complete(request, input);
                            }
                        } else {
                            self.header(content)?;
                        }
                    }
                    self.line = line;
                    self.line.clear();
                }
                State::Body => {
                    let expected = self.content_length.unwrap_or(0);
                    let missing = expected.saturating_sub(self.body.len());
                    let (chunk, rest) = input.split_at(missing.min(input.len()));
                    self.body.extend_from_slice(chunk);
                    input = rest;
                    if self.body.len() < expected {
                        return Ok(Progress::NeedMore);
                    }
                    let Some(Target::Join(network_id)) = self.target.take() else {
                        return Err(HttpError::MalformedRequestLine);
                    };
                    let offer = std::mem::take(&mut self.body);
                    return self.complete(Request::Join { network_id, offer }, input);
                }
            }
        }
    }

    fn take_line(&mut self, input: &mut &[u8]) -> Result<Option<usize>, HttpError> {
        let (limit, error) = match self.state {
            State::RequestLine => (MAX_REQUEST_LINE + 2, HttpError::RequestLineTooLong),
            _ => (MAX_HEADER_LINE + 2, HttpError::HeaderLineTooLong),
        };
        let newline = input.iter().position(|&b| b == b'\n');
        let take = newline.map_or(input.len(), |i| i.saturating_add(1));
        if self.line.len().saturating_add(take) > limit {
            return Err(error);
        }
        let (chunk, rest) = input.split_at(take.min(input.len()));
        self.line.extend_from_slice(chunk);
        *input = rest;
        Ok(newline.map(|_| self.line.len()))
    }

    fn header(&mut self, content: &[u8]) -> Result<(), HttpError> {
        if matches!(content.first(), Some(b' ' | b'\t')) {
            return Err(HttpError::ObsoleteLineFolding);
        }
        self.header_count = self.header_count.saturating_add(1);
        if self.header_count > MAX_HEADERS {
            return Err(HttpError::TooManyHeaders);
        }
        let colon = content
            .iter()
            .position(|&b| b == b':')
            .ok_or(HttpError::MalformedHeader)?;
        let (name, value) = content.split_at(colon);
        let value = value.get(1..).unwrap_or_default();
        if name.is_empty() || !name.iter().all(|&b| is_tchar(b)) {
            return Err(HttpError::MalformedHeader);
        }
        if !value
            .iter()
            .all(|&b| b == b' ' || b == b'\t' || (0x21..=0x7E).contains(&b))
        {
            return Err(HttpError::InvalidByte);
        }
        let value = value.trim_ascii();
        if name.eq_ignore_ascii_case(b"transfer-encoding") {
            return Err(HttpError::TransferEncoding);
        }
        if name.eq_ignore_ascii_case(b"x-forwarded-for") {
            self.forwarded =
                proxy::last_forwarded_address(value).map_or(Forwarded::Invalid, Forwarded::Client);
        }
        if name.eq_ignore_ascii_case(b"content-length") {
            if self.content_length.is_some() {
                return Err(HttpError::DuplicateContentLength);
            }
            self.content_length = Some(parse_content_length(value)?);
        }
        Ok(())
    }

    fn end_of_headers(&mut self) -> Result<Option<Request>, HttpError> {
        match self.target {
            Some(Target::Status) => match self.content_length {
                None | Some(0) => Ok(Some(Request::Status)),
                Some(_) => Err(HttpError::BodyNotAllowed),
            },
            Some(Target::Join(_)) => match self.content_length {
                None => Err(HttpError::MissingContentLength),
                Some(0) => Err(HttpError::EmptyBody),
                Some(len) if len > self.max_body => Err(HttpError::BodyTooLarge {
                    len,
                    max: self.max_body,
                }),
                Some(_) => {
                    self.state = State::Body;
                    Ok(None)
                }
            },
            None => Err(HttpError::MalformedRequestLine),
        }
    }

    fn complete(&mut self, request: Request, rest: &[u8]) -> Result<Progress, HttpError> {
        self.state = State::Done;
        self.line = Vec::new();
        if rest.is_empty() {
            Ok(Progress::Complete(request))
        } else {
            Err(HttpError::Pipelined)
        }
    }
}

fn line_content(line: &[u8]) -> Result<&[u8], HttpError> {
    let content = line.strip_suffix(b"\r\n").ok_or(HttpError::BadLineEnding)?;
    if content.contains(&b'\r') {
        return Err(HttpError::BadLineEnding);
    }
    Ok(content)
}

fn parse_request_line(line: &[u8]) -> Result<Target, HttpError> {
    if !line.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
        return Err(HttpError::InvalidByte);
    }
    let mut parts = line.split(|&b| b == b' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HttpError::MalformedRequestLine);
    };
    if method.is_empty() || target.is_empty() {
        return Err(HttpError::MalformedRequestLine);
    }
    if version != b"HTTP/1.1" && version != b"HTTP/1.0" {
        return Err(HttpError::UnsupportedVersion);
    }
    if target.first() != Some(&b'/') {
        return Err(HttpError::MalformedRequestLine);
    }
    let path = target.split(|&b| b == b'?').next().unwrap_or_default();
    let parsed = if path == STATUS_PATH {
        Target::Status
    } else if let Some(id) = path.strip_prefix(JOIN_PREFIX) {
        Target::Join(NetworkId::parse(id)?)
    } else {
        return Err(HttpError::NotFound);
    };
    let allowed = match parsed {
        Target::Status => Method::Get,
        Target::Join(_) => Method::Post,
    };
    if method != allowed.as_str().as_bytes() {
        return Err(HttpError::MethodNotAllowed { allowed });
    }
    Ok(parsed)
}

fn parse_content_length(value: &[u8]) -> Result<usize, HttpError> {
    if value.is_empty()
        || value.len() > MAX_CONTENT_LENGTH_DIGITS
        || !value.iter().all(u8::is_ascii_digit)
    {
        return Err(HttpError::InvalidContentLength);
    }
    Ok(value.iter().fold(0usize, |acc, &d| {
        acc.saturating_mul(10).saturating_add(usize::from(d - b'0'))
    }))
}

fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameType {
    Survival,
    Creative,
    Adventure,
}

impl GameType {
    pub fn id(self) -> u8 {
        match self {
            Self::Survival => 0,
            Self::Creative => 1,
            Self::Adventure => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Motd {
    pub name: String,
    pub protocol: u32,
    pub version: String,
    pub level: String,
    pub players: u32,
    pub max_players: u32,
    pub game_type: GameType,
}

impl Motd {
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(128);
        out.push_str("{\"name\":");
        json::push_string(&mut out, &self.name);
        out.push_str(",\"protocol\":");
        out.push_str(&self.protocol.to_string());
        out.push_str(",\"version\":");
        json::push_string(&mut out, &self.version);
        out.push_str(",\"level\":");
        json::push_string(&mut out, &self.level);
        out.push_str(",\"players\":");
        out.push_str(&self.players.to_string());
        out.push_str(",\"maxPlayers\":");
        out.push_str(&self.max_players.to_string());
        out.push_str(",\"gameType\":");
        out.push_str(&self.game_type.id().to_string());
        out.push('}');
        out
    }
}

pub fn status_response(motd: &Motd) -> Vec<u8> {
    write_response(
        StatusCode::Ok,
        None,
        Some("application/json"),
        motd.to_json().as_bytes(),
    )
}

pub fn answer_response(answer_sdp: &str) -> Vec<u8> {
    write_response(
        StatusCode::Ok,
        None,
        Some("application/sdp"),
        answer_sdp.as_bytes(),
    )
}

pub fn error_response(status: StatusCode) -> Vec<u8> {
    write_response(status, None, None, b"")
}

fn write_response(
    status: StatusCode,
    allow: Option<&str>,
    content_type: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let mut head = String::with_capacity(128);
    head.push_str("HTTP/1.1 ");
    head.push_str(&status.code().to_string());
    head.push(' ');
    head.push_str(status.reason());
    head.push_str("\r\n");
    if let Some(allow) = allow {
        head.push_str("Allow: ");
        head.push_str(allow);
        head.push_str("\r\n");
    }
    if let Some(content_type) = content_type {
        head.push_str("Content-Type: ");
        head.push_str(content_type);
        head.push_str("\r\n");
    }
    head.push_str("Content-Length: ");
    head.push_str(&body.len().to_string());
    head.push_str("\r\nConnection: close\r\n\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn parse(input: &[u8]) -> Result<Progress, HttpError> {
        RequestParser::new(HttpLimits::default()).feed(input)
    }

    fn parse_bytewise(input: &[u8]) -> Result<Progress, HttpError> {
        let mut parser = RequestParser::new(HttpLimits::default());
        let mut last = Ok(Progress::NeedMore);
        for b in input {
            last = parser.feed(std::slice::from_ref(b));
            if !matches!(last, Ok(Progress::NeedMore)) {
                break;
            }
        }
        last
    }

    const VANILLA_POST: &[u8] = b"POST /v1/join/9876543210123456789 HTTP/1.1\r\n\
Connection: Keep-Alive\r\n\
Content-Type: application/sdp\r\n\
User-Agent: libhttpclient/1.0.0.0\r\n\
Content-Length: 5\r\n\
Host: 127.0.0.1:19132\r\n\
\r\n\
v=0\r\n";

    #[test]
    fn status_request() {
        let req = b"GET /v1/join HTTP/1.1\r\nHost: example.org\r\n\r\n";
        assert_eq!(parse(req), Ok(Progress::Complete(Request::Status)));
        assert_eq!(parse_bytewise(req), Ok(Progress::Complete(Request::Status)));
        let zero = b"GET /v1/join HTTP/1.0\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(parse(zero), Ok(Progress::Complete(Request::Status)));
    }

    #[test]
    fn join_request() -> TestResult {
        let expected = Progress::Complete(Request::Join {
            network_id: NetworkId::parse(b"9876543210123456789")?,
            offer: b"v=0\r\n".to_vec(),
        });
        assert_eq!(parse(VANILLA_POST), Ok(expected.clone()));
        assert_eq!(parse_bytewise(VANILLA_POST), Ok(expected));
        Ok(())
    }

    #[test]
    fn join_split_across_feeds() -> TestResult {
        let mut parser = RequestParser::new(HttpLimits::default());
        let (a, b) = VANILLA_POST.split_at(VANILLA_POST.len() - 3);
        assert_eq!(parser.feed(a), Ok(Progress::NeedMore));
        assert!(matches!(parser.feed(b), Ok(Progress::Complete(_))));
        assert_eq!(parser.feed(b"x"), Err(HttpError::Pipelined));
        Ok(())
    }

    #[test]
    fn tls_client_hello() {
        let err = parse(&[0x16, 0x03, 0x01, 0x02, 0x00]);
        assert_eq!(err, Err(HttpError::TlsClientHello));
        assert!(!HttpError::TlsClientHello.is_strike());
        assert_eq!(
            HttpError::TlsClientHello.response(),
            Some(TLS_HANDSHAKE_FAILURE_ALERT.to_vec())
        );
    }

    #[test]
    fn routes_and_methods() -> TestResult {
        assert_eq!(
            parse(b"POST /v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::MethodNotAllowed {
                allowed: Method::Get
            })
        );
        assert_eq!(
            parse(b"GET /v1/join/1 HTTP/1.1\r\n\r\n"),
            Err(HttpError::MethodNotAllowed {
                allowed: Method::Post
            })
        );
        assert_eq!(
            parse(b"get /v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::MethodNotAllowed {
                allowed: Method::Get
            })
        );
        assert_eq!(parse(b"GET / HTTP/1.1\r\n\r\n"), Err(HttpError::NotFound));
        assert_eq!(
            parse(b"GET /v1/join/ HTTP/1.1\r\n\r\n"),
            Err(HttpError::InvalidNetworkId)
        );
        assert_eq!(
            parse(b"POST /v1/join/a%2Fb HTTP/1.1\r\n\r\n"),
            Err(HttpError::InvalidNetworkId)
        );
        assert_eq!(
            parse(b"POST /v1/join/a/b HTTP/1.1\r\n\r\n"),
            Err(HttpError::InvalidNetworkId)
        );
        assert_eq!(
            parse(b"GET /v1/join?x=1 HTTP/1.1\r\n\r\n"),
            Ok(Progress::Complete(Request::Status))
        );
        assert_eq!(
            parse(b"GET /v1/join?version=1.26.70&protocol=2259&platform=8&id=5636506922407451927 HTTP/1.1\r\nUser-Agent: libhttpclient/1.0.0.0\r\nHost: 127.0.0.1:19132\r\nConnection: Keep-Alive\r\n\r\n"),
            Ok(Progress::Complete(Request::Status))
        );
        assert_eq!(
            parse(b"POST /v1/join/42?x=1 HTTP/1.1\r\nContent-Type: application/sdp\r\nContent-Length: 5\r\n\r\nv=0\r\n"),
            Ok(Progress::Complete(Request::Join {
                network_id: NetworkId::parse(b"42")?,
                offer: b"v=0\r\n".to_vec(),
            }))
        );
        assert_eq!(
            parse(b"GET http://a/v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::MalformedRequestLine)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/2.0\r\n\r\n"),
            Err(HttpError::UnsupportedVersion)
        );
        assert_eq!(
            parse(b"GET  /v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::MalformedRequestLine)
        );
        let long_id = [b'1'; MAX_NETWORK_ID_LEN + 1];
        let mut req = b"POST /v1/join/".to_vec();
        req.extend_from_slice(&long_id);
        req.extend_from_slice(b" HTTP/1.1\r\n\r\n");
        assert_eq!(parse(&req), Err(HttpError::InvalidNetworkId));
        Ok(())
    }

    #[test]
    fn line_endings() {
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\n\n"),
            Err(HttpError::BadLineEnding)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nA: b\rc\r\n\r\n"),
            Err(HttpError::BadLineEnding)
        );
        assert_eq!(
            parse(b"\r\nGET /v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::MalformedRequestLine)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nA: b\0\r\n\r\n"),
            Err(HttpError::InvalidByte)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nA: \xc3\xa9\r\n\r\n"),
            Err(HttpError::InvalidByte)
        );
    }

    #[test]
    fn header_bounds() {
        let mut long_line = b"GET /v1/join".to_vec();
        long_line.resize(MAX_REQUEST_LINE + 10, b'a');
        assert_eq!(parse(&long_line), Err(HttpError::RequestLineTooLong));

        let mut req = b"GET /v1/join HTTP/1.1\r\nX: ".to_vec();
        req.resize(req.len() + MAX_HEADER_LINE, b'a');
        assert_eq!(parse(&req), Err(HttpError::HeaderLineTooLong));

        let mut many = b"GET /v1/join HTTP/1.1\r\n".to_vec();
        for _ in 0..=MAX_HEADERS {
            many.extend_from_slice(b"X: y\r\n");
        }
        assert_eq!(parse(&many), Err(HttpError::TooManyHeaders));

        let mut big = b"GET /v1/join HTTP/1.1\r\n".to_vec();
        let value = vec![b'a'; 1000];
        for _ in 0..5 {
            big.extend_from_slice(b"X: ");
            big.extend_from_slice(&value);
            big.extend_from_slice(b"\r\n");
        }
        assert_eq!(parse(&big), Err(HttpError::HeaderBlockTooLarge));
    }

    #[test]
    fn hostile_headers() {
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nA: b\r\n c\r\n\r\n"),
            Err(HttpError::ObsoleteLineFolding)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nA b\r\n\r\n"),
            Err(HttpError::MalformedHeader)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nContent-Length : 1\r\n\r\n"),
            Err(HttpError::MalformedHeader)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\n: b\r\n\r\n"),
            Err(HttpError::MalformedHeader)
        );
        assert_eq!(
            parse(b"POST /v1/join/1 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"),
            Err(HttpError::TransferEncoding)
        );
        assert_eq!(
            parse(b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 1\r\ncontent-length: 1\r\n\r\nx"),
            Err(HttpError::DuplicateContentLength)
        );
        for bad in ["-1", "+1", "1,1", "0x1", "", "12345678", "1 1"] {
            let req = format!("POST /v1/join/1 HTTP/1.1\r\nContent-Length: {bad}\r\n\r\n");
            assert_eq!(
                parse(req.as_bytes()),
                Err(HttpError::InvalidContentLength),
                "{bad}"
            );
        }
    }

    #[test]
    fn body_rules() {
        assert_eq!(
            parse(b"POST /v1/join/1 HTTP/1.1\r\n\r\n"),
            Err(HttpError::MissingContentLength)
        );
        assert_eq!(
            parse(b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 0\r\n\r\n"),
            Err(HttpError::EmptyBody)
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\nContent-Length: 1\r\n\r\nx"),
            Err(HttpError::BodyNotAllowed)
        );
        assert_eq!(
            parse(b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 9999999\r\n\r\n"),
            Err(HttpError::BodyTooLarge {
                len: 9_999_999,
                max: DEFAULT_MAX_BODY
            })
        );
        assert_eq!(
            parse(b"GET /v1/join HTTP/1.1\r\n\r\nGET /v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::Pipelined)
        );
        assert_eq!(
            parse(b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 1\r\n\r\nxy"),
            Err(HttpError::Pipelined)
        );
    }

    #[test]
    fn body_limit_is_capped() {
        let parser = RequestParser::new(HttpLimits {
            max_body: usize::MAX,
        });
        assert_eq!(parser.max_body, MAX_BODY_CEILING);
    }

    #[test]
    fn body_grows_with_data() -> TestResult {
        let mut parser = RequestParser::new(HttpLimits {
            max_body: MAX_BODY_CEILING,
        });
        let head = b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 1048576\r\n\r\nab";
        assert_eq!(parser.feed(head)?, Progress::NeedMore);
        assert!(parser.body.capacity() < 1024);
        Ok(())
    }

    #[test]
    fn failed_parser_stays_closed() {
        let mut parser = RequestParser::new(HttpLimits::default());
        assert_eq!(
            parser.feed(b"BAD\r\n"),
            Err(HttpError::MalformedRequestLine)
        );
        assert_eq!(
            parser.feed(b"GET /v1/join HTTP/1.1\r\n\r\n"),
            Err(HttpError::Closed)
        );
    }

    #[test]
    fn responses() {
        let motd = Motd {
            name: "Less \"lands\"".to_string(),
            protocol: 2259,
            version: "1.26.70".to_string(),
            level: "world".to_string(),
            players: 1,
            max_players: 20,
            game_type: GameType::Survival,
        };
        let body = r#"{"name":"Less \"lands\"","protocol":2259,"version":"1.26.70","level":"world","players":1,"maxPlayers":20,"gameType":0}"#;
        let expected = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(status_response(&motd), expected.into_bytes());
        assert_eq!(
            answer_response("v=0\r\n"),
            b"HTTP/1.1 200 OK\r\nContent-Type: application/sdp\r\nContent-Length: 5\r\nConnection: close\r\n\r\nv=0\r\n".to_vec()
        );
        assert_eq!(
            error_response(StatusCode::TooManyRequests),
            b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec()
        );
        assert_eq!(
            HttpError::MethodNotAllowed {
                allowed: Method::Post
            }
            .response(),
            Some(b"HTTP/1.1 405 Method Not Allowed\r\nAllow: POST\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec())
        );
        assert_eq!(HttpError::Closed.response(), None);
    }
}
