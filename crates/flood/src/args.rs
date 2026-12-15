use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

pub const MAX_RATE: u32 = 50_000;
pub const MAX_DURATION_SECS: u64 = 3600;
pub const MAX_SOURCES: u8 = 64;
pub const MAX_CLIENTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Udp {
    Random,
    Stun,
    Dtls,
    Oversized,
    Ports,
    Mix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Http {
    Connections,
    Slowloris,
    Headers,
    Json,
    Join,
    Mix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Game {
    Batches,
    Unknown,
    Oversized,
    Bomb,
    Inflate,
    LoginInflate,
    Input,
    Clients,
    Elytra,
    Items,
    Place,
    Craft,
    Mix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    Udp(Udp),
    Http(Http),
    Game(Game),
    Legit,
}

pub const SCENARIOS: &[(&str, Scenario, &str)] = &[
    ("udp-random", Scenario::Udp(Udp::Random), "random datagrams"),
    (
        "udp-stun",
        Scenario::Udp(Udp::Stun),
        "STUN binding requests for unknown peers",
    ),
    ("udp-dtls", Scenario::Udp(Udp::Dtls), "fake DTLS records"),
    (
        "udp-oversized",
        Scenario::Udp(Udp::Oversized),
        "datagrams up to 64 KiB",
    ),
    (
        "udp-ports",
        Scenario::Udp(Udp::Ports),
        "garbage from a new source port each time",
    ),
    ("udp", Scenario::Udp(Udp::Mix), "all UDP scenarios mixed"),
    (
        "http-connections",
        Scenario::Http(Http::Connections),
        "idle TCP connections",
    ),
    (
        "http-slowloris",
        Scenario::Http(Http::Slowloris),
        "headers sent byte by byte",
    ),
    (
        "http-headers",
        Scenario::Http(Http::Headers),
        "oversized request lines and headers",
    ),
    (
        "http-json",
        Scenario::Http(Http::Json),
        "malformed JSON bodies and identities",
    ),
    (
        "http-join",
        Scenario::Http(Http::Join),
        "bursts of POST /v1/join",
    ),
    (
        "http",
        Scenario::Http(Http::Mix),
        "all signaling scenarios mixed",
    ),
    (
        "game-batches",
        Scenario::Game(Game::Batches),
        "malformed batches after joining",
    ),
    (
        "game-unknown",
        Scenario::Game(Game::Unknown),
        "unknown packet ids",
    ),
    (
        "game-oversized",
        Scenario::Game(Game::Oversized),
        "packets at and over the size limits",
    ),
    (
        "game-bomb",
        Scenario::Game(Game::Bomb),
        "decompression bombs",
    ),
    (
        "game-inflate",
        Scenario::Game(Game::Inflate),
        "small messages that are slow to inflate, after joining",
    ),
    (
        "game-login-inflate",
        Scenario::Game(Game::LoginInflate),
        "small messages that are slow to inflate, in place of Login",
    ),
    (
        "game-input",
        Scenario::Game(Game::Input),
        "PlayerAuthInput floods with NaN and teleports",
    ),
    (
        "game-clients",
        Scenario::Game(Game::Clients),
        "many joined clients up to the limits",
    ),
    (
        "game-elytra",
        Scenario::Game(Game::Elytra),
        "joined clients flying at 60 blocks/s, each its own way (game_mode = \"creative\")",
    ),
    (
        "game-items",
        Scenario::Game(Game::Items),
        "item drops by digging and throwing, plus stack request floods (survival)",
    ),
    (
        "game-place",
        Scenario::Game(Game::Place),
        "block placement floods, legit and hostile (game_mode = \"creative\")",
    ),
    (
        "game-craft",
        Scenario::Game(Game::Craft),
        "crafting request floods, legit and hostile (game_mode = \"creative\")",
    ),
    (
        "game",
        Scenario::Game(Game::Mix),
        "all joined-client scenarios mixed",
    ),
    ("legit", Scenario::Legit, "only the legitimate client"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub scenario: Scenario,
    pub target: IpAddr,
    pub udp_port: u16,
    pub signaling_port: u16,
    pub rate: u32,
    pub duration: Duration,
    pub source: IpAddr,
    pub sources: u8,
    pub clients: usize,
    pub legit: bool,
    pub legit_source: IpAddr,
}

impl Options {
    pub fn udp(&self) -> SocketAddr {
        SocketAddr::new(self.target, self.udp_port)
    }

    pub fn signaling(&self) -> SocketAddr {
        SocketAddr::new(self.target, self.signaling_port)
    }

    pub fn source(&self, n: usize) -> IpAddr {
        let count = usize::from(self.sources.max(1));
        match self.source {
            IpAddr::V4(v4) if self.sources > 1 => {
                let offset = u32::try_from(n % count).unwrap_or(0);
                IpAddr::V4(Ipv4Addr::from(u32::from(v4).wrapping_add(offset)))
            }
            other => other,
        }
    }

    pub fn all_sources(&self) -> Vec<IpAddr> {
        (0..usize::from(self.sources.max(1)))
            .map(|n| self.source(n))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Flood(Options),
    WriteJwks(PathBuf),
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgError(pub String);

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ArgError {}

fn err<T>(message: impl Into<String>) -> Result<T, ArgError> {
    Err(ArgError(message.into()))
}

fn number<T: std::str::FromStr>(flag: &str, value: Option<&String>) -> Result<T, ArgError> {
    let Some(value) = value else {
        return err(format!("{flag} needs a value"));
    };
    value
        .parse()
        .map_err(|_| ArgError(format!("{flag}: invalid value `{value}`")))
}

pub fn usage() -> String {
    let mut out = String::from(
        "usage:\n  lesslands-flood write-jwks <path>\n  lesslands-flood <scenario> [options]\n\nscenarios:\n",
    );
    for (name, _, about) in SCENARIOS {
        out.push_str(&format!("  {name:<18} {about}\n"));
    }
    out.push_str(&format!(
        "\noptions:\n\
         \x20 --target <ip>           server address (default 127.0.0.1, loopback only)\n\
         \x20 --port <port>           UDP and signaling port (default 19132)\n\
         \x20 --udp-port <port>       UDP port only\n\
         \x20 --signaling-port <port> signaling port only\n\
         \x20 --rate <n>              datagrams, requests or game messages per second (default 1000, max {MAX_RATE})\n\
         \x20 --duration <s>          seconds (default 60, max {MAX_DURATION_SECS})\n\
         \x20 --source <ip>           first attacking address (default 127.0.0.2)\n\
         \x20 --sources <n>           consecutive attacking addresses (default 1, max {MAX_SOURCES})\n\
         \x20 --clients <n>           joined attacking clients (default 4, max {MAX_CLIENTS})\n\
         \x20 --no-legit              do not run the legitimate client\n\
         \x20 --legit-source <ip>     address of the legitimate client (default 127.0.0.1)\n\
         \x20 --i-own-this-target     allow a target that is not a loopback address\n"
    ));
    out
}

pub fn parse(args: &[String]) -> Result<Command, ArgError> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(Command::Help);
    };
    match first.as_str() {
        "help" | "--help" | "-h" => return Ok(Command::Help),
        "write-jwks" => {
            return match rest {
                [path] if !path.is_empty() => Ok(Command::WriteJwks(PathBuf::from(path))),
                _ => err("usage: lesslands-flood write-jwks <path>"),
            };
        }
        _ => {}
    }
    let Some(&(_, scenario, _)) = SCENARIOS.iter().find(|(name, _, _)| name == first) else {
        return err(format!("unknown scenario `{first}`; see --help"));
    };
    let mut target = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut udp_port = 19132;
    let mut signaling_port = 19132;
    let mut rate = 1000;
    let mut duration = 60;
    let mut source = None;
    let mut sources = 1;
    let mut clients = 4;
    let mut legit = true;
    let mut legit_source = None;
    let mut own = false;
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--target" => target = number(flag, it.next())?,
            "--port" => {
                udp_port = number(flag, it.next())?;
                signaling_port = udp_port;
            }
            "--udp-port" => udp_port = number(flag, it.next())?,
            "--signaling-port" => signaling_port = number(flag, it.next())?,
            "--rate" => rate = number(flag, it.next())?,
            "--duration" => duration = number(flag, it.next())?,
            "--source" => source = Some(number(flag, it.next())?),
            "--sources" => sources = number(flag, it.next())?,
            "--clients" => clients = number(flag, it.next())?,
            "--no-legit" => legit = false,
            "--legit-source" => legit_source = Some(number(flag, it.next())?),
            "--i-own-this-target" => own = true,
            other => return err(format!("unknown option `{other}`; see --help")),
        }
    }
    if !target.is_loopback() && !own {
        return err(format!(
            "{target} is not a loopback address; pass --i-own-this-target only for a server you run"
        ));
    }
    if rate == 0 || rate > MAX_RATE {
        return err(format!("--rate must be between 1 and {MAX_RATE}"));
    }
    if duration == 0 || duration > MAX_DURATION_SECS {
        return err(format!(
            "--duration must be between 1 and {MAX_DURATION_SECS}"
        ));
    }
    if sources == 0 || sources > MAX_SOURCES {
        return err(format!("--sources must be between 1 and {MAX_SOURCES}"));
    }
    if clients == 0 || clients > MAX_CLIENTS {
        return err(format!("--clients must be between 1 and {MAX_CLIENTS}"));
    }
    let unspecified = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let source = source.unwrap_or(if target.is_loopback() {
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2))
    } else {
        unspecified
    });
    let legit_source = legit_source.unwrap_or(if target.is_loopback() {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        unspecified
    });
    if target.is_loopback() && !(source.is_loopback() && legit_source.is_loopback()) {
        return err("with a loopback target, --source and --legit-source must be loopback too");
    }
    if sources > 1 && !source.is_ipv4() {
        return err("--sources above 1 needs an IPv4 --source");
    }
    let opts = Options {
        scenario,
        target,
        udp_port,
        signaling_port,
        rate,
        duration: Duration::from_secs(duration),
        source,
        sources,
        clients,
        legit,
        legit_source,
    };
    if legit && opts.all_sources().contains(&legit_source) && !legit_source.is_unspecified() {
        return err("the legitimate client must not share an address with the attack");
    }
    Ok(Command::Flood(opts))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    fn flood(line: &str) -> Result<Options, ArgError> {
        match parse(&args(line))? {
            Command::Flood(o) => Ok(o),
            other => Err(ArgError(format!("{other:?}"))),
        }
    }

    #[test]
    fn defaults_stay_on_loopback() -> Result<(), ArgError> {
        let o = flood("udp")?;
        assert_eq!(o.scenario, Scenario::Udp(Udp::Mix));
        assert_eq!(o.udp().to_string(), "127.0.0.1:19132");
        assert_eq!(o.source.to_string(), "127.0.0.2");
        assert_eq!(o.legit_source.to_string(), "127.0.0.1");
        assert_eq!(o.duration, Duration::from_secs(60));
        Ok(())
    }

    #[test]
    fn remote_targets_need_the_ownership_flag() -> Result<(), ArgError> {
        assert!(flood("udp --target 192.0.2.7").is_err());
        let o = flood("udp --target 192.0.2.7 --i-own-this-target")?;
        assert!(o.source.is_unspecified());
        Ok(())
    }

    #[test]
    fn rate_has_a_hard_ceiling() -> Result<(), ArgError> {
        assert!(flood("udp --rate 50001").is_err());
        assert!(flood("udp --rate 0").is_err());
        assert_eq!(flood("udp --rate 50000")?.rate, MAX_RATE);
        Ok(())
    }

    #[test]
    fn bad_input_is_refused() {
        for line in [
            "nope",
            "udp --rate",
            "udp --rate x",
            "udp --duration 0",
            "udp --sources 65",
            "game --clients 0",
            "udp --source 192.0.2.1",
            "udp --legit-source 127.0.0.2",
            "udp --bogus",
            "write-jwks",
        ] {
            assert!(parse(&args(line)).is_err(), "{line}");
        }
    }

    #[test]
    fn sources_are_consecutive() -> Result<(), ArgError> {
        let o = flood("http --sources 3 --source 127.0.0.10")?;
        let all: Vec<String> = o.all_sources().iter().map(ToString::to_string).collect();
        assert_eq!(all, ["127.0.0.10", "127.0.0.11", "127.0.0.12"]);
        assert_eq!(o.source(4).to_string(), "127.0.0.11");
        Ok(())
    }

    #[test]
    fn every_scenario_parses() {
        for (name, scenario, _) in SCENARIOS {
            assert_eq!(flood(name).map(|o| o.scenario), Ok(*scenario));
        }
        assert_eq!(parse(&[]), Ok(Command::Help));
    }
}
