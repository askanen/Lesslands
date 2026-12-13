use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use rsa::sha2::{Digest, Sha256, Sha384};
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey};

use crate::jwks::Jwks;
use crate::token::{AUDIENCE, ISSUER};

pub(crate) type TestResult = Result<(), Box<dyn std::error::Error>>;

pub(crate) const NOW: u64 = 1_765_600_000;

const RSA_PRIMES: [[&str; 2]; 2] = [
    [
        "f4d11af82c17546fae83d4bafefbffe47f10f82818b290ea38ec2525c295edc3\
         43da80fea69399b3c1579b90a94d80d4409d58e66fdac6815cf46cbc8958d5d1\
         44a661bb0210e525df6780c30f70efcb04dadcaec4e8251647044863c50fb30a\
         24a3716036d11239caa1d2742dff16abfe64257841ec4d7d6f288ec97b31434b",
        "c296ec6edff6f0885e890becbeb6ed4976cc4ef4cb4bd5b01a14adc63e99da22\
         11512addf362ed1f628d206d667d7d7e9768a967abf7f9b5d4c7805d3f686cb7\
         a8c95ca06c69e00d0bc5cfecca541cff53e65db1509830c0c5787dee012cfde5\
         8d32da92ac99da2510b6c91334f04fa7158fb68682592ca92ecc01cae184541d",
    ],
    [
        "f666fb637e4676270bdf31a6c85e77423ce19c9cfff4291a28228a3d44fef003\
         eb0284a6dc4216d281e0198c68930a908d1a0c1eb0689d031ac1d990b657f725\
         4afb395eb6e4c941631cbbe0d72aaf74482f6bf57cc309812325c06f095ba976\
         c2d366d365fd73a16a3ea79f43e3d2de93550d751b72f0ba734c71a0049bd9c7",
        "f23a2d0e7031546b6e167c3677a818f1befe14597b1df4dc6915241aaeb092e7\
         bb8869b484ca52704bcf2c2d1835e4b50cf76ae0af42306bb4bba3382efebda5\
         b3cf6b35c540188180413d2ec25d2adc818d24bee01e6f950abbee245ff2c090\
         a3f4085ff51f8dc2d0aa8d298daf29b2151efd909d1a0d1b950b3d668c7ac3f7",
    ],
];

const P384_SPKI_PREFIX: [u8; 23] = [
    0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b,
    0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
];

pub(crate) fn b64url(bytes: &[u8]) -> String {
    Base64UrlUnpadded::encode_string(bytes)
}

pub(crate) fn compact(header: &str, payload: &[u8], signature: &[u8]) -> String {
    format!(
        "{}.{}.{}",
        b64url(header.as_bytes()),
        b64url(payload),
        b64url(signature)
    )
}

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|pair| std::str::from_utf8(pair).ok())
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

pub(crate) fn rsa_key(index: usize) -> Result<PrivateKey, Box<dyn std::error::Error>> {
    let [p, q] = RSA_PRIMES.get(index).ok_or("no such test key")?;
    let prime = |h: &str| BoxedUint::from_be_slice(&hex(h), 1024);
    Ok(PrivateKey::from_p_q(
        prime(p)?,
        prime(q)?,
        BoxedUint::from(65_537u64),
    )?)
}

pub(crate) fn jwks_entry(kid: &str, key: &rsa::PublicKey) -> String {
    format!(
        r#"{{"kty":"RSA","kid":"{kid}","n":"{}","e":"{}"}}"#,
        b64url(&key.n().to_be_bytes()),
        b64url(
            &key.e()
                .to_be_bytes()
                .iter()
                .copied()
                .skip_while(|b| *b == 0)
                .collect::<Vec<_>>()
        ),
    )
}

