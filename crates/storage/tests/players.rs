#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;
use std::time::Instant;

use common::*;
use lesslands_storage::player::{self, SLOT_CURSOR};
use lesslands_storage::store::PLAYERS_DIR;
use lesslands_storage::{
    PlayerData, PlayerLoad, PlayerOutcome, SavedBody, SavedItem, SavedVitals, Saver, Settings,
    Severity, Storage,
};

fn data(x: f32, dirt: u8) -> PlayerData {
    PlayerData {
        body: SavedBody {
            dimension: 0,
            position: [x, -60.0, 4.5],
            pitch: 5.0,
            yaw: 90.0,
            head_yaw: 85.0,
        },
        vitals: SavedVitals {
            health: 13.0,
            absorption: 0.0,
            food: 18,
            saturation: 1.0,
            exhaustion: 0.5,
            alive: true,
        },
        game_mode: 0,
        held: 2,
        items: vec![
            SavedItem {
                slot: 2,
                name: "minecraft:dirt".into(),
                count: dirt,
                damage: 0,
            },
            SavedItem {
                slot: SLOT_CURSOR,
                name: "minecraft:stone".into(),
                count: 3,
                damage: 0,
            },
        ],
    }
}

fn load(saver: &Saver, xuid: u64) -> AnyResult<PlayerOutcome> {
    let ticket = saver.load_player(xuid).ok_or("storage closed")?;
    let give_up = Instant::now() + WAIT;
    let mut seen: Vec<PlayerLoad> = Vec::new();
    loop {
        seen.extend(saver.player_loads());
        if let Some(i) = seen.iter().position(|l| l.ticket == ticket) {
            let found = seen.swap_remove(i);
            assert_eq!(found.xuid, xuid);
            return Ok(found.outcome);
        }
        if Instant::now() > give_up {
            return Err("player load never answered".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn start(dir: &TempDir, lines: &Arc<Lines>) -> AnyResult<Storage> {
    let (_, blocks, _) = vanilla()?;
    Ok(Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings::default(),
        lines.log(),
    )?)
}

#[test]
fn players_are_answered_from_memory_then_from_disk_after_a_restart() -> TestResult {
    let dir = TempDir::new("players");
    let lines = Arc::new(Lines::default());
    {
        let storage = start(&dir, &lines)?;
        let saver = storage.saver();
        assert_eq!(load(&saver, 7)?, PlayerOutcome::New);
        assert!(saver.save_player(7, data(1.0, 10)));
        assert_eq!(
            load(&saver, 7)?,
            PlayerOutcome::Found(Box::new(data(1.0, 10)))
        );
        assert!(saver.save_player(7, data(2.0, 20)));
        assert!(saver.save_player(8, data(3.0, 30)));
        assert_eq!(
            load(&saver, 7)?,
            PlayerOutcome::Found(Box::new(data(2.0, 20)))
        );
        let stats = storage.close();
        assert_eq!((stats.players_saved, stats.players_failed), (2, 0));
    }
    let players = dir.path().join(PLAYERS_DIR);
    assert!(players.join("7.lsp").is_file());
    assert!(!players.join("7.lsp.tmp").exists());
    let storage = start(&dir, &lines)?;
    let saver = storage.saver();
    assert_eq!(
        load(&saver, 7)?,
        PlayerOutcome::Found(Box::new(data(2.0, 20)))
    );
    assert_eq!(
        load(&saver, 8)?,
        PlayerOutcome::Found(Box::new(data(3.0, 30)))
    );
    assert_eq!(load(&saver, 9)?, PlayerOutcome::New);
    assert_eq!(storage.close().players_loaded, 2);
    assert_eq!(lines.count(Severity::Error), 0);
    Ok(())
}

#[test]
fn a_save_queued_before_a_load_is_what_the_load_returns() -> TestResult {
    let dir = TempDir::new("players-order");
    let lines = Arc::new(Lines::default());
    let storage = start(&dir, &lines)?;
    let saver = storage.saver();
    for round in 1..=50u8 {
        assert!(saver.save_player(11, data(f32::from(round), round)));
        assert_eq!(
            load(&saver, 11)?,
            PlayerOutcome::Found(Box::new(data(f32::from(round), round)))
        );
        if round % 10 == 0 {
            saver.flush();
        }
    }
    storage.close();
    let bytes = player::read(&dir.path().join(PLAYERS_DIR), 11)?.ok_or("no file")?;
    assert_eq!(player::decode(&bytes, 11)?.data, data(50.0, 50));
    Ok(())
}

#[test]
fn a_damaged_file_is_set_aside_and_the_player_starts_again() -> TestResult {
    let dir = TempDir::new("players-damaged");
    let lines = Arc::new(Lines::default());
    {
        let storage = start(&dir, &lines)?;
        assert!(storage.saver().save_player(12, data(1.0, 1)));
        storage.close();
    }
    let players = dir.path().join(PLAYERS_DIR);
    let file = players.join("12.lsp");
    let mut bytes = std::fs::read(&file)?;
    if let Some(b) = bytes.get_mut(40) {
        *b ^= 0x40;
    }
    std::fs::write(&file, &bytes)?;
    std::fs::write(
        players.join("13.lsp"),
        player::encode(14, 0, &data(1.0, 1))?,
    )?;
    let storage = start(&dir, &lines)?;
    let saver = storage.saver();
    assert!(matches!(load(&saver, 12)?, PlayerOutcome::SetAside(_)));
    assert!(matches!(load(&saver, 13)?, PlayerOutcome::SetAside(_)));
    assert_eq!(load(&saver, 12)?, PlayerOutcome::New);
    let aside: Vec<String> = std::fs::read_dir(&players)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".broken-"))
        .collect();
    assert_eq!(aside.len(), 2, "{aside:?}");
    let twelve = aside
        .iter()
        .find(|n| n.starts_with("12.lsp.broken-"))
        .ok_or("12 was not set aside")?;
    assert_eq!(std::fs::read(players.join(twelve))?, bytes);
    let stats = storage.close();
    assert_eq!(stats.players_set_aside, 2);
    assert_eq!(lines.count(Severity::Warn), 2);
    Ok(())
}

#[test]
fn an_unreadable_file_fails_the_load_and_is_left_in_place() -> TestResult {
    let dir = TempDir::new("players-unreadable");
    let lines = Arc::new(Lines::default());
    let storage = start(&dir, &lines)?;
    let players = dir.path().join(PLAYERS_DIR);
    std::fs::create_dir_all(players.join("15.lsp"))?;
    let saver = storage.saver();
    assert!(matches!(load(&saver, 15)?, PlayerOutcome::Failed(_)));
    assert!(players.join("15.lsp").is_dir());
    assert!(saver.save_player(15, data(1.0, 1)));
    let stats = storage.close();
    assert!(stats.players_failed >= 2, "{stats:?}");
    assert!(lines.count(Severity::Error) >= 2);
    Ok(())
}
