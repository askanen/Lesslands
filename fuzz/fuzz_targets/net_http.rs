#![no_main]

use lesslands_net::nethernet::http::{
    self, GameType, HttpLimits, Motd, Progress, Request, RequestParser,
};
use libfuzzer_sys::fuzz_target;

const LIMITS: HttpLimits = HttpLimits { max_body: 4096 };

fuzz_target!(|data: &[u8]| {
    let Some((&chunk, input)) = data.split_first() else {
        return;
    };
    let whole = RequestParser::new(LIMITS).feed(input);

    let mut parser = RequestParser::new(LIMITS);
    let mut chunked = Ok(Progress::NeedMore);
    for piece in input.chunks(usize::from(chunk).max(1)) {
        chunked = parser.feed(piece);
        if !matches!(chunked, Ok(Progress::NeedMore)) {
            if matches!(chunked, Ok(Progress::Complete(_)))
                && piece.as_ptr_range().end != input.as_ptr_range().end
            {
                chunked = parser.feed(&[0]);
            }
            break;
        }
    }
    assert_eq!(whole, chunked);

    match whole {
        Ok(Progress::Complete(Request::Status)) => {
            let motd = Motd {
                name: String::from_utf8_lossy(input).into_owned(),
                protocol: 1,
                version: String::new(),
                level: String::new(),
                players: 0,
                max_players: 1,
                game_type: GameType::Creative,
            };
            let _ = http::status_response(&motd);
        }
        Ok(Progress::Complete(Request::Join { network_id, offer })) => {
            assert!(!offer.is_empty() && offer.len() <= LIMITS.max_body);
            assert!(!network_id.as_str().is_empty());
            let _ = http::answer_response(&String::from_utf8_lossy(&offer));
        }
        Ok(Progress::NeedMore) => {}
        Err(e) => {
            let _ = (e.status(), e.is_strike(), e.response(), e.to_string());
        }
    }
});
