use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use p384::elliptic_curve::Generate;
use p384::elliptic_curve::zeroize::Zeroizing;
use p384::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};

use super::json;
use super::sdp::{FINGERPRINT_ALGORITHM, Fingerprint};

pub const MAX_PEM_LEN: usize = 4096;
pub const MAX_DOMAIN_LEN: usize = 253;
pub const DEFAULT_DOMAIN: &str = "self";
pub const TOKEN_LIFETIME_SECS: u64 = 3600;
pub const TOKEN_REFRESH_AFTER_SECS: u64 = 1800;
pub const IDP_PROTOCOL: &str = "default";

const JWS_HEADER: &str = r#"{"alg":"ES384"}"#;
const SEC1_PEM_LABEL: &str = "-----BEGIN EC PRIVATE KEY-----";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    KeyGeneration,
    PemTooLarge { len: usize, max: usize },
    InvalidPem,
    PemEncoding,
    PublicKeyEncoding,
    Signing,
    InvalidDomain,
    NoFingerprint,
    Io(ErrorKind),
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeyGeneration => f.write_str("key generation failed"),
            Self::PemTooLarge { len, max } => write!(f, "PEM of {len} bytes exceeds {max}"),
            Self::InvalidPem => f.write_str("not a P-384 private key in PKCS#8 or SEC1 PEM"),
            Self::PemEncoding => f.write_str("PEM encoding failed"),
            Self::PublicKeyEncoding => f.write_str("public key encoding failed"),
            Self::Signing => f.write_str("signing failed"),
            Self::InvalidDomain => f.write_str("invalid identity domain"),
            Self::NoFingerprint => f.write_str("no fingerprint to sign"),
            Self::Io(kind) => write!(f, "key file: {kind}"),
        }
    }
}

impl std::error::Error for IdentityError {}

pub struct IdentityKey {
    signing: SigningKey,
}

impl fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdentityKey { .. }")
    }
}

impl IdentityKey {
    pub fn generate() -> Result<Self, IdentityError> {
        SigningKey::try_generate()
            .map(|signing| Self { signing })
            .map_err(|_| IdentityError::KeyGeneration)
    }

    pub fn from_pem(pem: &str) -> Result<Self, IdentityError> {
        if pem.len() > MAX_PEM_LEN {
            return Err(IdentityError::PemTooLarge {
                len: pem.len(),
                max: MAX_PEM_LEN,
            });
        }
        let pem = pem.trim();
        let signing = if pem.starts_with(SEC1_PEM_LABEL) {
            p384::SecretKey::from_sec1_pem(pem)
                .map(SigningKey::from)
                .map_err(|_| IdentityError::InvalidPem)?
        } else {
            SigningKey::from_pkcs8_pem(pem).map_err(|_| IdentityError::InvalidPem)?
        };
        Ok(Self { signing })
    }

