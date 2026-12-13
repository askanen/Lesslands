#![forbid(unsafe_code)]

use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use lesslands_net::session::{NetCommand, NetEvent, SessionId};
use lesslands_server::console::Control;
use lesslands_server::game::Clock;
use lesslands_server::outbox::Outbox;
use lesslands_server::pump::{self, Exit, Link, Service};
use tokio::sync::mpsc;

const EVENTS: usize = 2_000;
const REPLIES_PER_EVENT: usize = 10;

struct Echo {
    outbox: Outbox,
    events: usize,
    ticks: usize,
}

impl Service for Echo {
    fn event(&mut self, event: NetEvent, _: Clock) {
        if let NetEvent::Message { session, message } = event {
            self.events += 1;
            for _ in 0..REPLIES_PER_EVENT {
                let _ = self.outbox.send(session, message.clone());
            }
        }
    }

    fn tick(&mut self, _: Clock) {
        self.ticks += 1;
    }

    fn list(&self) -> Vec<String> {
        Vec::new()
    }

    fn shutdown(&mut self, _: Clock) {}

    fn outbox(&mut self) -> &mut Outbox {
        &mut self.outbox
    }
}

#[test]
fn a_full_event_channel_never_deadlocks_the_server() -> Result<(), Box<dyn std::error::Error>> {
    let (event_tx, event_rx) = mpsc::channel(1);
    let (command_tx, mut command_rx) = mpsc::channel::<NetCommand>(1);
    let (control_tx, control_rx) = std_mpsc::channel();
    let (done_tx, done_rx) = std_mpsc::channel();

    let net = std::thread::spawn(move || -> Result<usize, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async move {
            for n in 0..EVENTS {
                let event = NetEvent::Message {
                    session: SessionId::from_raw(1 + (n % 7) as u64),
                    message: vec![1, 2, 3],
                };
                event_tx
                    .send(event)
                    .await
                    .map_err(|_| "server dropped events".to_string())?;
            }
            let mut received = 0;
            while received < EVENTS * REPLIES_PER_EVENT {
                match command_rx.recv().await {
                    Some(NetCommand::Send { .. }) => received += 1,
                    Some(_) => {}
                    None => break,
                }
            }
            let _ = control_tx.send(Control::Stop);
            while command_rx.recv().await.is_some() {}
            drop(event_tx);
            Ok(received)
        })
    });

    let server = std::thread::spawn(move || {
        let mut service = Echo {
            outbox: Outbox::default(),
            events: 0,
            ticks: 0,
        };
        let exit = pump::run(
            &mut service,
            Link {
                events: event_rx,
                commands: command_tx,
                controls: control_rx,
            },
            Duration::from_millis(5),
        );
        let _ = done_tx.send(());
        (
            exit.map_err(|e| e.to_string()),
            service.events,
            service.ticks,
        )
    });

    done_rx
        .recv_timeout(Duration::from_secs(30))
        .map_err(|_| "the server loop deadlocked")?;
    let (exit, events, ticks) = server.join().map_err(|_| "server panicked")?;
    let received = net.join().map_err(|_| "net panicked")??;
    assert_eq!(exit?, Exit::Stopped);
    assert_eq!(events, EVENTS);
    assert_eq!(received, EVENTS * REPLIES_PER_EVENT);
    assert!(ticks > 0);
    Ok(())
}

#[test]
fn the_loop_ends_when_the_network_stops() -> Result<(), Box<dyn std::error::Error>> {
    let (event_tx, event_rx) = mpsc::channel(4);
    let (command_tx, _command_rx) = mpsc::channel(4);
    let (_control_tx, control_rx) = std_mpsc::channel::<Control>();
    drop(event_tx);
    let mut service = Echo {
        outbox: Outbox::default(),
        events: 0,
        ticks: 0,
    };
    let exit = pump::run(
        &mut service,
        Link {
            events: event_rx,
            commands: command_tx,
            controls: control_rx,
        },
        Duration::from_millis(5),
    )?;
    assert_eq!(exit, Exit::NetworkGone);
    Ok(())
}
