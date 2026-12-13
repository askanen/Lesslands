#![no_main]

use std::sync::OnceLock;

use lesslands_auth::{Jwks, fuzzing, verify_assertion, verify_login};
use libfuzzer_sys::fuzz_target;

const NOW: u64 = 1_765_600_000;

fn jwks() -> Option<&'static Jwks> {
    static JWKS: OnceLock<Option<Jwks>> = OnceLock::new();
    JWKS.get_or_init(|| {
        let modulus = format!("{}_w", "_".repeat(340));
        let json = format!(r#"{{"keys":[{{"kty":"RSA","kid":"fuzz","n":"{modulus}","e":"AQAB"}}]}}"#);
        Jwks::from_json(json.as_bytes()).ok()
    })
    .as_ref()
}

fuzz_target!(|data: &[u8]| {
    let Some(jwks) = jwks() else {
        return;
    };
    let Some((&mode, input)) = data.split_first() else {
        return;
    };
    match mode % 6 {
        0 => {
            let _ = verify_login(input, jwks, NOW);
        }
        1 => {
            if let Ok(text) = std::str::from_utf8(input) {
                let _ = verify_assertion(text, b"{}", jwks, NOW);
            }
        }
        2 => {
            let _ = Jwks::from_json(input);
        }
        3 => {
            fuzzing::client_data(input);
        }
        4 => {
            fuzzing::token_claims(input, NOW);
        }
        _ => {
            fuzzing::json(input);
        }
    }
});
