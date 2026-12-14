#![no_main]

use lesslands_net::nethernet::http::{Forwarded, HttpLimits, Progress, RequestParser};
use lesslands_net::nethernet::proxy::{
    ForwardingHeader, MAX_PROXY_V2_HEADER, MAX_TRUSTED_PROXIES, PROXY_V2_FIXED_LEN,
    PROXY_V2_SIGNATURE, ProxyProgress, ProxySource, TrustedProxies, last_forwarded_address,
    parse_proxy_v2,
};
use libfuzzer_sys::fuzz_target;

fn check_proxy(input: &[u8]) {
    match parse_proxy_v2(input) {
        Ok(ProxyProgress::Complete { source, len }) => {
            assert!(len >= PROXY_V2_FIXED_LEN && len <= input.len() && len <= MAX_PROXY_V2_HEADER);
            if let ProxySource::Client(ip) = source {
                assert_eq!(ip, ip.to_canonical());
            }
            let head = input.get(..len).unwrap_or_default();
            for cut in [0, 1, 11, 12, 15, 16, len.saturating_sub(1)] {
                if cut < len {
                    let prefix = head.get(..cut).unwrap_or_default();
                    assert_eq!(parse_proxy_v2(prefix), Ok(ProxyProgress::NeedMore));
                }
            }
        }
        Ok(ProxyProgress::NeedMore) => assert!(input.len() < MAX_PROXY_V2_HEADER),
        Ok(ProxyProgress::Absent) | Err(_) => {}
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    check_proxy(rest);
    let mut signed = PROXY_V2_SIGNATURE.to_vec();
    signed.extend_from_slice(rest);
    check_proxy(&signed);

    let _ = last_forwarded_address(rest);
    let mut request = b"GET /v1/join HTTP/1.1\r\nX-Forwarded-For: ".to_vec();
    request.extend_from_slice(rest);
    request.extend_from_slice(b"\r\n\r\n");
    let mut parser = RequestParser::new(HttpLimits::default());
    let result = parser.feed(&request);
    let single_line = !rest.iter().any(|b| matches!(b, b'\r' | b'\n'));
    match parser.forwarded_for() {
        Forwarded::Client(ip) => {
            assert!(parser.headers_complete());
            assert_eq!(ip, ip.to_canonical());
            if single_line {
                assert_eq!(last_forwarded_address(rest.trim_ascii()), Some(ip));
            }
        }
        Forwarded::Absent => assert!(!parser.headers_complete() || !single_line),
        Forwarded::Invalid => {}
    }
    if single_line && matches!(result, Ok(Progress::Complete(_))) {
        assert_ne!(parser.forwarded_for(), Forwarded::Absent);
    }

    if let Ok(text) = std::str::from_utf8(rest) {
        let header = if mode & 1 == 0 {
            ForwardingHeader::ProxyV2
        } else {
            ForwardingHeader::XForwardedFor
        };
        if let Ok(list) = TrustedProxies::parse(text, header) {
            assert!(list.ranges().len() <= MAX_TRUSTED_PROXIES);
            for range in list.ranges() {
                assert!(range.contains(range.network()));
            }
        }
    }
});