    pub fn to_pem(&self) -> Result<Zeroizing<String>, IdentityError> {
        p384::SecretKey::from(self.signing.as_nonzero_scalar())
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|_| IdentityError::PemEncoding)
    }

    pub fn load_or_create(path: &Path) -> Result<Self, IdentityError> {
        match fs::File::open(path) {
            Ok(file) => {
                let mut pem = Zeroizing::new(String::new());
                let limit = u64::try_from(MAX_PEM_LEN)
                    .unwrap_or(u64::MAX)
                    .saturating_add(1);
                file.take(limit)
                    .read_to_string(&mut pem)
                    .map_err(|e| IdentityError::Io(e.kind()))?;
                Self::from_pem(&pem)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let key = Self::generate()?;
                let pem = key.to_pem()?;
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                let mut file = options
                    .open(path)
                    .map_err(|e| IdentityError::Io(e.kind()))?;
                file.write_all(pem.as_bytes())
                    .and_then(|()| file.sync_all())
                    .map_err(|e| IdentityError::Io(e.kind()))?;
                Ok(key)
            }
            Err(e) => Err(IdentityError::Io(e.kind())),
        }
    }

    pub fn public_jwk(&self) -> String {
        let point = self.signing.verifying_key().to_sec1_point(false);
        let x = point.x().map(|x| Base64UrlUnpadded::encode_string(x));
        let y = point.y().map(|y| Base64UrlUnpadded::encode_string(y));
        let mut out = String::with_capacity(160);
        out.push_str(r#"{"crv":"P-384","kty":"EC","x":"#);
        json::push_string(&mut out, x.as_deref().unwrap_or_default());
        out.push_str(r#","y":"#);
        json::push_string(&mut out, y.as_deref().unwrap_or_default());
        out.push('}');
        out
    }

    pub fn public_key_der(&self) -> Result<Vec<u8>, IdentityError> {
        p384::PublicKey::from(self.signing.verifying_key())
            .to_public_key_der()
            .map(|doc| doc.as_bytes().to_vec())
            .map_err(|_| IdentityError::PublicKeyEncoding)
    }

    fn sign_b64(&self, input: &[u8]) -> Result<String, IdentityError> {
        let signature: Signature = self
            .signing
            .try_sign(input)
            .map_err(|_| IdentityError::Signing)?;
        Ok(Base64UrlUnpadded::encode_string(&signature.to_bytes()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerToken {
    jwt: String,
    issued_at: u64,
    expires_at: u64,
}

impl ServerToken {
    pub fn as_str(&self) -> &str {
        &self.jwt
    }

    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }

    pub fn needs_refresh(&self, now_unix: u64) -> bool {
        now_unix < self.issued_at
            || now_unix >= self.issued_at.saturating_add(TOKEN_REFRESH_AFTER_SECS)
    }
}

#[derive(Debug)]
pub struct ServerIdentity {
    key: IdentityKey,
    domain: String,
}

impl ServerIdentity {
    pub fn new(key: IdentityKey, domain: &str) -> Result<Self, IdentityError> {
        let valid = !domain.is_empty()
            && domain.len() <= MAX_DOMAIN_LEN
            && domain.bytes().all(|b| (0x20..=0x7E).contains(&b));
        if !valid {
            return Err(IdentityError::InvalidDomain);
        }
        Ok(Self {
            key,
            domain: domain.to_string(),
        })
    }

    pub fn key(&self) -> &IdentityKey {
        &self.key
    }

    pub fn issue_token(&self, now_unix: u64) -> Result<ServerToken, IdentityError> {
        let x5u = Base64::encode_string(&self.key.public_key_der()?);
        let mut header = String::with_capacity(256);
        header.push_str(r#"{"alg":"ES384","x5u":"#);
        json::push_string(&mut header, &x5u);
        header.push('}');

        let expires_at = now_unix.saturating_add(TOKEN_LIFETIME_SECS);
        let mut claims = String::with_capacity(256);
        claims.push_str(r#"{"cpk":"#);
        claims.push_str(&self.key.public_jwk());
        claims.push_str(r#","exp":"#);
        claims.push_str(&expires_at.to_string());
        claims.push_str(r#","iat":"#);
        claims.push_str(&now_unix.to_string());
        claims.push('}');

        let mut jwt = Base64UrlUnpadded::encode_string(header.as_bytes());
        jwt.push('.');
        jwt.push_str(&Base64UrlUnpadded::encode_string(claims.as_bytes()));
        let signature = self.key.sign_b64(jwt.as_bytes())?;
        jwt.push('.');
        jwt.push_str(&signature);
        Ok(ServerToken {
            jwt,
            issued_at: now_unix,
            expires_at,
        })
    }

    pub fn assertion(
        &self,
        token: &ServerToken,
        fingerprints: &[Fingerprint],
    ) -> Result<String, IdentityError> {
        if fingerprints.is_empty() {
            return Err(IdentityError::NoFingerprint);
        }
        let header = Base64UrlUnpadded::encode_string(JWS_HEADER.as_bytes());
        let payload =
            Base64UrlUnpadded::encode_string(fingerprint_payload(fingerprints).as_bytes());
        let mut signing_input = String::with_capacity(header.len() + payload.len() + 1);
        signing_input.push_str(&header);
        signing_input.push('.');
        signing_input.push_str(&payload);
        let signature = self.key.sign_b64(signing_input.as_bytes())?;
        let detached = format!("{header}..{signature}");

        let mut inner = String::with_capacity(token.jwt.len() + detached.len() + 32);
        inner.push_str(r#"{"fingerprints":"#);
        json::push_string(&mut inner, &detached);
        inner.push_str(r#","token":"#);
        json::push_string(&mut inner, &token.jwt);
        inner.push('}');

        let mut envelope = String::with_capacity(inner.len() + self.domain.len() + 64);
        envelope.push_str(r#"{"assertion":"#);
        json::push_string(&mut envelope, &inner);
        envelope.push_str(r#","idp":{"domain":"#);
        json::push_string(&mut envelope, &self.domain);
        envelope.push_str(r#","protocol":"#);
        json::push_string(&mut envelope, IDP_PROTOCOL);
        envelope.push_str("}}");
        Ok(Base64::encode_string(envelope.as_bytes()))
    }
}

pub fn fingerprint_payload(fingerprints: &[Fingerprint]) -> String {
    let mut out = String::with_capacity(32 + fingerprints.len() * 128);
    out.push_str(r#"{"fingerprint":["#);
    for (i, fp) in fingerprints.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(r#"{"algorithm":"#);
        json::push_string(&mut out, FINGERPRINT_ALGORITHM);
        out.push_str(r#","digest":"#);
        json::push_string(&mut out, &fp.digest_text());
        out.push('}');
    }
    out.push_str("]}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use p384::ecdsa::VerifyingKey;
    use p384::ecdsa::signature::Verifier;
    use p384::pkcs8::DecodePublicKey;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn b64url(s: &str) -> Result<Vec<u8>, base64ct::Error> {
        Base64UrlUnpadded::decode_vec(s)
    }

    fn verify(key: &VerifyingKey, signing_input: &str, sig: &str) -> TestResult {
        let sig = Signature::from_slice(&b64url(sig)?)?;
        key.verify(signing_input.as_bytes(), &sig)?;
        Ok(())
    }

    fn json_string_field<'a>(json: &'a str, field: &str) -> Option<&'a str> {
        let start = json.find(&format!("\"{field}\":\""))? + field.len() + 4;
        let rest = json.get(start..)?;
        let mut end = 0;
        let bytes = rest.as_bytes();
        while let Some(&b) = bytes.get(end) {
            if b == b'"' && (end == 0 || bytes.get(end - 1) != Some(&b'\\')) {
                break;
            }
            end += 1;
        }
        rest.get(..end)
    }

    #[test]
    fn pem_round_trip() -> TestResult {
        let key = IdentityKey::generate()?;
        let pem = key.to_pem()?;
        assert!(pem.starts_with("-----BEGIN PRIVATE KEY-----"));
        let again = IdentityKey::from_pem(&pem)?;
        assert_eq!(key.public_jwk(), again.public_jwk());
        assert_eq!(format!("{key:?}"), "IdentityKey { .. }");
        Ok(())
    }

    #[test]
    fn sec1_pem_is_accepted() -> TestResult {
        let key = IdentityKey::generate()?;
        let secret = p384::SecretKey::from_bytes(&key.signing.to_bytes())?;
        let sec1 = secret.to_sec1_pem(LineEnding::LF)?;
        let again = IdentityKey::from_pem(&sec1)?;
        assert_eq!(key.public_jwk(), again.public_jwk());
        Ok(())
    }

    #[test]
    fn hostile_pem() {
        assert_eq!(
            IdentityKey::from_pem(&"A".repeat(MAX_PEM_LEN + 1)).map(|_| ()),
            Err(IdentityError::PemTooLarge {
                len: MAX_PEM_LEN + 1,
                max: MAX_PEM_LEN
            })
        );
        for bad in [
            "",
            "garbage",
            "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
            "-----BEGIN EC PRIVATE KEY-----\n!!!!\n-----END EC PRIVATE KEY-----\n",
        ] {
            assert_eq!(
                IdentityKey::from_pem(bad).map(|_| ()),
                Err(IdentityError::InvalidPem)
            );
        }
        let p256_pkcs8 = "-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgevZzL1gdAFr88hb2\n\
OF/2NxApJCzGCEDdfSp6VQO30hyhRANCAAQRWz+jn65BtOMvdyHKcvjBeBSDZH2r\n\
1RTwjmYSi9R/zpBnuQ4EiMnCqfMPWiZqB4QdbAd0E7oH50VpuZ1P087G\n\
-----END PRIVATE KEY-----\n";
        assert_eq!(
            IdentityKey::from_pem(p256_pkcs8).map(|_| ()),
            Err(IdentityError::InvalidPem)
        );
    }

    #[test]
    fn load_or_create_persists_key() -> TestResult {
        let dir = std::env::temp_dir().join(format!(
            "lesslands-net-identity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir_all(&dir)?;
        let path = dir.join("identity.pem");
        let created = IdentityKey::load_or_create(&path)?;
        let loaded = IdentityKey::load_or_create(&path)?;
        assert_eq!(created.public_jwk(), loaded.public_jwk());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        }
        fs::write(&path, "A".repeat(MAX_PEM_LEN * 4))?;
        assert!(matches!(
            IdentityKey::load_or_create(&path),
            Err(IdentityError::PemTooLarge { .. })
        ));
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn domain_rules() -> TestResult {
        assert!(ServerIdentity::new(IdentityKey::generate()?, DEFAULT_DOMAIN).is_ok());
        for bad in ["", "a\"\n", &"a".repeat(MAX_DOMAIN_LEN + 1)] {
            assert_eq!(
                ServerIdentity::new(IdentityKey::generate()?, bad).map(|_| ()),
                Err(IdentityError::InvalidDomain)
            );
        }
        Ok(())
    }

    #[test]
    fn fingerprint_payload_is_canonical() {
        let payload = fingerprint_payload(&[Fingerprint([0xAB; 32])]);
        let digest = ["AB"; 32].join(":");
        assert_eq!(
            payload,
            format!(r#"{{"fingerprint":[{{"algorithm":"sha-256","digest":"{digest}"}}]}}"#)
        );
    }

    #[test]
    fn token_is_self_signed_with_cpk() -> TestResult {
        let identity = ServerIdentity::new(IdentityKey::generate()?, DEFAULT_DOMAIN)?;
        let token = identity.issue_token(1_700_000_000)?;
        assert_eq!(token.expires_at(), 1_700_000_000 + TOKEN_LIFETIME_SECS);
        assert!(!token.needs_refresh(1_700_000_000));
        assert!(token.needs_refresh(1_700_000_000 + TOKEN_REFRESH_AFTER_SECS));
        assert!(token.needs_refresh(1_699_999_999));

        let mut parts = token.as_str().split('.');
        let (Some(h), Some(c), Some(s), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err("token is not a compact JWS".into());
        };
        let header = String::from_utf8(b64url(h)?)?;
        let claims = String::from_utf8(b64url(c)?)?;
        assert!(header.starts_with(r#"{"alg":"ES384","x5u":""#));
        let x5u = json_string_field(&header, "x5u").ok_or("x5u")?;
        let from_x5u = VerifyingKey::from_public_key_der(&Base64::decode_vec(x5u)?)?;
        assert_eq!(&from_x5u, identity.key().signing.verifying_key());
        assert_eq!(
            claims,
            format!(
                r#"{{"cpk":{},"exp":{},"iat":1700000000}}"#,
                identity.key().public_jwk(),
                1_700_000_000 + TOKEN_LIFETIME_SECS
            )
        );

        let jwk = identity.key().public_jwk();
        let x = b64url(json_string_field(&jwk, "x").ok_or("x")?)?;
        let y = b64url(json_string_field(&jwk, "y").ok_or("y")?)?;
        assert_eq!((x.len(), y.len()), (48, 48));
        let mut sec1 = vec![4u8];
        sec1.extend_from_slice(&x);
        sec1.extend_from_slice(&y);
        let cpk = VerifyingKey::from_sec1_bytes(&sec1)?;
        verify(&cpk, &format!("{h}.{c}"), s)?;
        Ok(())
    }

    #[test]
    fn assertion_envelope_verifies() -> TestResult {
        let identity = ServerIdentity::new(IdentityKey::generate()?, DEFAULT_DOMAIN)?;
        let token = identity.issue_token(1_700_000_000)?;
        let fp = Fingerprint([0x42; 32]);
        let value = identity.assertion(&token, &[fp])?;
        let envelope = String::from_utf8(Base64::decode_vec(&value)?)?;
        assert!(envelope.starts_with(r#"{"assertion":"{\"fingerprints\":\""#));
        assert!(envelope.ends_with(r#","idp":{"domain":"self","protocol":"default"}}"#));

        let inner_escaped = json_string_field(&envelope, "assertion").ok_or("assertion")?;
        let inner = inner_escaped.replace("\\\"", "\"");
        let detached = json_string_field(&inner, "fingerprints").ok_or("fingerprints")?;
        assert_eq!(json_string_field(&inner, "token"), Some(token.as_str()));

        let mut parts = detached.split('.');
        let (Some(h), Some(""), Some(sig), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err("fingerprints is not a detached JWS".into());
        };
        assert_eq!(b64url(h)?, JWS_HEADER.as_bytes());
        let payload = Base64UrlUnpadded::encode_string(fingerprint_payload(&[fp]).as_bytes());
        verify(
            identity.key().signing.verifying_key(),
            &format!("{h}.{payload}"),
            sig,
        )?;

        let other = Base64UrlUnpadded::encode_string(
            fingerprint_payload(&[Fingerprint([0x43; 32])]).as_bytes(),
        );
        assert!(
            verify(
                identity.key().signing.verifying_key(),
                &format!("{h}.{other}"),
                sig
            )
            .is_err()
        );
        assert_eq!(
            identity.assertion(&token, &[]),
            Err(IdentityError::NoFingerprint)
        );
        Ok(())
    }
}
