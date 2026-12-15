use lesslands_net::session::SessionId;
use lesslands_proto::packets::block::block_event;
use lesslands_proto::packets::crafting::furnace_container;
use lesslands_proto::packets::inventory::{ContainerClose, FullContainerName, container};
use lesslands_proto::packets::item::ItemInstance;
use lesslands_proto::packets::sound::sound_event;
use lesslands_proto::packets::stack_request::{
    SlotRef, StackAction, StackRequest, StackResponse, status,
};
use lesslands_proto::packets::{ItemStackRequest, ServerPacket};
use lesslands_sim::chest::{self, Chest, Kind};
use lesslands_sim::inventory::Place;
use lesslands_types::BlockPos;
use lesslands_world::PropertyValue;
use lesslands_world::nbt::{self, Encoding, Tag};

use super::players_tests::{AnyResult, Server, TempWorld, TestResult, XUID};
use super::{Game, Session};

const OTHER: u64 = XUID + 1;
const STRIKE_GAP: usize = 6;

fn with<R>(
    server: &mut Server,
    id: SessionId,
    f: impl FnOnce(&mut Game, &mut Session) -> R,
) -> AnyResult<R> {
    let mut s = server.game.sessions.remove(&id).ok_or("no session")?;
    let out = f(&mut server.game, &mut s);
    server.game.sessions.insert(id, s);
    Ok(out)
}

fn spot(server: &Server, id: SessionId, dx: i32) -> AnyResult<BlockPos> {
    let view = server
        .game
        .sessions
        .get(&id)
        .and_then(|s| s.view.as_ref())
        .ok_or("no view")?;
    let feet = view.player.feet();
    Ok(BlockPos::new(
        feet.x.floor() as i32 + dx,
        feet.y.floor() as i32,
        feet.z.floor() as i32,
    ))
}

fn put_block(server: &mut Server, id: SessionId, pos: BlockPos, name: &str) -> TestResult {
    let state = server
        .game
        .states
        .default_state(name)
        .ok_or("no such block")?;
    server
        .game
        .region
        .set_block(pos, state)
        .map_err(|e| format!("{e:?}"))?;
    with(server, id, |g, s| g.chest_placed(s, pos))?;
    server.step()
}

fn remove_block(server: &mut Server, id: SessionId, pos: BlockPos) -> TestResult {
    let air = server.game.states.air();
    server
        .game
        .region
        .set_block(pos, air)
        .map_err(|e| format!("{e:?}"))?;
    with(server, id, |g, s| g.block_removed(s, pos))?;
    server.step()
}

fn open(server: &mut Server, id: SessionId, pos: BlockPos) -> AnyResult<u8> {
    let state = server.game.region.block(pos).ok_or("no block")?;
    with(server, id, |g, s| g.open_container(s, pos, state))?;
    server.step()?;
    server
        .game
        .sessions
        .get(&id)
        .and_then(|s| s.view.as_ref())
        .and_then(|v| v.container.window_id())
        .ok_or_else(|| "nothing opened".into())
}

fn close(server: &mut Server, id: SessionId, window_id: u8) -> TestResult {
    server.send(
        id,
        ContainerClose {
            window_id,
            container_type: 0,
            server_side: false,
        }
        .into(),
    )?;
    server.step()
}

fn net(server: &Server, id: SessionId, place: Place) -> i32 {
    server
        .game
        .sessions
        .get(&id)
        .and_then(|s| s.view.as_ref())
        .and_then(|v| v.inventory.get(place))
        .map_or(0, |s| s.net_id)
}

fn at(container: u8, slot: u8, stack_network_id: i32) -> SlotRef {
    SlotRef {
        container: FullContainerName::of(container),
        slot,
        stack_network_id,
    }
}

