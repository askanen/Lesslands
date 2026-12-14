use std::io::Read;
use std::sync::mpsc::Sender;

pub const MAX_LINE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Stop,
    List,
    Tps,
    SaveAll,
}

pub const HELP: &str = "commands: stop, list, tps, save-all";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Control(Control),
    Help,
    Unknown(String),
}

pub fn parse(line: &str) -> Option<Command> {
    let word = line.trim();
    if word.is_empty() {
        return None;
    }
    Some(match word {
        "stop" => Command::Control(Control::Stop),
        "list" => Command::Control(Control::List),
        "tps" => Command::Control(Control::Tps),
        "save-all" => Command::Control(Control::SaveAll),
        "help" | "?" => Command::Help,
        other => Command::Unknown(crate::log::printable(other, 32)),
    })
}

#[derive(Debug, Default)]
pub struct Lines {
    line: Vec<u8>,
    overlong: bool,
}

impl Lines {
    pub fn feed(&mut self, bytes: &[u8], mut on_line: impl FnMut(&str)) {
        for &b in bytes {
            if b == b'\n' {
                if !self.overlong {
                    let text = String::from_utf8_lossy(&self.line);
                    on_line(text.trim_end_matches('\r'));
                }
                self.line.clear();
                self.overlong = false;
            } else if self.line.len() < MAX_LINE {
                self.line.push(b);
            } else {
                self.overlong = true;
            }
        }
    }
}

pub fn spawn(controls: Sender<Control>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("console".into())
        .spawn(move || {
            let mut stdin = std::io::stdin();
            let mut lines = Lines::default();
            let mut buf = [0u8; 512];
            loop {
                let n = match stdin.read(&mut buf) {
                    Ok(0) => return,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                };
                let mut stop = false;
                lines.feed(buf.get(..n).unwrap_or_default(), |line| match parse(line) {
                    Some(Command::Control(c)) => stop |= controls.send(c).is_err(),
                    Some(Command::Help) => crate::info!("{HELP}"),
                    Some(Command::Unknown(word)) => {
                        crate::info!("unknown command `{word}`; {HELP}");
                    }
                    None => {}
                });
                if stop {
                    return;
                }
            }
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands() {
        assert_eq!(parse(" stop \r"), Some(Command::Control(Control::Stop)));
        assert_eq!(parse("list"), Some(Command::Control(Control::List)));
        assert_eq!(parse("tps"), Some(Command::Control(Control::Tps)));
        assert_eq!(parse("save-all"), Some(Command::Control(Control::SaveAll)));
        assert_eq!(parse("help"), Some(Command::Help));
        assert_eq!(parse(""), None);
        assert_eq!(parse("op me\x1b"), Some(Command::Unknown("op me?".into())));
    }

    #[test]
    fn long_lines_are_dropped_whole() {
        let mut lines = Lines::default();
        let mut seen = Vec::new();
        let mut input = vec![b'x'; MAX_LINE + 10];
        input.extend_from_slice(b"\nst");
        lines.feed(&input, |l| seen.push(l.to_owned()));
        lines.feed(b"op\r\nlist\n", |l| seen.push(l.to_owned()));
        assert_eq!(seen, ["stop", "list"]);
    }
}