pub(crate) fn test_jwks() -> Result<Jwks, Box<dyn std::error::Error>> {
    let key = rsa_key(0)?;
    Ok(Jwks::from_json(
        format!(r#"{{"keys":[{}]}}"#, jwks_entry("A1", key.as_public_key())).as_bytes(),
    )?)
}

pub(crate) fn rs256_token(
    key_index: usize,
    kid: &str,
    claims: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let header = format!(r#"{{"alg":"RS256","kid":"{kid}","x5t":"{kid}"}}"#);
    let input = format!(
        "{}.{}",
        b64url(header.as_bytes()),
        b64url(claims.as_bytes())
    );
    let signature = rsa_key(key_index)?.pkcs1v15_sign::<Sha256>(input.as_bytes())?;
    Ok(format!("{input}.{}", b64url(&signature)))
}

pub(crate) fn es384_key(seed: u8) -> Result<SigningKey, p384::ecdsa::Error> {
    let mut secret = Sha384::new()
        .chain_update(b"lesslands-auth-test-key")
        .chain_update([seed])
        .finalize();
    if let Some(first) = secret.first_mut() {
        *first = 0x01;
    }
    SigningKey::from_slice(&secret)
}

pub(crate) fn es384_sign(key: &SigningKey, message: &[u8]) -> Vec<u8> {
    let signature: Signature = key.sign(message);
    signature.to_bytes().to_vec()
}

pub(crate) fn client_key_der_b64(key: &SigningKey) -> String {
    let point = key.verifying_key().to_sec1_point(false);
    let mut der = P384_SPKI_PREFIX.to_vec();
    der.extend_from_slice(point.as_bytes());
    Base64::encode_string(&der)
}

pub(crate) fn client_key_jwk(key: &SigningKey) -> String {
    let point = key.verifying_key().to_sec1_point(false);
    let bytes = point.as_bytes();
    format!(
        r#"{{"kty":"EC","crv":"P-384","x":"{}","y":"{}"}}"#,
        b64url(bytes.get(1..49).unwrap_or_default()),
        b64url(bytes.get(49..).unwrap_or_default())
    )
}

pub(crate) fn claims(key: &SigningKey, not_before: u64) -> String {
    format!(
        r#"{{"iss":"{ISSUER}","aud":"{AUDIENCE}","exp":{exp},"nbf":{not_before},"iat":{not_before},"sub":"pairwise-subject","ipt":"PlayFab","mid":"ABCDEF0123456789","tid":"20CA2","cpk":"{cpk}","xid":"2535400000000001","xname":"Steve Test","unknown":{{"nested":[1,2,3]}}}}"#,
        exp = not_before + 3600,
        cpk = client_key_der_b64(key),
    )
}

pub(crate) fn client_data_json(overrides: &[(&str, &str)]) -> String {
    let skin = Base64::encode_string(&[0x5A; 64 * 64 * 4]);
    let face = Base64::encode_string(&[0x11; 32 * 64 * 4]);
    let geometry = Base64::encode_string(
        br#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.custom","texture_width":64,"texture_height":64},"bones":[{"name":"head","pivot":[0.0,24.0,0.0],"cubes":[{"origin":[-4.0,24.0,-4.0],"size":[8,8,8],"uv":[0,0]}]}]}]}"#,
    );
    let patch = Base64::encode_string(br#"{"geometry":{"default":"geometry.custom"}}"#);
    let animation = format!(
        r#"[{{"Frames":2.0,"Image":"{face}","ImageHeight":64,"ImageWidth":32,"Type":1,"AnimationExpression":1}}]"#
    );
    let defaults: Vec<(&str, String)> = vec![
        ("AnimatedImageData", animation),
        ("ArmSize", r#""wide""#.into()),
        ("CapeData", r#""""#.into()),
        ("CapeId", r#""""#.into()),
        ("CapeImageHeight", "0".into()),
        ("CapeImageWidth", "0".into()),
        ("CapeOnClassicSkin", "false".into()),
        ("ClientRandomId", "-1234567890123".into()),
        ("CompatibleWithClientSideChunkGen", "true".into()),
        ("CurrentInputMode", "1".into()),
        ("DefaultInputMode", "1".into()),
        ("DeviceId", r#""a4f365bb1e04459bbe4cb3cbf9d546e0""#.into()),
        ("DeviceModel", r#""Test Device""#.into()),
        ("DeviceOS", "7".into()),
        ("GameVersion", r#""1.26.70""#.into()),
        ("GraphicsMode", "1".into()),
        ("GuiScale", "-1".into()),
        ("IsEditorMode", "false".into()),
        ("LanguageCode", r#""en_US""#.into()),
        ("MaxViewDistance", "32".into()),
        ("MemoryTier", "3".into()),
        ("OverrideSkin", "false".into()),
        (
            "PersonaPieces",
            r#"[{"IsDefault":true,"PackId":"0948e089-6f9c-40c1-886b-cd37add03f69","PieceId":"8f96d1f8-e9bb-40d2-acc8-eb79746c5d7c","PieceType":"persona_skeleton","ProductId":""}]"#.into(),
        ),
        ("PersonaSkin", "false".into()),
        (
            "PieceTintColors",
            r##"[{"Colors":["#ffa12722","#ff2f1f0f","#ff3aafd9","#0"],"PieceType":"persona_eyes"}]"##.into(),
        ),
        ("PlatformOfflineId", r#""""#.into()),
        ("PlatformOnlineId", r#""""#.into()),
        ("PlatformType", "0".into()),
        ("PlayFabId", r#""0123456789abcdef""#.into()),
        ("PremiumSkin", "false".into()),
        ("SelfSignedId", r#""05601fd2-9c71-30b1-b174-5fa11b9de09f""#.into()),
        ("ServerAddress", r#""https://play.example:443""#.into()),
        ("SkinAnimationData", r#""""#.into()),
        ("SkinColor", r##""#0""##.into()),
        ("SkinData", format!(r#""{skin}""#)),
        ("SkinGeometryData", format!(r#""{geometry}""#)),
        ("SkinGeometryDataEngineVersion", r#""MS4xNC4w""#.into()),
        ("SkinId", r#""custom.skin""#.into()),
        ("SkinImageHeight", "64".into()),
        ("SkinImageWidth", "64".into()),
        ("SkinResourcePatch", format!(r#""{patch}""#)),
        ("ThirdPartyName", r#""Spoofed Name""#.into()),
        ("TrustedSkin", "true".into()),
        ("UIProfile", "0".into()),
    ];
    let mut members: Vec<String> = defaults
        .iter()
        .map(|(key, default)| {
            let value = overrides
                .iter()
                .find(|(k, _)| k == key)
                .map_or(default.as_str(), |(_, v)| *v);
            format!(r#""{key}":{value}"#)
        })
        .collect();
    members.extend(
        overrides
            .iter()
            .filter(|(k, _)| !defaults.iter().any(|(d, _)| d == k))
            .map(|(k, v)| format!(r#""{k}":{v}"#)),
    );
    format!("{{{}}}", members.join(","))
}
