#![forbid(unsafe_code)]

mod args;
mod authority;
mod client;
mod crafting;
mod elytra;
mod http;
mod items;
mod joined;
mod legit;
mod placing;
mod signaling;
mod udp;
mod util;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use args::{Command, Options, Scenario};
use authority::{AnyError, Authority};
use util::Tally;

pub const LEGIT_JOIN_WAIT: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let command = match args::parse(&argv) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help => {
            print!("{}", args::usage());
            Ok(true)
        }
        Command::WriteJwks(path) => write_jwks(&path).map(|()| true),
        Command::Flood(opts) => flood(&opts),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

fn write_jwks(path: &std::path::Path) -> Result<(), AnyError> {
    std::fs::write(path, Authority::new()?.jwks_json())?;
    println!(
        "wrote the flood test key set to {}; point [paths] jwks at it on a test server only",
        path.display()
    );
    Ok(())
}

fn flood(opts: &Options) -> Result<bool, AnyError> {
    println!(
        "scenario {:?} against udp {} and signaling {}, {} per second for {} s, from {}",
        opts.scenario,
        opts.udp(),
        opts.signaling(),
        opts.rate,
        opts.duration.as_secs(),
        opts.all_sources()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));
    let legit = if opts.legit || opts.scenario == Scenario::Legit {
        let handle = legit::spawn(opts, Arc::clone(&stop), Arc::clone(&ready))?;
        let until = Instant::now() + LEGIT_JOIN_WAIT;
        while !ready.load(Ordering::Relaxed) && Instant::now() < until && !handle.is_finished() {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !ready.load(Ordering::Relaxed) {
            println!("warning: the legitimate client has not joined yet; flooding anyway");
        }
        Some(handle)
    } else {
        None
    };

    let started = Instant::now();
    let tally = Tally::default();
    match opts.scenario {
        Scenario::Udp(mode) => udp::run(opts, mode, &tally),
        Scenario::Http(mode) => signaling::run(opts, mode, &tally)?,
        Scenario::Game(mode) => joined::run(opts, mode, &tally)?,
        Scenario::Legit => std::thread::sleep(opts.duration),
    }
    let elapsed = started.elapsed();
    stop.store(true, Ordering::Relaxed);
    let report = legit.and_then(|h| h.join().ok());

    println!("\nflood finished after {} s", elapsed.as_secs());
    tally.print("what the attack saw");
    if opts.scenario != Scenario::Legit {
        http::probe_sources(&opts.all_sources(), opts.signaling());
    }
    let served = match &report {
        Some(r) => {
            r.print();
            r.served()
        }
        None => true,
    };
    println!(
        "\nlegitimate client served during the flood: {}",
        match (&report, served) {
            (None, _) => "not run",
            (Some(_), true) => "yes",
            (Some(_), false) => "NO",
        }
    );
    println!("now type `tps` in the server console and compare busy p99 with 35 ms");
    Ok(served)
}
