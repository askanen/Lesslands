#![forbid(unsafe_code)]

#[allow(dead_code)]
mod json {
    include!("../src/nethernet/json.rs");
}

use lesslands_net::nethernet::http::{GameType, Motd, status_response};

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

    fn string(&mut self, max: usize) -> String {
        (0..self.below(max + 1))
            .map(|_| match self.below(6) {
                0 => char::from_u32(self.below(0x20) as u32).unwrap_or('a'),
                1 => ['"', '\\', '/', '\u{7f}', '\u{2028}', '\u{feff}'][self.below(6)],
                2 => char::from_u32(0x80 + self.below(0xD780) as u32).unwrap_or('é'),
                3 => char::from_u32(0x1_0000 + self.below(0x10_0000) as u32).unwrap_or('😀'),
                _ => char::from(b' ' + self.below(95) as u8),
            })
            .collect()
    }
}

fn escaped(s: &str) -> String {
    let mut out = String::new();
    json::push_string(&mut out, s);
    out
}

#[test]
fn escaped_strings_parse_back_with_serde_json() -> Result<(), serde_json::Error> {
    let mut rng = Rng(0x4E7_0001);
    for _ in 0..20_000 {
        let s = rng.string(40);
        let ours = escaped(&s);
        let back: String = serde_json::from_str(&ours)?;
        assert_eq!(back, s, "{ours:?}");
        assert_eq!(ours, serde_json::to_string(&s)?, "{s:?}");
    }
    for c in (0u32..0x80).filter_map(char::from_u32) {
        let s = c.to_string();
        assert_eq!(escaped(&s), serde_json::to_string(&s)?, "{c:?}");
    }
    Ok(())
}

#[test]
fn motd_json_matches_serde_json() -> Result<(), Box<dyn std::error::Error>> {
    let mut rng = Rng(0x4E7_0002);
    for i in 0..5000 {
        let motd = Motd {
            name: rng.string(64),
            protocol: rng.next() as u32,
            version: rng.string(16),
            level: rng.string(32),
            players: rng.next() as u32,
            max_players: rng.next() as u32,
            game_type: [GameType::Survival, GameType::Creative, GameType::Adventure][i % 3],
        };
        let v: serde_json::Value = serde_json::from_str(&motd.to_json())?;
        let obj = v.as_object().ok_or("not an object")?;
        assert_eq!(obj.len(), 7);
        assert_eq!(
            obj.get("name").and_then(|x| x.as_str()),
            Some(motd.name.as_str())
        );
        assert_eq!(
            obj.get("version").and_then(|x| x.as_str()),
            Some(motd.version.as_str())
        );
        assert_eq!(
            obj.get("level").and_then(|x| x.as_str()),
            Some(motd.level.as_str())
        );
        assert_eq!(
            obj.get("protocol").and_then(|x| x.as_u64()),
            Some(u64::from(motd.protocol))
        );
        assert_eq!(
            obj.get("players").and_then(|x| x.as_u64()),
            Some(u64::from(motd.players))
        );
        assert_eq!(
            obj.get("maxPlayers").and_then(|x| x.as_u64()),
            Some(u64::from(motd.max_players))
        );
        assert_eq!(
            obj.get("gameType").and_then(|x| x.as_u64()),
            Some(u64::from(motd.game_type.id()))
        );

        let response = status_response(&motd);
        let mut headers = [httparse::EMPTY_HEADER; 8];
        let mut parsed = httparse::Response::new(&mut headers);
        let httparse::Status::Complete(head) = parsed.parse(&response)? else {
            return Err("incomplete response".into());
        };
        assert_eq!(parsed.code, Some(200));
        let length = parsed
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("content-length"))
            .ok_or("no content-length")?;
        let length: usize = std::str::from_utf8(length.value)?.parse()?;
        assert_eq!(response.get(head..), Some(motd.to_json().as_bytes()));
        assert_eq!(response.len() - head, length);
    }
    Ok(())
}