fn request(
    server: &mut Server,
    id: SessionId,
    request_id: i32,
    actions: Vec<StackAction>,
) -> AnyResult<StackResponse> {
    server.send(
        id,
        ItemStackRequest {
            requests: vec![StackRequest {
                request_id,
                actions,
                filter_strings: Vec::new(),
                filter_cause: 0,
            }],
        }
        .into(),
    )?;
    server.step()?;
    server
        .packets(id)
        .iter()
        .rev()
        .find_map(|p| match p {
            ServerPacket::ItemStackResponse(r) => r
                .responses
                .iter()
                .find(|r| r.request_id == request_id)
                .cloned(),
            _ => None,
        })
        .ok_or_else(|| "no response".into())
}

fn put(
    server: &mut Server,
    id: SessionId,
    request_id: i32,
    count: u8,
    container: u8,
    slot: u8,
) -> AnyResult<StackResponse> {
    let source = at(container::HOTBAR, 0, net(server, id, Place::Main(0)));
    request(
        server,
        id,
        request_id,
        vec![StackAction::Place {
            count,
            source,
            destination: at(container, slot, 0),
        }],
    )
}

fn content(server: &Server, id: SessionId, window: u8) -> Option<Vec<ItemInstance>> {
    server.packets(id).iter().rev().find_map(|p| match p {
        ServerPacket::InventoryContent(c) if c.window_id == u32::from(window) => {
            Some(c.content.clone())
        }
        _ => None,
    })
}

fn slot_seen(server: &Server, id: SessionId, window: u8, slot: u32) -> Option<ItemInstance> {
    server.packets(id).iter().rev().find_map(|p| match p {
        ServerPacket::InventorySlot(s) if s.window_id == u32::from(window) && s.slot == slot => {
            Some(s.new_item.clone())
        }
        ServerPacket::InventoryContent(c) if c.window_id == u32::from(window) => {
            c.content.get(usize::try_from(slot).ok()?).cloned()
        }
        _ => None,
    })
}

fn lid_events(server: &Server, id: SessionId, pos: BlockPos, data: i32) -> usize {
    server
        .packets(id)
        .iter()
        .filter(|p| {
            matches!(p, ServerPacket::BlockEvent(e)
                if (e.position.x, e.position.y, e.position.z) == (pos.x, pos.y, pos.z)
                    && e.event_type == block_event::CHANGE_CHEST_STATE
                    && e.event_data == data)
        })
        .count()
}

fn sounds(server: &Server, id: SessionId, name: &str) -> usize {
    server
        .packets(id)
        .iter()
        .filter(|p| matches!(p, ServerPacket::LevelSoundEvent(e) if e.sound == name))
        .count()
}

fn server_closes(server: &Server, id: SessionId) -> usize {
    server
        .packets(id)
        .iter()
        .filter(|p| matches!(p, ServerPacket::ContainerClose(c) if c.server_side))
        .count()
}

fn stored(server: &Server, pos: BlockPos) -> Option<Chest> {
    server
        .game
        .region
        .chunk(pos.chunk())?
        .block_entity(pos)
        .and_then(|r| Chest::from_record(r, &server.game.item_table))
}

fn stored_count(server: &Server, pos: BlockPos, slot: usize) -> u8 {
    stored(server, pos)
        .and_then(|c| c.slots.get(slot).copied().flatten())
        .map_or(0, |s| s.count)
}

fn actor_data(server: &Server, id: SessionId, pos: BlockPos) -> Option<Tag> {
    server.packets(id).iter().rev().find_map(|p| match p {
        ServerPacket::BlockActorData(d)
            if (d.position.x, d.position.y, d.position.z) == (pos.x, pos.y, pos.z) =>
        {
            nbt::read(&d.nbt, Encoding::NetworkLittleEndian)
                .ok()
                .map(|(_, t)| t)
        }
        _ => None,
    })
}

fn int(tag: &Tag, key: &str) -> Option<i32> {
    match tag {
        Tag::Compound(fields) => fields.iter().find_map(|(k, v)| match v {
            Tag::Int(i) if &**k == key => Some(*i),
            _ => None,
        }),
        _ => None,
    }
}

