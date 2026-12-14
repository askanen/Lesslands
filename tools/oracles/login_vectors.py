#!/usr/bin/env python3
"""Login token vectors for the auth differential test.

Usage: python3 -I tools/oracles/login_vectors.py <outdir>

Writes <outdir>/vectors.json. Keys are derived from fixed seeds and ECDSA
signatures are deterministic (RFC 6979), so two runs give the same file.
The expected verdicts follow RFC 7515, 7518, 7519, OpenID Connect Core and
the login notes, not the Lesslands implementation.
"""

import base64
import hashlib
import hmac
import json
import pathlib
import platform
import random
import sys

import cryptography
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, padding, rsa
from cryptography.hazmat.primitives.asymmetric.utils import (
    decode_dss_signature,
    encode_dss_signature,
)

NOW = 1_765_600_000
LEEWAY = 60
ISSUER = "https://authorization.franchise.minecraft-services.net/"
AUDIENCE = "api://auth-minecraft-services/multiplayer"
P384_N = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFC7634D81F4372DDF581A0DB248B0A77AECEC196ACCC52973
XUID = "2535412345678901"
NAME = "Oracle Player"


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def b64(data: bytes) -> str:
    return base64.b64encode(data).decode()


def compact_json(value) -> str:
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def is_probable_prime(n: int, rng: random.Random) -> bool:
    if n < 2:
        return False
    for p in (2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37):
        if n % p == 0:
            return n == p
    d, r = n - 1, 0
    while d % 2 == 0:
        d //= 2
        r += 1
    for _ in range(40):
        a = rng.randrange(2, n - 2)
        x = pow(a, d, n)
        if x in (1, n - 1):
            continue
        for _ in range(r - 1):
            x = pow(x, 2, n)
            if x == n - 1:
                break
        else:
            return False
    return True


def prime(bits: int, rng: random.Random, e: int) -> int:
    while True:
        candidate = rng.getrandbits(bits) | (3 << (bits - 2)) | 1
        if (candidate - 1) % e and is_probable_prime(candidate, rng):
            return candidate


