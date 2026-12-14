use std::fs::File;
use std::io::{self, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Instant;

use lesslands_net::nethernet::endpoint::EndpointConfig;
use lesslands_net::nethernet::http::{GameType, Motd};
use lesslands_net::nethernet::identity::{DEFAULT_DOMAIN, ServerIdentity};
use lesslands_net::runtime::{self, Channels, RuntimeConfig, Sockets};
use lesslands_proto::packets::{GAME_VERSION, PROTOCOL_VERSION};
use lesslands_storage::{Blocks, Storage, WorldStore};
use lesslands_types::BlockPos;
use lesslands_world::chunk::PLAINS;
use lesslands_world::{BlockStates, FlatGenerator, Layer, Vanilla};
use lesslands_worldgen::vanilla::VanillaGenerator;
use lesslands_worldgen::{Generator, Service};
use tokio::sync::{mpsc, watch};

use crate::config::{self, Config, GeneratorKind};
use crate::console::{self, Control};
use crate::game::logins::LoginLimits;
use crate::game::{Game, GameSetup, TICK, World};
use crate::persist::{self, Persisting};
use crate::pump::{self, Exit, Link};
use crate::{jwks, key_file};

pub const EVENT_QUEUE: usize = 4096;
pub const COMMAND_QUEUE: usize = 4096;
pub const MAX_BLOCK_STATES_LEN: u64 = 32 * 1024 * 1024;

pub fn config_path(args: &[String]) -> Result<PathBuf, String> {
    match args {
        [] => {
            let exe = std::env::current_exe()
                .map_err(|e| format!("cannot locate the executable: {e}"))?;
            let dir = exe.parent().ok_or("cannot locate the executable folder")?;
            Ok(dir.join(config::FILE_NAME))
        }
        [flag, path] if flag == "--config" && !path.is_empty() => Ok(PathBuf::from(path)),
        _ => Err("usage: lesslands [--config <path>]".into()),
    }
}

pub fn run(config_path: &Path) -> Result<(), String> {
    let (config, created) = Config::load_or_create(config_path).map_err(|e| e.to_string())?;
    if created {
        crate::info!(
            "wrote the default configuration to {}",
            config_path.display()
        );
    }
    let base = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();

    let key_path = config.resolve(&base, &config.paths.identity_key);
    let loaded = key_file::load_or_create(&key_path)
        .map_err(|e| format!("identity key {}: {e}", key_path.display()))?;
    if loaded.created {
        crate::info!("wrote a new identity key to {}", key_path.display());
    }
    if loaded.exposed {
        crate::warn!(
            "{} can be read or written by other users; run chmod 600 on it",
            key_path.display()
        );
    }
    let key = loaded.key;
    let identity =
        ServerIdentity::new(key, DEFAULT_DOMAIN).map_err(|e| format!("server identity: {e}"))?;

    let states = load_block_states(&config.resolve(&base, &config.paths.block_states))?;
    let (generator, spawn, level) = world_generator(&config, &states)?;
    let world_dir = config.world_dir(&base);
    let world_identity = persist::identity(&config);
    let (store, opened) = WorldStore::open(
        &world_dir,
        &world_identity,
        spawn,
        Arc::new(Blocks::new(&states)),
        lesslands_storage::Options {
            max_open: usize::try_from(config.storage.max_region_files_open).unwrap_or(1),
            ..lesslands_storage::Options::default()
        },
        persist::log(),
    )
    .map_err(|e| format!("world {}: {e}", world_dir.display()))?;
    persist::describe(&world_dir, opened, world_identity.generator_version);
    let spawn = store.meta().spawn;
    let settings = config.worldgen_settings();
    let storage = Storage::start(
        store,
        lesslands_storage::Settings {
            per_player_in_flight: settings.per_player_in_flight,
            queue: settings.queue,
        },
        persist::log(),
    )
    .map_err(|e| format!("world storage: {e}"))?;
    let saver = storage.saver();
    let generation = Service::start(
        settings,
        Arc::new(Persisting::new(generator, saver.clone())),
    )
    .map_err(|e| format!("world generation: {e}"))?;
    let threads = generation.threads();
    let source = storage.source(Arc::new(generation));
    crate::info!(
        "{level} world, {} generation thread(s), {} chunks/s per player (burst {}, {} in flight), queue {}",
        threads,
        settings.per_player_rate,
        settings.per_player_burst,
        settings.per_player_in_flight,
        settings.queue
    );

    let (jwks_tx, jwks_rx) = watch::channel(None);
    let jwks_path = config.resolve(&base, &config.paths.jwks);
    jwks::reload_and_log(&jwks_path, &jwks_tx);

    let net_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("network runtime: {e}"))?;
    let n = &config.network;
    let udp = SocketAddr::new(n.bind, n.udp_port);
    let signaling = SocketAddr::new(n.bind, n.signaling_port);
    let sockets = net_runtime
        .block_on(Sockets::bind(udp, signaling))
        .map_err(|e| format!("cannot bind udp {udp} and tcp {signaling}: {e}"))?;
    let udp_local = sockets
        .udp_address()
        .map_err(|e| format!("udp socket: {e}"))?;
    let signaling_local = sockets
        .signaling_address()
        .map_err(|e| format!("signaling socket: {e}"))?;
    let advertised = advertised_addresses(n, udp_local)?;

    let mut endpoint = EndpointConfig::new(
        advertised,
        Motd {
            name: config.server.name.clone(),
            protocol: u32::try_from(PROTOCOL_VERSION).unwrap_or(0),
            version: GAME_VERSION.into(),
            level: level.into(),
            players: 0,
            max_players: config.server.max_players,
            game_type: GameType::Survival,
        },
    );
    endpoint.sdp.allow_loopback = n.allow_loopback;

    let setup = GameSetup {
        name: config.server.name.clone(),
        game_mode: config.server.game_mode,
        max_players: usize::try_from(config.server.max_players).unwrap_or(1),
        view_distance: config.server.view_distance,
        compression_threshold: n.compression_threshold,
        seed: config.world.seed,
        ids: config.world.block_network_ids,
        guard: config.guard,
        login: LoginLimits {
            workers: usize::try_from(config.login.workers).unwrap_or(0),
            queue: usize::try_from(config.login.queue).unwrap_or(1),
            per_ip: usize::try_from(config.login.per_ip).unwrap_or(1),
            pending_per_address: usize::try_from(config.login.pending_per_address).unwrap_or(1),
            pending_per_account: usize::try_from(config.login.pending_per_account).unwrap_or(1),
        },
        entities: config.entities.caps,
        max_entities: usize::try_from(config.entities.max_entities).unwrap_or(1),
    };
    let vanilla = Vanilla::load().map_err(|e| format!("built-in vanilla data: {e}"))?;
    let world = World {
        states,
        spawn,
        source: Box::new(source),
        vanilla,
    };
    let mut game = Game::new(setup, world, jwks_rx.clone(), Instant::now())
        .map_err(|e| format!("cannot start the game: {e}"))?;
    game.attach_storage(saver, config.autosave(), Instant::now());
    game.set_difficulty(config.server.difficulty);
    game.set_keep_inventory(config.server.keep_inventory);

    let (command_tx, command_rx) = mpsc::channel(COMMAND_QUEUE);
    let (event_tx, event_rx) = mpsc::channel(EVENT_QUEUE);
    let (control_tx, control_rx) = std::sync::mpsc::channel();

    let channels = Channels {
        commands: command_rx,
        events: event_tx,
        jwks: jwks_rx,
    };
    let signal_tx = control_tx.clone();
    let net = std::thread::Builder::new()
        .name("net".into())
        .spawn(move || {
            net_runtime.block_on(async move {
                watch_signals(signal_tx);
                runtime::run(RuntimeConfig::new(endpoint), sockets, identity, channels).await
            })
        })
        .map_err(|e| format!("network thread: {e}"))?;

    let simulation = std::thread::Builder::new()
        .name("region-0".into())
        .spawn(move || {
            let exit = pump::run(
                &mut game,
                Link {
                    events: event_rx,
                    commands: command_tx,
                    controls: control_rx,
                },
                TICK,
            );
            game.save_everything();
            exit
        })
        .map_err(|e| format!("simulation thread: {e}"))?;

    let (jwks_stop, jwks_stop_rx) = std::sync::mpsc::channel();
    let reloader = jwks::spawn(jwks_path, jwks_tx, jwks::RELOAD_INTERVAL, jwks_stop_rx)
        .map_err(|e| format!("key reload thread: {e}"))?;
    console::spawn(control_tx.clone()).map_err(|e| format!("console thread: {e}"))?;

    crate::log::raw(&format!(
        "Lesslands ready on udp {udp_local}, signaling {signaling_local}"
    ));

    let exit = simulation.join();
    crate::info!("saving the world");
    let stats = storage.close();
    if stats.failed > 0 || stats.players_failed > 0 {
        crate::error!(
            "{} chunk(s) and {} player file(s) could not be saved or read; see the errors above",
            stats.failed,
            stats.players_failed
        );
    } else {
        crate::info!(
            "world saved ({} chunk(s) and {} player file(s) written this session, {} chunk(s) loaded from disk)",
            stats.saved,
            stats.players_saved,
            stats.loaded
        );
    }
    let _ = jwks_stop.send(());
    let net_result = net.join();
    let _ = reloader.join();
    drop(control_tx);
    match exit {
        Ok(Ok(Exit::Stopped)) => {}
        Ok(Ok(Exit::NetworkGone)) => crate::error!("the network runtime stopped"),
        Ok(Err(e)) => return Err(format!("simulation: {e}")),
        Err(_) => return Err("the simulation thread panicked".into()),
    }
    match net_result {
        Ok(Ok(())) => {
            crate::info!("Lesslands stopped");
            Ok(())
        }
        Ok(Err(e)) => Err(format!("network: {e}")),
        Err(_) => Err("the network thread panicked".into()),
    }
}