fn item(server: &Server, name: &str) -> i32 {
    server
        .game
        .item_table
        .by_name(name)
        .and_then(|i| server.game.item_table.get(i))
        .map_or(0, |d| i32::from(d.network_id))
}

#[test]
fn two_viewers_share_a_chest_and_a_stale_request_is_refused_and_resynced() -> TestResult {
    let world = TempWorld::new("chest-viewers");
    let mut server = Server::start(&world.0)?;
    let (a, _) = server.join(XUID)?;
    let (b, _) = server.join(OTHER)?;
    let pos = spot(&server, a, 2)?;
    put_block(&mut server, a, pos, "minecraft:chest")?;
    server.game.give("P77", "cobblestone", 20)?;
    server.game.give("P78", "dirt", 5)?;
    server.step()?;
    let wa = open(&mut server, a, pos)?;
    let wb = open(&mut server, b, pos)?;
    for id in [a, b] {
        let opened = server.packets(id).iter().any(|p| {
            matches!(p, ServerPacket::ContainerOpen(o) if o.container_type == 0 && (o.position.x, o.position.y, o.position.z) == (pos.x, pos.y, pos.z))
        });
        assert!(opened);
        assert_eq!(lid_events(&server, id, pos, 1), 1);
        assert_eq!(sounds(&server, id, sound_event::CHEST_OPEN), 1);
    }
    assert_eq!(content(&server, a, wa).map(|c| c.len()), Some(chest::SLOTS));
    assert_eq!(content(&server, b, wb).map(|c| c.len()), Some(chest::SLOTS));

    let r = put(&mut server, a, -1, 20, container::LEVEL_ENTITY, 3)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    server.step()?;
    let cobble = item(&server, "minecraft:cobblestone");
    let seen = slot_seen(&server, b, wb, 3).ok_or("b saw nothing")?;
    assert_eq!((i32::from(seen.network_id), seen.count), (cobble, 20));
    assert_eq!(stored_count(&server, pos, 3), 20);

    let contents_before = server
        .packets(b)
        .iter()
        .filter(|p| matches!(p, ServerPacket::InventoryContent(c) if c.window_id == u32::from(wb)))
        .count();
    let r = put(&mut server, b, -1, 5, container::LEVEL_ENTITY, 3)?;
    assert_eq!(r.status, status::ERROR);
    server.step()?;
    let contents_after = server
        .packets(b)
        .iter()
        .filter(|p| matches!(p, ServerPacket::InventoryContent(c) if c.window_id == u32::from(wb)))
        .count();
    assert_eq!(contents_after, contents_before + 1, "b is resynced");
    assert_eq!(
        content(&server, b, wb).and_then(|c| c.get(3).map(|i| i.count)),
        Some(20)
    );
    assert_eq!(stored_count(&server, pos, 3), 20);

    let fresh = net(&server, b, Place::Block(3));
    let r = request(
        &mut server,
        b,
        -3,
        vec![StackAction::Take {
            count: 8,
            source: at(container::LEVEL_ENTITY, 3, fresh),
            destination: at(container::HOTBAR, 1, 0),
        }],
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    server.step()?;
    assert_eq!(slot_seen(&server, a, wa, 3).map(|i| i.count), Some(12));
    assert_eq!(stored_count(&server, pos, 3), 12);
    let held = |server: &Server, id, place| {
        server
            .game
            .sessions
            .get(&id)
            .and_then(|s| s.view.as_ref())
            .and_then(|v| v.inventory.get(place))
            .map_or(0, |s| s.stack.count)
    };
    assert_eq!(held(&server, a, Place::Main(0)), 0);
    assert_eq!(held(&server, b, Place::Main(1)), 8);
    assert_eq!(held(&server, b, Place::Main(0)), 5);

    close(&mut server, a, wa)?;
    assert_eq!(lid_events(&server, b, pos, 0), 0);
    close(&mut server, b, wb)?;
    for id in [a, b] {
        assert_eq!(lid_events(&server, id, pos, 0), 1);
        assert_eq!(sounds(&server, id, sound_event::CHEST_CLOSED), 1);
    }
    assert_eq!(server.game.open_chests(), 0);
    server.stop()?;
    Ok(())
}

#[test]
fn a_double_chest_opens_as_54_slots_and_breaking_a_half_unpairs_it() -> TestResult {
    let world = TempWorld::new("chest-double");
    let mut server = Server::start(&world.0)?;
    let (a, _) = server.join(XUID)?;
    let first = spot(&server, a, 2)?;
    put_block(&mut server, a, first, "minecraft:chest")?;
    let state = server.game.region.block(first).ok_or("no chest")?;
    let facing = server
        .game
        .states
        .state(state)
        .and_then(|b| {
            b.properties.iter().find_map(|(k, v)| match v {
                PropertyValue::String(s) if &**k == chest::FACING => chest::facing(s),
                _ => None,
            })
        })
        .ok_or("no facing")?;
    let second = chest::neighbours(first, facing)[1].ok_or("no side")?;
    put_block(&mut server, a, second, "minecraft:chest")?;
    assert_eq!(stored(&server, first).and_then(|c| c.pair), Some(second));
    assert_eq!(stored(&server, second).and_then(|c| c.pair), Some(first));
    for (half, other) in [(first, second), (second, first)] {
        let tag = actor_data(&server, a, half).ok_or("no block entity data")?;
        assert_eq!(int(&tag, "pairx"), Some(other.x));
        assert_eq!(int(&tag, "pairz"), Some(other.z));
        assert_eq!(int(&tag, "x"), Some(half.x));
    }
    let lead_is_second = chest::leads(second, facing, first);
    assert!(lead_is_second);

    server.game.give("P77", "stone", 7)?;
    server.step()?;
    let window = open(&mut server, a, first)?;
    assert_eq!(
        content(&server, a, window).map(|c| c.len()),
        Some(chest::DOUBLE_SLOTS)
    );
    assert_eq!(lid_events(&server, a, first, 1), 1);
    assert_eq!(lid_events(&server, a, second, 1), 1);
    let r = put(&mut server, a, -1, 7, container::LEVEL_ENTITY, 40)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(stored_count(&server, first, 13), 7);
    assert!(stored(&server, second).is_some_and(|c| c.is_empty()));
    let r = put(&mut server, a, -3, 1, container::LEVEL_ENTITY, 54)?;
    assert_eq!(r.status, status::ERROR);

    remove_block(&mut server, a, second)?;
    assert_eq!(server_closes(&server, a), 1);
    assert_eq!(stored(&server, second), None);
    assert_eq!(stored(&server, first).and_then(|c| c.pair), None);
    assert_eq!(stored_count(&server, first, 13), 7);
    let tag = actor_data(&server, a, first).ok_or("no unpairing data")?;
    assert_eq!(int(&tag, "pairx"), None);
    assert_eq!(server.game.open_chests(), 0);

    let window = open(&mut server, a, first)?;
    assert_eq!(
        content(&server, a, window).map(|c| c.len()),
        Some(chest::SLOTS)
    );
    assert_eq!(slot_seen(&server, a, window, 13).map(|i| i.count), Some(7));

    let stone = item(&server, "minecraft:stone");
    remove_block(&mut server, a, first)?;
    server.step()?;
    let dropped: u16 = server
        .packets(a)
        .iter()
        .filter_map(|p| match p {
            ServerPacket::AddItemActor(add) if i32::from(add.item.network_id) == stone => {
                Some(add.item.count)
            }
            _ => None,
        })
        .sum();
    assert_eq!(dropped, 7);
    assert_eq!(stored(&server, first), None);
    assert_eq!(server_closes(&server, a), 2);
    server.stop()?;
    Ok(())
}

#[test]
fn hostile_chest_requests_are_refused_and_counted_as_strikes() -> TestResult {
    let world = TempWorld::new("chest-hostile");
    let mut server = Server::start(&world.0)?;
    let (a, _) = server.join(XUID)?;
    let pos = spot(&server, a, 2)?;
    put_block(&mut server, a, pos, "minecraft:chest")?;
    server.game.give("P77", "stone", 3)?;
    server.step()?;
    let hostile = [
        (container::LEVEL_ENTITY, 27),
        (container::BARREL, 0),
        (furnace_container::FUEL, 1),
        (container::LEVEL_ENTITY, 200),
        (container::LEVEL_ENTITY, 30),
    ];
    let r = put(&mut server, a, -1, 1, container::LEVEL_ENTITY, 0)?;
    assert_eq!(r.status, status::ERROR, "no window yet");
    for _ in 0..STRIKE_GAP {
        server.step()?;
    }
    open(&mut server, a, pos)?;
    for (n, (container, slot)) in (0i32..).zip(hostile) {
        assert!(!server.ended.contains_key(&a), "kicked too early at {n}");
        let r = put(&mut server, a, -3 - 2 * n, 1, container, slot)?;
        assert_eq!(r.status, status::ERROR);
        for _ in 0..STRIKE_GAP {
            server.step()?;
        }
    }
    assert!(server.ended.contains_key(&a), "five invalid requests kick");
    assert!(stored(&server, pos).is_none_or(|c| c.is_empty()));
    server.stop()?;
    Ok(())
}

#[test]
fn a_chest_viewer_who_walks_away_is_closed_and_later_requests_only_fail() -> TestResult {
    let world = TempWorld::new("chest-far");
    let mut server = Server::start(&world.0)?;
    let (a, _) = server.join(XUID)?;
    let pos = spot(&server, a, 2)?;
    put_block(&mut server, a, pos, "minecraft:chest")?;
    server.game.give("P77", "stone", 3)?;
    server.step()?;
    open(&mut server, a, pos)?;
    server.walk(a, 80)?;
    assert_eq!(server_closes(&server, a), 1);
    assert_eq!(lid_events(&server, a, pos, 0), 1);
    for n in 0..7 {
        let r = put(&mut server, a, -1 - 2 * n, 1, container::LEVEL_ENTITY, 0)?;
        assert_eq!(r.status, status::ERROR);
        for _ in 0..STRIKE_GAP {
            server.step()?;
        }
    }
    assert!(
        !server.ended.contains_key(&a),
        "a closed window is no strike"
    );
    assert!(stored(&server, pos).is_none());
    server.stop()?;
    Ok(())
}

#[test]
fn a_barrel_opens_its_lid_through_the_block_state() -> TestResult {
    let world = TempWorld::new("barrel");
    let mut server = Server::start(&world.0)?;
    let (a, _) = server.join(XUID)?;
    let pos = spot(&server, a, 2)?;
    put_block(&mut server, a, pos, "minecraft:barrel")?;
    let open_bit = |server: &Server| {
        server
            .game
            .region
            .block(pos)
            .and_then(|id| server.game.states.state(id))
            .and_then(|b| {
                b.properties.iter().find_map(|(k, v)| match v {
                    PropertyValue::Byte(x) if &**k == chest::OPEN_BIT => Some(*x),
                    _ => None,
                })
            })
    };
    assert_eq!(open_bit(&server), Some(0));
    let window = open(&mut server, a, pos)?;
    assert_eq!(open_bit(&server), Some(1));
    assert_eq!(sounds(&server, a, sound_event::BARREL_OPEN), 1);
    assert_eq!(
        content(&server, a, window).map(|c| c.len()),
        Some(chest::SLOTS)
    );
    server.game.give("P77", "stone", 2)?;
    server.step()?;
    let r = put(&mut server, a, -1, 2, Kind::Barrel.container(), 26)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(stored_count(&server, pos, 26), 2);
    close(&mut server, a, window)?;
    assert_eq!(open_bit(&server), Some(0));
    assert_eq!(sounds(&server, a, sound_event::BARREL_CLOSE), 1);
    server.stop()?;
    Ok(())
}
