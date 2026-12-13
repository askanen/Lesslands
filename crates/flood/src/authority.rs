use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use lesslands_auth::{AUDIENCE, ISSUER};
use lesslands_net::nethernet::cert::DtlsIdentity;
use lesslands_net::nethernet::identity::fingerprint_payload;
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use rsa::sha2::{Digest, Sha256, Sha384};
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey};

use crate::util::unix_now;

pub type AnyError = Box<dyn std::error::Error + Send + Sync>;

pub const KEY_ID: &str = "lesslands-flood";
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

fn b64url(bytes: &[u8]) -> String {
    Base64UrlUnpadded::encode_string(bytes)
}

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|pair| std::str::from_utf8(pair).ok())
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

pub struct Authority {
    rsa: PrivateKey,
}

pub struct Player {
    pub key: SigningKey,
    pub xuid: String,
    pub name: String,
}

impl Player {
    pub fn new(seed: u64) -> Result<Self, AnyError> {
        let mut secret = Sha384::new()
            .chain_update(b"lesslands-flood-player")
            .chain_update(seed.to_le_bytes())
            .finalize();
        if let Some(first) = secret.first_mut() {
            *first = 0x01;
        }
        Ok(Self {
            key: SigningKey::from_slice(&secret)?,
            xuid: format!("{}", 2_535_400_000_000_000u64 + seed % 1_000_000),
            name: format!("Flood{seed}"),
        })
    }

    fn cpk(&self) -> String {
        let point = self.key.verifying_key().to_sec1_point(false);
        let mut der = P384_SPKI_PREFIX.to_vec();
        der.extend_from_slice(point.as_bytes());
        Base64::encode_string(&der)
    }
}

impl Authority {
    pub fn new() -> Result<Self, AnyError> {
        let [p, q] = RSA_PRIMES;
        let rsa = PrivateKey::from_p_q(
            BoxedUint::from_be_slice(&hex(p), 1024)?,
            BoxedUint::from_be_slice(&hex(q), 1024)?,
            BoxedUint::from(65_537u64),
        )?;
        Ok(Self { rsa })
    }

    pub fn jwks_json(&self) -> String {
        let public = self.rsa.as_public_key();
        let e: Vec<u8> = public
            .e()
            .to_be_bytes()
            .iter()
            .copied()
            .skip_while(|b| *b == 0)
            .collect();
        format!(
            r#"{{"keys":[{{"kty":"RSA","kid":"{KEY_ID}","n":"{}","e":"{}"}}]}}"#,
            b64url(&public.n().to_be_bytes()),
            b64url(&e)
        )
    }

    pub fn token(&self, player: &Player) -> Result<String, AnyError> {
        let now = unix_now();
        let issued = now.saturating_sub(60);
        let claims = format!(
            r#"{{"iss":"{ISSUER}","aud":"{AUDIENCE}","exp":{},"nbf":{issued},"iat":{issued},"cpk":"{}","xid":"{}","xname":"{}"}}"#,
            now + 3600,
            player.cpk(),
            player.xuid,
            player.name,
        );
        let input = format!(
            "{}.{}",
            b64url(format!(r#"{{"alg":"RS256","kid":"{KEY_ID}"}}"#).as_bytes()),
            b64url(claims.as_bytes())
        );
        Ok(format!(
            "{input}.{}",
            b64url(&self.rsa.pkcs1v15_sign::<Sha256>(input.as_bytes())?)
        ))
    }

    pub fn assertion(&self, player: &Player, dtls: &DtlsIdentity) -> Result<String, AnyError> {
        let token = self.token(player)?;
        let header = b64url(br#"{"alg":"ES384"}"#);
        let payload = fingerprint_payload(&[dtls.fingerprint()]);
        let signing_input = format!("{header}.{}", b64url(payload.as_bytes()));
        let signature: Signature = player.key.sign(signing_input.as_bytes());
        let detached = format!("{header}..{}", b64url(&signature.to_bytes()));
        let inner = format!(r#"{{"fingerprints":"{detached}","token":"{token}"}}"#);
        Ok(wrap_assertion(&inner.replace('"', "\\\"")))
    }

    pub fn connection_request(&self, player: &Player) -> Result<Vec<u8>, AnyError> {
        let envelope = format!(
            r#"{{"AuthenticationType":0,"Certificate":"","Token":"{}"}}"#,
            self.token(player)?
        );
        let skin = Base64::encode_string(&[0x5A; 64 * 64 * 4]);
        let patch =
            Base64::encode_string(br#"{"geometry":{"default":"geometry.humanoid.custom"}}"#);
        let data = format!(
            r#"{{"GameVersion":"1.26.70","DeviceOS":7,"LanguageCode":"en_US","SkinId":"flood.skin","SkinImageWidth":64,"SkinImageHeight":64,"SkinData":"{skin}","SkinResourcePatch":"{patch}","SelfSignedId":"05601fd2-9c71-30b1-b174-5fa11b9de09f","PlayFabId":"0123456789abcdef"}}"#
        );
        let header = format!(r#"{{"alg":"ES384","x5u":"{}"}}"#, player.cpk());
        let input = format!("{}.{}", b64url(header.as_bytes()), b64url(data.as_bytes()));
        let signature: Signature = player.key.sign(input.as_bytes());
        let jwt = format!("{input}.{}", b64url(&signature.to_bytes()));
        let mut out = Vec::new();
        for part in [envelope.as_bytes(), jwt.as_bytes()] {
            out.extend_from_slice(&i32::try_from(part.len())?.to_le_bytes());
            out.extend_from_slice(part);
        }
        Ok(out)
    }
}

pub fn wrap_assertion(escaped_inner: &str) -> String {
    let outer = format!(
        r#"{{"assertion":"{escaped_inner}","idp":{{"domain":"auth.example","protocol":"default"}}}}"#
    );
    Base64::encode_string(outer.as_bytes())
}

pub fn raw_identity(json: &[u8]) -> String {
    Base64::encode_string(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwks_is_accepted_by_auth() -> Result<(), AnyError> {
        let authority = Authority::new()?;
        let set = lesslands_auth::Jwks::from_json(authority.jwks_json().as_bytes())?;
        assert_eq!(set.len(), 1);
        Ok(())
    }

    #[test]
    fn players_differ_by_seed() -> Result<(), AnyError> {
        let (a, b) = (Player::new(1)?, Player::new(2)?);
        assert_ne!(a.xuid, b.xuid);
        assert_ne!(a.cpk(), b.cpk());
        Ok(())
    }
}