def rsa_key(seed: str, bits: int) -> rsa.RSAPrivateKey:
    rng = random.Random(hashlib.sha256(seed.encode()).digest())
    e = 65537
    p = prime(bits // 2, rng, e)
    q = prime(bits // 2, rng, e)
    while q == p:
        q = prime(bits // 2, rng, e)
    n = p * q
    d = pow(e, -1, (p - 1) * (q - 1))
    public = rsa.RSAPublicNumbers(e, n)
    private = rsa.RSAPrivateNumbers(
        p, q, d, d % (p - 1), d % (q - 1), pow(q, -1, p), public
    )
    return private.private_key()


def ec_key(seed: str, curve) -> ec.EllipticCurvePrivateKey:
    order = P384_N if isinstance(curve, ec.SECP384R1) else int(
        "FFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551", 16
    )
    scalar = int.from_bytes(hashlib.sha512(seed.encode()).digest(), "big") % (order - 1) + 1
    return ec.derive_private_key(scalar, curve)


def spki_b64(key) -> str:
    return b64(
        key.public_key().public_bytes(
            serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo
        )
    )


def jwk(kid: str, key: rsa.RSAPrivateKey, **extra) -> dict:
    numbers = key.public_key().public_numbers()
    n = numbers.n.to_bytes((numbers.n.bit_length() + 7) // 8, "big")
    e = numbers.e.to_bytes((numbers.e.bit_length() + 7) // 8, "big")
    entry = {"kty": "RSA", "use": "sig", "kid": kid, "x5t": kid, "n": b64url(n), "e": b64url(e)}
    entry.update(extra)
    return entry


def kid_of(key: rsa.RSAPrivateKey) -> str:
    n = key.public_key().public_numbers().n
    return hashlib.sha1(n.to_bytes(256, "big")).hexdigest().upper()


def es_raw(key, message: bytes, hash_alg) -> bytes:
    der = key.sign(message, ec.ECDSA(hash_alg, deterministic_signing=True))
    r, s = decode_dss_signature(der)
    size = (key.curve.key_size + 7) // 8
    return r.to_bytes(size, "big") + s.to_bytes(size, "big")


def es_der(key, message: bytes) -> bytes:
    return key.sign(message, ec.ECDSA(hashes.SHA384(), deterministic_signing=True))


def jws(header: dict, payload: bytes, sign) -> str:
    signing_input = f"{b64url(compact_json(header).encode())}.{b64url(payload)}"
    return f"{signing_input}.{b64url(sign(signing_input.encode()))}"


def mgf1(seed: bytes, length: int) -> bytes:
    out = b""
    counter = 0
    while len(out) < length:
        out += hashlib.sha256(seed + counter.to_bytes(4, "big")).digest()
        counter += 1
    return out[:length]


def ps256_fixed_salt(key: rsa.RSAPrivateKey):
    def sign(message: bytes) -> bytes:
        numbers = key.private_numbers()
        n, d = numbers.public_numbers.n, numbers.d
        em_bits = n.bit_length() - 1
        em_len = (em_bits + 7) // 8
        salt = hashlib.sha256(b"lesslands-oracle-pss-salt").digest()
        m_hash = hashlib.sha256(message).digest()
        h = hashlib.sha256(bytes(8) + m_hash + salt).digest()
        db = bytes(em_len - len(salt) - 32 - 2) + b"\x01" + salt
        masked = bytes(a ^ b for a, b in zip(db, mgf1(h, len(db))))
        masked = bytes([masked[0] & (0xFF >> (8 * em_len - em_bits))]) + masked[1:]
        em = int.from_bytes(masked + h + b"\xbc", "big")
        signature = pow(em, d, n).to_bytes((n.bit_length() + 7) // 8, "big")
        key.public_key().verify(signature, message, padding.PSS(padding.MGF1(hashes.SHA256()), 32), hashes.SHA256())
        return signature

    return sign


def rs256(key):
    return lambda m: key.sign(m, padding.PKCS1v15(), hashes.SHA256())


def es384(key):
    return lambda m: es_raw(key, m, hashes.SHA384())


RSA_A = rsa_key("lesslands-oracle-rsa-a", 2048)
RSA_B = rsa_key("lesslands-oracle-rsa-b", 2048)
RSA_OTHER = rsa_key("lesslands-oracle-rsa-other", 2048)
RSA_WEAK = rsa_key("lesslands-oracle-rsa-weak", 1024)
KID_A = kid_of(RSA_A)
KID_B = kid_of(RSA_B)
CLIENT = ec_key("lesslands-oracle-client", ec.SECP384R1())
CLIENT_OTHER = ec_key("lesslands-oracle-client-other", ec.SECP384R1())
CLIENT_P256 = ec_key("lesslands-oracle-client-p256", ec.SECP256R1())


def claims(**changes) -> dict:
    base = {
        "ipt": "PlayFab",
        "pmid": "",
        "mid": "ABCDEF0123456789",
        "tid": "20CA2",
        "cpk": spki_b64(CLIENT),
        "xid": XUID,
        "xname": NAME,
        "pid": "",
        "plat": "Windows",
        "sub": "pairwise-subject-oracle",
        "iss": ISSUER,
        "aud": AUDIENCE,
        "nbf": NOW - 60,
        "exp": NOW + 3600,
        "iat": NOW - 60,
    }
    for key, value in changes.items():
        if value is DROP:
            base.pop(key, None)
        else:
            base[key] = value
    return base


DROP = object()


def header(kid=KID_A, **changes) -> dict:
    base = {"alg": "RS256", "kid": kid, "x5t": kid, "typ": "JWT"}
    if kid is DROP:
        del base["kid"], base["x5t"]
    for key, value in changes.items():
        if value is DROP:
            base.pop(key, None)
        else:
            base[key] = value
    return base


def token(hdr=None, body=None, key=RSA_A) -> str:
    return jws(hdr or header(), compact_json(body or claims()).encode(), rs256(key))


def client_data_json() -> bytes:
    skin = bytes([0x5A]) * (64 * 32 * 4)
    geometry = {
        "format_version": "1.12.0",
        "minecraft:geometry": [
            {
                "description": {
                    "identifier": "geometry.oracle",
                    "texture_width": 64,
                    "texture_height": 32,
                },
                "bones": [{"name": "head", "pivot": [0, 24, 0]}],
            }
        ],
    }
    data = {
        "AnimatedImageData": [],
        "ArmSize": "wide",
        "CapeData": "",
        "CapeId": "",
        "CapeImageHeight": 0,
        "CapeImageWidth": 0,
        "CapeOnClassicSkin": False,
        "ClientRandomId": -4242424242424242,
        "CompatibleWithClientSideChunkGen": True,
        "CurrentInputMode": 1,
        "DefaultInputMode": 1,
        "DeviceId": "0f3c9e1e6b2d4a5c8e7f6a5b4c3d2e1f",
        "DeviceModel": "Oracle Device",
        "DeviceOS": 7,
        "GameVersion": "1.26.70",
        "GraphicsMode": 1,
        "GuiScale": 0,
        "IsEditorMode": False,
        "LanguageCode": "en_US",
        "MaxViewDistance": 32,
        "MemoryTier": 2,
        "OverrideSkin": False,
        "PersonaPieces": [],
        "PersonaSkin": False,
        "PieceTintColors": [],
        "PlatformOfflineId": "",
        "PlatformOnlineId": "",
        "PlatformType": 0,
        "PlayFabId": "abcdef0123456789",
        "PremiumSkin": False,
        "SelfSignedId": "6f1b2c3d-4e5f-3a7b-8c9d-0e1f2a3b4c5d",
        "ServerAddress": "https://play.example:443",
        "SkinAnimationData": "",
        "SkinColor": "#0",
        "SkinData": b64(skin),
        "SkinGeometryData": b64(compact_json(geometry).encode()),
        "SkinGeometryDataEngineVersion": b64(b"1.14.0"),
        "SkinId": "oracle.skin",
        "SkinImageHeight": 32,
        "SkinImageWidth": 64,
        "SkinResourcePatch": b64(b'{"geometry":{"default":"geometry.oracle"}}'),
        "ThirdPartyName": "Spoofed",
        "TrustedSkin": True,
        "UIProfile": 0,
    }
    return compact_json(data).encode()


CD_HEADER = {"alg": "ES384", "x5u": spki_b64(CLIENT)}


def client_data_variants() -> dict:
    payload = client_data_json()
    good = jws(CD_HEADER, payload, es384(CLIENT))
    signing_input, _, sig = good.rpartition(".")
    raw = base64.urlsafe_b64decode(sig + "==")
    r, s = int.from_bytes(raw[:48], "big"), int.from_bytes(raw[48:], "big")
    high_s = r.to_bytes(48, "big") + (P384_N - s).to_bytes(48, "big")
    modified = payload.replace(b'"DeviceOS":7', b'"DeviceOS":8')
    _, payload_b64, _ = good.split(".")
    return {
        "good": good,
        "signed_by_other_key": jws(CD_HEADER, payload, es384(CLIENT_OTHER)),
        "der_signature": f"{signing_input}.{b64url(es_der(CLIENT, signing_input.encode()))}",
        "truncated_95": f"{signing_input}.{b64url(raw[:95])}",
        "truncated_48": f"{signing_input}.{b64url(raw[:48])}",
        "zero_signature": f"{signing_input}.{b64url(bytes(96))}",
        "high_s": f"{signing_input}.{b64url(high_s)}",
        "payload_modified": f"{good.split('.')[0]}.{b64url(modified)}.{sig}",
        "alg_es256": jws(
            {"alg": "ES256", "x5u": spki_b64(CLIENT)}, payload, lambda m: es_raw(CLIENT, m, hashes.SHA256())
        ),
        "alg_none": f"{b64url(compact_json({'alg': 'none'}).encode())}.{payload_b64}.",
        "alg_rs256": jws({"alg": "RS256", "x5u": spki_b64(CLIENT)}, payload, rs256(RSA_A)),
        "p256_es256": jws(
            {"alg": "ES256", "x5u": spki_b64(CLIENT_P256)},
            payload,
            lambda m: es_raw(CLIENT_P256, m, hashes.SHA256()),
        ),
    }


def envelope(tok: str, auth_type: int = 0, certificate: str | None = None) -> str:
    cert = certificate if certificate is not None else compact_json({"chain": []})
    return compact_json({"AuthenticationType": auth_type, "Certificate": cert, "Token": tok})


def replace_signature(tok: str, sig: str) -> str:
    return f"{tok.rpartition('.')[0]}.{sig}"


def vectors() -> list:
    out = []

    def add(name, env, expect, reasons=(), basis="", cd="good", jwks="main", identity=False):
        entry = {"name": name, "jwks": jwks, "now": NOW, "envelope": env, "client_data": cd, "expect": expect}
        if reasons:
            entry["reasons"] = list(reasons)
        if identity:
            entry["identity"] = {"xuid": XUID, "name": NAME, "cpk": spki_b64(CLIENT)}
        entry["basis"] = basis
        out.append(entry)

    def accept(name, tok, basis, cd="good", jwks="main"):
        add(name, envelope(tok), "accept", basis=basis, cd=cd, jwks=jwks, identity=True)

    def reject(name, tok, reasons, basis, cd="good", jwks="main", env=None):
        add(name, env or envelope(tok), "reject", reasons, basis, cd, jwks)

    good = token()
    accept("valid", good, "notes 5.4, 5.6, 5.7")
    accept("valid_minimal_header", token(header(x5t=DROP, typ=DROP)), "RFC 7515 4.1: only alg is required; kid needed for the JWKS")
    accept("valid_second_key", token(header(KID_B), key=RSA_B), "notes 5.3: JWKS holds several keys, selected by kid")
    accept("valid_aud_array", token(body=claims(aud=["api://other", AUDIENCE])), "RFC 7519 4.1.3: aud may be an array that contains us")
    accept("valid_exp_within_leeway", token(body=claims(exp=NOW - 30, nbf=NOW - 3600, iat=NOW - 3600)), "notes 5.4: 60 s leeway on exp")
    accept("valid_nbf_within_leeway", token(body=claims(nbf=NOW + 30, iat=NOW + 30)), "notes 5.4/5.7: small leeway on nbf")
    accept("valid_without_nbf_iat", token(body=claims(nbf=DROP, iat=DROP)), "RFC 7519 4.1.5, 4.1.6: nbf and iat are optional")
    accept("valid_unknown_claims", token(body=claims(did="x", dtyp="Windows", age=99, ofl=False)), "RFC 7519 4: unknown claims are ignored")
    accept("valid_fractional_exp", token(body=claims(exp=NOW + 3600.5)), "RFC 7519 2: NumericDate may be non-integer")
    accept("valid_client_data_high_s", good, "RFC 7518 3.4: no low-S rule for ES384", cd="high_s")

    hs_secret = RSA_A.public_key().public_bytes(serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo)
    reject("alg_hs256_key_confusion", jws(header(alg="HS256"), compact_json(claims()).encode(),
                                          lambda m: hmac.new(hs_secret, m, hashlib.sha256).digest()),
           ["token:alg_refused"], "notes 5.7 check 3: refuse HS*; RFC 8725 3.1")
    reject("alg_rs512", jws(header(alg="RS512"), compact_json(claims()).encode(),
                            lambda m: RSA_A.sign(m, padding.PKCS1v15(), hashes.SHA512())),
           ["token:alg_refused"], "notes 5.3: OpenID document lists RS256 only")
    reject("alg_ps256", jws(header(alg="PS256"), compact_json(claims()).encode(),
                            ps256_fixed_salt(RSA_A)),
           ["token:alg_refused"], "notes 5.3: RS256 only")
    reject("alg_es384_signed_by_client", jws(header(alg="ES384"), compact_json(claims()).encode(), es384(CLIENT)),
           ["token:alg_refused"], "notes 5.7 check 3: refuse ES* in public mode")
    none_token = f"{b64url(compact_json(header(alg='none')).encode())}.{b64url(compact_json(claims()).encode())}."
    reject("alg_none_empty_signature", none_token, ["token:alg_refused", "token:malformed_jws"], "RFC 7518 3.6, notes 5.7: refuse none")
    reject("alg_none_with_signature", token(header(alg="none")), ["token:alg_refused"], "notes 5.7: refuse none")
    reject("alg_lowercase", token(header(alg="rs256")), ["token:alg_refused"], "RFC 7515 4.1.1: alg is case-sensitive")
    reject("alg_missing", token(header(alg=DROP)), ["token:alg_refused", "token:field:alg"], "RFC 7515 4.1.1: alg is required")
    reject("alg_array", token(header(alg=["RS256"])), ["token:alg_refused", "token:field:alg"], "RFC 7515 4.1.1: alg is a string")
    reject("kid_unknown", token(header("0" * 40)), ["token:unknown_kid"], "notes 5.3: key selected by kid")
    reject("kid_missing", token(header(kid=DROP)), ["token:field:kid"], "notes 5.7 check 3: kid present and known")
    reject("kid_number", token(header(kid=7)), ["token:field:kid", "token:unknown_kid"], "RFC 7515 4.1.4: kid is a string")
    reject("kid_with_use_enc", good, ["token:unknown_kid"], "RFC 7517 4.2: a use=enc key never verifies signatures", jwks="use_enc")
    reject("signed_by_other_key", token(key=RSA_OTHER), ["token:bad_signature"], "notes 5.7 check 4")
    reject("signed_by_second_key_under_first_kid", token(key=RSA_B), ["token:bad_signature"], "notes 5.7 check 4")
    _, body_b64, sig = good.split(".")
    tampered_body = b64url(compact_json(claims(xname="Admin")).encode())
    reject("payload_modified", f"{good.split('.')[0]}.{tampered_body}.{sig}", ["token:bad_signature"], "RFC 7515 5.2")
    tampered_header = b64url(compact_json(header(typ="at+jwt")).encode())
    reject("header_modified", f"{tampered_header}.{body_b64}.{sig}", ["token:bad_signature"], "RFC 7515 5.2: header is signed")
    raw_sig = base64.urlsafe_b64decode(sig + "==")
    sig_reasons = ["token:bad_signature", "token:malformed_jws"]
    reject("signature_truncated_1", replace_signature(good, b64url(raw_sig[:-1])), sig_reasons, "RFC 8017 8.2.2: length must equal k")
    reject("signature_truncated_half", replace_signature(good, b64url(raw_sig[:128])), sig_reasons, "RFC 8017 8.2.2")
    reject("signature_empty", replace_signature(good, ""), sig_reasons, "RFC 7515 5.2")
    reject("signature_extended", replace_signature(good, b64url(raw_sig + b"\x00")), sig_reasons, "RFC 8017 8.2.2")
    reject("signature_padded_base64", good + "==", ["token:malformed_jws"], "RFC 7515 2: base64url without padding")
    std_sig = sig.replace("-", "+").replace("_", "/")
    if std_sig != sig:
        reject("signature_standard_alphabet", replace_signature(good, std_sig), ["token:malformed_jws"], "RFC 7515 2: URL-safe alphabet")
    reject("four_segments", good + ".x", ["token:malformed_jws"], "RFC 7515 7.1: three segments")
    reject("two_segments", good.rpartition(".")[0], ["token:malformed_jws"], "RFC 7515 7.1")
    json_serialized = compact_json({"payload": body_b64, "protected": good.split(".")[0], "signature": sig})
    reject("json_serialization", json_serialized, ["token:malformed_jws"], "notes 5.4: compact JWS only")
    reject("crit_unknown_extension", token(header(crit=["exp"], exp=NOW)), ["token:crit_header"], "RFC 7515 4.1.11: unknown crit must be rejected")
    reject("expired", token(body=claims(exp=NOW - 3600, nbf=NOW - 7200, iat=NOW - 7200)), ["token:expired"], "RFC 7519 4.1.4")
    reject("expired_beyond_leeway", token(body=claims(exp=NOW - LEEWAY - 1, nbf=NOW - 7200, iat=NOW - 7200)), ["token:expired"], "notes 5.4: leeway at most 60 s")
    reject("exp_missing", token(body=claims(exp=DROP)), ["token:field:exp"], "notes 5.4: exp required; OIDC Core 2")
    reject("exp_string", token(body=claims(exp=str(NOW + 3600))), ["token:field:exp"], "RFC 7519 2: NumericDate is a JSON number")
    reject("nbf_future", token(body=claims(nbf=NOW + 600, iat=NOW - 60)), ["token:not_yet_valid"], "RFC 7519 4.1.5")
    reject("nbf_beyond_leeway", token(body=claims(nbf=NOW + LEEWAY + 1, iat=NOW - 60)), ["token:not_yet_valid"], "notes 5.4: leeway at most 60 s")
    reject("iat_future", token(body=claims(nbf=DROP, iat=NOW + 600)), ["token:issued_in_future"], "go-jose Validate (used by gophertunnel) rejects iat in the future")
    reject("wrong_audience", token(body=claims(aud="api://other")), ["token:wrong_audience"], "RFC 7519 4.1.3")
    reject("audience_missing", token(body=claims(aud=DROP)), ["token:wrong_audience", "token:field:aud"], "OIDC Core 2: aud required")
    reject("audience_array_without_us", token(body=claims(aud=["api://a", "api://b"])), ["token:wrong_audience"], "RFC 7519 4.1.3")
    reject("issuer_without_trailing_slash", token(body=claims(iss=ISSUER.rstrip("/"))), ["token:wrong_issuer"], "notes 5.3/5.4: exact match with trailing slash")
    reject("issuer_self", token(body=claims(iss="self")), ["token:wrong_issuer"], "notes 8: iss=self only from proxies")
    reject("issuer_missing", token(body=claims(iss=DROP)), ["token:wrong_issuer", "token:field:iss"], "OIDC Core 2: iss required")
    dup_body = compact_json(claims())[:-1] + ',"iss":"https://evil.example/"}'
    reject("duplicate_issuer", jws(header(), dup_body.encode(), rs256(RSA_A)),
           ["token:malformed_json", "token:wrong_issuer"], "RFC 7519 4: reject duplicates or use the last one")
    reject("cpk_p256", token(body=claims(cpk=spki_b64(CLIENT_P256))), ["token:invalid_client_key"], "notes 5.4: cpk must be P-384", cd="p256_es256")
    reject("cpk_missing", token(body=claims(cpk=DROP)), ["token:field:cpk"], "notes 5.4: cpk signs the client data")
    der = bytearray(base64.b64decode(spki_b64(CLIENT)))
    der[-1] ^= 0x01
    reject("cpk_not_on_curve", token(body=claims(cpk=b64(bytes(der)))), ["token:invalid_client_key"], "notes 5.7 check 8")

    reject("client_data_signed_by_other_key", good, ["client_data:bad_signature"], "notes 5.6: signed by cpk", cd="signed_by_other_key")
    cd_sig = ["client_data:bad_signature", "client_data:malformed_jws"]
    reject("client_data_der_signature", good, cd_sig, "notes 5.6, RFC 7518 3.4: raw r||s, not DER", cd="der_signature")
    reject("client_data_truncated_95", good, cd_sig, "RFC 7518 3.4: 96 bytes", cd="truncated_95")
    reject("client_data_truncated_48", good, cd_sig, "RFC 7518 3.4", cd="truncated_48")
    reject("client_data_zero_signature", good, cd_sig, "RFC 7518 3.4 / FIPS 186-5: r, s in [1, n-1]", cd="zero_signature")
    reject("client_data_payload_modified", good, ["client_data:bad_signature"], "RFC 7515 5.2", cd="payload_modified")
    reject("client_data_alg_es256", good, ["client_data:alg_refused"], "notes 5.6: ES384 only", cd="alg_es256")
    reject("client_data_alg_none", good, ["client_data:alg_refused", "client_data:malformed_jws"], "notes 5.6", cd="alg_none")
    reject("client_data_alg_rs256", good, ["client_data:alg_refused"], "notes 5.6", cd="alg_rs256")

    proxy_body = claims(iss="self", leguuid="6f1b2c3d-4e5f-3a7b-8c9d-0e1f2a3b4c5d", ap=7)
    self_signed = jws({"alg": "ES384", "x5u": spki_b64(CLIENT)}, compact_json(proxy_body).encode(), es384(CLIENT))
    reject("self_signed_type_2", self_signed, ["envelope:auth_type"], "notes 5.2: type 2 only in proxy mode", env=envelope(self_signed, 2))
    reject("self_signed_type_0", self_signed, ["token:alg_refused", "token:field:kid"], "notes 5.7 check 3")
    reject("type_1", good, ["envelope:auth_type"], "notes 5.2: type 1 refused on a public listener", env=envelope(good, 1))
    legacy = compact_json({"AuthenticationType": 0, "Certificate": compact_json({"chain": [self_signed]})})
    reject("legacy_chain_without_token", good, ["envelope:field:Token"], "notes 5.2: Token required, chain ignored", env=legacy)
    return out


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: python3 -I tools/oracles/login_vectors.py <outdir>", file=sys.stderr)
        return 2
    outdir = pathlib.Path(sys.argv[1])
    outdir.mkdir(parents=True, exist_ok=True)
    document = {
        "generator": "tools/oracles/login_vectors.py",
        "python": platform.python_version(),
        "cryptography": cryptography.__version__,
        "now": NOW,
        "leeway": LEEWAY,
        "jwks": {
            "main": compact_json({"keys": [jwk(KID_A, RSA_A), jwk(KID_B, RSA_B)]}),
            "use_enc": compact_json({"keys": [jwk(KID_A, RSA_A, use="enc"), jwk(KID_B, RSA_B)]}),
        },
        "jwks_vectors": [
            {"name": "weak_1024_bit_key", "jwks": compact_json({"keys": [jwk("WEAK", RSA_WEAK)]}),
             "expect": "reject", "basis": "notes 5.3: modulus at least 2048 bits"},
            {"name": "weak_key_next_to_good_key", "jwks": compact_json({"keys": [jwk(KID_A, RSA_A), jwk("WEAK", RSA_WEAK)]}),
             "expect": "reject_or_skip_weak", "basis": "notes 5.3: a weak key is never used"},
            {"name": "two_good_keys", "jwks": compact_json({"keys": [jwk(KID_A, RSA_A), jwk(KID_B, RSA_B)]}),
             "expect": "accept", "basis": "notes 5.3"},
        ],
        "client_data": client_data_variants(),
        "vectors": vectors(),
    }
    (outdir / "vectors.json").write_text(json.dumps(document, indent=1, ensure_ascii=False) + "\n")
    print(f"{len(document['vectors'])} login vectors, {len(document['jwks_vectors'])} key set vectors")
    return 0


if __name__ == "__main__":
    sys.exit(main())
