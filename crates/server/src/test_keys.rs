use base64ct::{Base64UrlUnpadded, Encoding};
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey};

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

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|pair| std::str::from_utf8(pair).ok())
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

pub fn jwks_json() -> Result<String, Box<dyn std::error::Error>> {
    let [p, q] = RSA_PRIMES;
    let key = PrivateKey::from_p_q(
        BoxedUint::from_be_slice(&hex(p), 1024)?,
        BoxedUint::from_be_slice(&hex(q), 1024)?,
        BoxedUint::from(65_537u64),
    )?;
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
