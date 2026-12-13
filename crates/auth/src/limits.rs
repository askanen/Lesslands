use crate::json::Limits;

pub const MAX_CONNECTION_REQUEST_LEN: usize = 2 * 1024 * 1024;
pub const MAX_ENVELOPE_LEN: usize = 64 * 1024;
pub const MAX_TOKEN_LEN: usize = 16 * 1024;
pub const MAX_CERTIFICATE_LEN: usize = 32 * 1024;
pub const MAX_CLIENT_DATA_LEN: usize = MAX_CONNECTION_REQUEST_LEN;
pub const MAX_ASSERTION_LEN: usize = 32 * 1024;

pub const MAX_JWS_HEADER_LEN: usize = 4 * 1024;
pub const MAX_SIGNATURE_LEN: usize = 512;

pub const MAX_JWKS_LEN: usize = 64 * 1024;
pub const MAX_JWKS_KEYS: usize = 16;
pub const MAX_KEY_ID_LEN: usize = 128;
pub const MIN_RSA_BITS: usize = 2048;
pub const MAX_RSA_BITS: usize = 4096;

pub const CLOCK_LEEWAY_SECS: u64 = 60;
pub const MAX_AUDIENCES: usize = 16;
pub const MAX_NAME_CHARS: usize = 16;
pub const MAX_NAME_LEN: usize = 64;
pub const MAX_XUID_LEN: usize = 19;
pub const MAX_PLAYFAB_ID_LEN: usize = 64;
pub const MAX_TITLE_ID_LEN: usize = 16;
pub const MAX_CLIENT_KEY_LEN: usize = 256;

pub const MAX_JSON_DEPTH: usize = 16;
pub const MAX_JSON_NUMBER_LEN: usize = 64;

pub const MAX_IMAGE_SIDE: u32 = 512;
pub const MAX_SKIN_IMAGE_LEN: usize = 256 * 1024;
pub const MAX_CAPE_IMAGE_LEN: usize = 64 * 1024;
pub const MAX_ANIMATIONS: usize = 16;
pub const MAX_ANIMATION_FRAMES: f64 = 1024.0;
pub const MAX_SKIN_JSON_LEN: usize = 256 * 1024;
pub const MAX_SKIN_ANIMATION_DATA_LEN: usize = 64 * 1024;
pub const MAX_PERSONA_PIECES: usize = 64;
pub const MAX_PIECE_TINT_COLORS: usize = 64;
pub const MAX_TINT_COLORS_PER_PIECE: usize = 4;

pub const MAX_GAME_VERSION_LEN: usize = 32;
pub const MAX_LANGUAGE_CODE_LEN: usize = 35;
pub const MAX_DEVICE_TEXT_LEN: usize = 128;
pub const MAX_SERVER_ADDRESS_LEN: usize = 255;
pub const MAX_SKIN_TEXT_LEN: usize = 256;
pub const MAX_SHORT_TEXT_LEN: usize = 64;
pub const MAX_COLOR_LEN: usize = 16;

pub(crate) const HEADER_JSON: Limits = Limits {
    max_depth: 4,
    max_values: 64,
};
pub(crate) const ENVELOPE_JSON: Limits = Limits {
    max_depth: 4,
    max_values: 32,
};
pub(crate) const TOKEN_JSON: Limits = Limits {
    max_depth: 4,
    max_values: 256,
};
pub(crate) const CLIENT_DATA_JSON: Limits = Limits {
    max_depth: MAX_JSON_DEPTH,
    max_values: 4096,
};
pub(crate) const SKIN_JSON: Limits = Limits {
    max_depth: MAX_JSON_DEPTH,
    max_values: 65_536,
};
pub(crate) const JWKS_JSON: Limits = Limits {
    max_depth: 4,
    max_values: 1024,
};
