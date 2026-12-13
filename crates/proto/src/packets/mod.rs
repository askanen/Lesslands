pub mod chunk;
pub mod common;
pub mod diagnostics;
pub mod item;
pub mod limits;
pub mod login;
pub mod movement;
mod nbt;
pub mod network_settings;
pub mod player_auth_input;
pub mod registries;
pub mod resource_packs;
pub mod spawn;
pub mod start_game;

pub const PROTOCOL_VERSION: i32 = 2259;
pub const GAME_VERSION: &str = "1.26.70";