fn watch_signals(stop: Sender<Control>) {
    let ctrl_c = stop.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = ctrl_c.send(Control::Stop);
        }
    });
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            let stop = stop.clone();
            tokio::spawn(async move {
                if terminate.recv().await.is_some() {
                    let _ = stop.send(Control::Stop);
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_close, ctrl_shutdown};
        if let Ok(mut close) = ctrl_close() {
            let stop = stop.clone();
            tokio::spawn(async move {
                if close.recv().await.is_some() {
                    let _ = stop.send(Control::Stop);
                }
            });
        }
        if let Ok(mut shutdown) = ctrl_shutdown() {
            let stop = stop.clone();
            tokio::spawn(async move {
                if shutdown.recv().await.is_some() {
                    let _ = stop.send(Control::Stop);
                }
            });
        }
    }
    drop(stop);
}

fn load_block_states(path: &Path) -> Result<BlockStates, String> {
    match File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MAX_BLOCK_STATES_LEN + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let states =
                BlockStates::from_nbt(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            crate::info!(
                "loaded {} block states from {}",
                states.len(),
                path.display()
            );
            Ok(states)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let states = BlockStates::vanilla().map_err(|e| format!("built-in block data: {e}"))?;
            crate::info!(
                "{} not found, using the built-in block data ({} states)",
                path.display(),
                states.len()
            );
            Ok(states)
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

type WorldGenerator = (Arc<dyn Generator>, BlockPos, &'static str);

fn world_generator(config: &Config, states: &BlockStates) -> Result<WorldGenerator, String> {
    match config.world.generator {
        GeneratorKind::Flat => {
            let generator = flat_world(config, states)?;
            let spawn = generator.spawn();
            Ok((Arc::new(generator), spawn, "flat"))
        }
        GeneratorKind::Vanilla => {
            let generator = VanillaGenerator::new(states, config.world.seed)
                .map_err(|e| format!("vanilla terrain: {e}"))?;
            let spawn = generator.spawn();
            Ok((Arc::new(generator), spawn, "vanilla"))
        }
    }
}

fn flat_world(config: &Config, states: &BlockStates) -> Result<FlatGenerator, String> {
    let layers = config
        .world
        .flat_layers
        .iter()
        .map(|l| {
            states
                .default_state(&l.block)
                .map(|state| Layer {
                    state,
                    thickness: l.thickness,
                })
                .ok_or_else(|| format!("[world] flat_layers: unknown block {}", l.block))
        })
        .collect::<Result<Vec<_>, _>>()?;
    FlatGenerator::new(states, &layers, PLAINS).map_err(|e| format!("[world] flat_layers: {e}"))
}

fn advertised_addresses(
    network: &config::NetworkSection,
    udp: SocketAddr,
) -> Result<Vec<SocketAddr>, String> {
    if !network.advertise.is_empty() {
        return Ok(network
            .advertise
            .iter()
            .map(|a| {
                if a.port() == 0 {
                    SocketAddr::new(a.ip(), udp.port())
                } else {
                    *a
                }
            })
            .collect());
    }
    if !network.bind.is_unspecified() {
        return Ok(vec![SocketAddr::new(network.bind, udp.port())]);
    }
    let mut found = Vec::new();
    if let Some(ip) = outward_ip(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))) {
        found.push(SocketAddr::new(ip, udp.port()));
    }
    if network.bind.is_ipv6()
        && let Some(ip) = outward_ip(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)))
    {
        found.push(SocketAddr::new(ip, udp.port()));
    }
    if found.is_empty() {
        return Err(
            "cannot find this machine's address; set [network] advertise in the configuration"
                .into(),
        );
    }
    for address in &found {
        crate::info!("advertising {address} (set [network] advertise to change it)");
    }
    Ok(found)
}

fn outward_ip(probe: IpAddr) -> Option<IpAddr> {
    let any: SocketAddr = match probe {
        IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };
    let socket = UdpSocket::bind(any).ok()?;
    socket.connect(SocketAddr::new(probe, 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}
