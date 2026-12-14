#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

mod b64;
mod client_data;
mod error;
mod fields;
mod json;
mod jwks;
mod jws;
mod key;
pub mod limits;
mod login;
mod token;

#[cfg(test)]
mod test_util;

#[cfg(test)]
mod properties;

pub use client_data::{ClientData, PersonaPiece, PieceTintColor, Skin, SkinAnimation, SkinImage};
pub use error::{AuthError, FieldProblem, JsonError, JwksError, JwksFileError, Part};
pub use jwks::Jwks;
pub use key::ClientKey;
pub use login::{VerifiedLogin, verify_login};
pub use token::{AUDIENCE, ISSUER, VerifiedIdentity, verify_assertion, verify_token};

#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing {
    pub fn json(data: &[u8]) -> bool {
        crate::json::parse(data, crate::limits::CLIENT_DATA_JSON).is_ok()
    }

    pub fn client_data(data: &[u8]) -> bool {
        crate::client_data::from_json(data).is_ok()
    }

    pub fn token_claims(data: &[u8], now_unix: u64) -> bool {
        crate::token::identity_from_json(data, now_unix).is_ok()
    }
}
