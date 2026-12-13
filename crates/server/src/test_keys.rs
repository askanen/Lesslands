use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use lesslands_auth::{AUDIENCE, ISSUER, Jwks, VerifiedIdentity, verify_token};
use rsa::sha2::Sha256;
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey};

pub const NOW_UNIX: u64 = 1_765_600_000;

const RSA_PRIMES: [&str; 2] = [
    "f4d11af82c17546fae83d4bafefbffe47f10f82818b290ea38ec2525c295edc3\
     43da80fea69399b3c1579b90a94d80d4409d58e66fdac6815cf46cbc8958d5d1\
     44a661bb0210e525df6780c30f70efcb04dadcaec4e8251647044863c50fb30a\
     24a3716036d11239caa1d2742dff16abfe64257841ec4d7d6f288ec97b31434b",
    "c296ec6edff6f0885e890becbeb6ed4976cc4ef4cb4bd5b01a14adc63e99da22\
     11512addf362ed1f628d206d667d7d7e9768a967abf7f9b5d4c7805d3f686cb7\
     a8c95ca06c69e00d0bc5cfecca541cff53e65db1509830c0c5787dee012cfde5\
     8d32da92ac99da2510b6c91334f04fa7158fb68682592ca92ecc01cae184541d",
];
const P384_SPKI_PREFIX: [u8; 23] = [
    0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b,
    0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
];

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|pair| std::str::from_utf8(pair).ok())
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

fn rsa_key() -> AnyResult<PrivateKey> {
    let [p, q] = RSA_PRIMES;
    Ok(PrivateKey::from_p_q(
        BoxedUint::from_be_slice(&hex(p), 1024)?,
        BoxedUint::from_be_slice(&hex(q), 1024)?,
        BoxedUint::from(65_537u64),
    )?)
}

pub fn jwks_json() -> AnyResult<String> {
    let key = rsa_key()?;
    let public = key.as_public_key();
    let e: Vec<u8> = public
        .e()
        .to_be_bytes()
        .iter()
        .copied()
        .skip_while(|b| *b == 0)
        .collect();
    Ok(format!(
        r#"{{"keys":[{{"kty":"RSA","kid":"K1","n":"{}","e":"{}"}}]}}"#,
        Base64UrlUnpadded::encode_string(&public.n().to_be_bytes()),
        Base64UrlUnpadded::encode_string(&e)
    ))
}

pub fn identity() -> AnyResult<VerifiedIdentity> {
    let player = p384::ecdsa::SigningKey::from_slice(&[0x11; 48])?;
    let point = player.verifying_key().to_sec1_point(false);
    let mut der = P384_SPKI_PREFIX.to_vec();
    der.extend_from_slice(point.as_bytes());
    let claims = format!(
        r#"{{"iss":"{ISSUER}","aud":"{AUDIENCE}","exp":{},"nbf":{NOW_UNIX},"iat":{NOW_UNIX},"cpk":"{}","xid":"2535400000000001","xname":"Test"}}"#,
        NOW_UNIX + 3600,
        Base64::encode_string(&der)
    );
    let input = format!(
        "{}.{}",
        Base64UrlUnpadded::encode_string(br#"{"alg":"RS256","kid":"K1"}"#),
        Base64UrlUnpadded::encode_string(claims.as_bytes())
    );
    let signature = rsa_key()?.pkcs1v15_sign::<Sha256>(input.as_bytes())?;
    let token = format!("{input}.{}", Base64UrlUnpadded::encode_string(&signature));
    let jwks = Jwks::from_json(jwks_json()?.as_bytes())?;
    Ok(verify_token(&token, &jwks, NOW_UNIX)?)
}
