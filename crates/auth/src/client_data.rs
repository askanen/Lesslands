use std::fmt;

use crate::b64;
use crate::error::{AuthError, FieldProblem, Part};
use crate::fields::Fields;
use crate::json::{self, Object, Value};
use crate::jws::{self, ES384};
use crate::key::ClientKey;
use crate::limits::{
    CLIENT_DATA_JSON, MAX_ANIMATION_FRAMES, MAX_ANIMATIONS, MAX_CAPE_IMAGE_LEN,
    MAX_CLIENT_DATA_LEN, MAX_COLOR_LEN, MAX_DEVICE_TEXT_LEN, MAX_GAME_VERSION_LEN, MAX_IMAGE_SIDE,
    MAX_LANGUAGE_CODE_LEN, MAX_PERSONA_PIECES, MAX_PIECE_TINT_COLORS, MAX_SERVER_ADDRESS_LEN,
    MAX_SHORT_TEXT_LEN, MAX_SKIN_ANIMATION_DATA_LEN, MAX_SKIN_IMAGE_LEN, MAX_SKIN_JSON_LEN,
    MAX_SKIN_TEXT_LEN, MAX_TINT_COLORS_PER_PIECE, SKIN_JSON,
};

const UUID_LEN: usize = 36;
const MAX_PLATFORM_ONLINE_ID_LEN: usize = 20;
const MAX_CLIENT_PLAYFAB_ID_LEN: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub struct ClientData {
    pub game_version: String,
    pub device_os: u8,
    pub device_model: String,
    pub device_id: String,
    pub language_code: String,
    pub server_address: String,
    pub client_random_id: i64,
    pub self_signed_id: String,
    pub platform_offline_id: String,
    pub platform_online_id: String,
    pub playfab_id: String,
    pub ui_profile: u8,
    pub gui_scale: i32,
    pub current_input_mode: i32,
    pub default_input_mode: i32,
    pub platform_type: i32,
    pub graphics_mode: i32,
    pub memory_tier: i32,
    pub max_view_distance: i32,
    pub skin: Skin,
}

#[derive(Clone, PartialEq)]
pub struct Skin {
    pub id: String,
    pub image: SkinImage,
    pub cape: SkinImage,
    pub cape_id: String,
    pub geometry: Vec<u8>,
    pub geometry_engine_version: String,
    pub resource_patch: Vec<u8>,
    pub animation_data: String,
    pub animations: Vec<SkinAnimation>,
    pub arm_size: String,
    pub color: String,
    pub persona: bool,
    pub premium: bool,
    pub cape_on_classic_skin: bool,
    pub override_appearance: bool,
    pub persona_pieces: Vec<PersonaPiece>,
    pub piece_tint_colors: Vec<PieceTintColor>,
}

impl fmt::Debug for Skin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Skin")
            .field("id", &self.id)
            .field("image", &self.image)
            .field("cape", &self.cape)
            .field("geometry_len", &self.geometry.len())
            .field("resource_patch_len", &self.resource_patch.len())
            .field("animations", &self.animations)
            .field("persona", &self.persona)
            .field("persona_pieces", &self.persona_pieces.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SkinImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl fmt::Debug for SkinImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SkinImage({}x{}, {} bytes)",
            self.width,
            self.height,
            self.data.len()
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SkinAnimation {
    pub image: SkinImage,
    pub kind: u8,
    pub frames: f32,
    pub expression: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonaPiece {
    pub piece_id: String,
    pub piece_type: String,
    pub pack_id: String,
    pub product_id: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceTintColor {
    pub piece_type: String,
    pub colors: Vec<String>,
}

pub(crate) fn verify(jwt: &str, key: &ClientKey) -> Result<ClientData, AuthError> {
    let jws = jws::split(jwt, Part::ClientData)?;
    jws.require_alg(ES384)?;
    if !key.verify_es384(jws.signing_input.as_bytes(), &jws.signature) {
        return Err(AuthError::BadSignature(Part::ClientData));
    }
    from_object(&jws.payload_object(MAX_CLIENT_DATA_LEN, CLIENT_DATA_JSON)?)
}

#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn from_json(json: &[u8]) -> Result<ClientData, AuthError> {
    let object = json::parse_object(json, CLIENT_DATA_JSON)
        .map_err(|e| AuthError::Json(Part::ClientData, e))?;
    from_object(&object)
}

fn from_object(object: &Object) -> Result<ClientData, AuthError> {
    let f = Fields::new(object, Part::ClientData);
    Ok(ClientData {
        game_version: checked_required(
            &f,
            "GameVersion",
            MAX_GAME_VERSION_LEN,
            valid_game_version,
        )?,
        device_os: f.ranged("DeviceOS", 1..=15, None)?,
        device_model: f.text_or_empty("DeviceModel", MAX_DEVICE_TEXT_LEN)?,
        device_id: f.text_or_empty("DeviceId", MAX_DEVICE_TEXT_LEN)?,
        language_code: checked_required(
            &f,
            "LanguageCode",
            MAX_LANGUAGE_CODE_LEN,
            valid_language_code,
        )?,
        server_address: f.text_or_empty("ServerAddress", MAX_SERVER_ADDRESS_LEN)?,
        client_random_id: f.int_opt("ClientRandomId")?.unwrap_or(0),
        self_signed_id: f.checked_text("SelfSignedId", UUID_LEN, is_uuid)?,
        platform_offline_id: f.checked_text("PlatformOfflineId", UUID_LEN, is_uuid)?,
        platform_online_id: f.checked_text(
            "PlatformOnlineId",
            MAX_PLATFORM_ONLINE_ID_LEN,
            |s| s.bytes().all(|b| b.is_ascii_digit()),
        )?,
        playfab_id: f.checked_text("PlayFabId", MAX_CLIENT_PLAYFAB_ID_LEN, |s| {
            s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })?,
        ui_profile: f.ranged("UIProfile", 0..=2, Some(0))?,
        gui_scale: f.i32_or_zero("GuiScale")?,
        current_input_mode: f.i32_or_zero("CurrentInputMode")?,
        default_input_mode: f.i32_or_zero("DefaultInputMode")?,
        platform_type: f.i32_or_zero("PlatformType")?,
        graphics_mode: f.i32_or_zero("GraphicsMode")?,
        memory_tier: f.i32_or_zero("MemoryTier")?,
        max_view_distance: f.i32_or_zero("MaxViewDistance")?,
        skin: skin(&f)?,
    })
}

fn skin(f: &Fields<'_>) -> Result<Skin, AuthError> {
    let id = f.text("SkinId", MAX_SKIN_TEXT_LEN)?;
    if id.is_empty() {
        return Err(f.error("SkinId", FieldProblem::Invalid));
    }
    Ok(Skin {
        id: id.to_owned(),
        image: image(f, ImageFields::SKIN, MAX_SKIN_IMAGE_LEN, true)?,
        cape: image(f, ImageFields::CAPE, MAX_CAPE_IMAGE_LEN, false)?,
        cape_id: f.text_or_empty("CapeId", MAX_SKIN_TEXT_LEN)?,
        geometry: skin_json(f, "SkinGeometryData", Part::SkinGeometry, false)?,
        geometry_engine_version: f
            .text_or_empty("SkinGeometryDataEngineVersion", MAX_SHORT_TEXT_LEN)?,
        resource_patch: skin_json(f, "SkinResourcePatch", Part::SkinResourcePatch, true)?,
        animation_data: f.opaque_text_or_empty("SkinAnimationData", MAX_SKIN_ANIMATION_DATA_LEN)?,
        animations: animations(f)?,
        arm_size: f.text_or_empty("ArmSize", MAX_SHORT_TEXT_LEN)?,
        color: f.text_or_empty("SkinColor", MAX_COLOR_LEN)?,
        persona: f.bool_or_false("PersonaSkin")?,
        premium: f.bool_or_false("PremiumSkin")?,
        cape_on_classic_skin: f.bool_or_false("CapeOnClassicSkin")?,
        override_appearance: f.bool_or_false("OverrideSkin")?,
        persona_pieces: persona_pieces(f)?,
        piece_tint_colors: piece_tint_colors(f)?,
    })
}

struct ImageFields {
    data: &'static str,
    width: &'static str,
    height: &'static str,
}

impl ImageFields {
    const SKIN: Self = Self {
        data: "SkinData",
        width: "SkinImageWidth",
        height: "SkinImageHeight",
    };
    const CAPE: Self = Self {
        data: "CapeData",
        width: "CapeImageWidth",
        height: "CapeImageHeight",
    };
    const ANIMATION: Self = Self {
        data: "Image",
        width: "ImageWidth",
        height: "ImageHeight",
    };
}

fn image(
    f: &Fields<'_>,
    names: ImageFields,
    max_len: usize,
    required: bool,
) -> Result<SkinImage, AuthError> {
    let (min_side, default) = if required { (1, None) } else { (0, Some(0)) };
    let width: u32 = f.ranged(names.width, min_side..=i64::from(MAX_IMAGE_SIDE), default)?;
    let height: u32 = f.ranged(names.height, min_side..=i64::from(MAX_IMAGE_SIDE), default)?;
    let expected = usize::try_from(width)
        .ok()
        .zip(usize::try_from(height).ok())
        .and_then(|(w, h)| w.checked_mul(h)?.checked_mul(4))
        .filter(|len| *len <= max_len)
        .ok_or_else(|| f.error(names.data, FieldProblem::TooLong))?;
    let text = match f.get(names.data) {
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(f.error(names.data, FieldProblem::WrongType)),
        None if required => return Err(f.error(names.data, FieldProblem::Missing)),
        None => "",
    };
    if text.len() != b64::padded_len(expected) {
        return Err(f.error(names.data, FieldProblem::SizeMismatch));
    }
    let data =
        b64::standard(text, expected).map_err(|_| f.error(names.data, FieldProblem::Invalid))?;
    if data.len() != expected {
        return Err(f.error(names.data, FieldProblem::SizeMismatch));
    }
    Ok(SkinImage {
        width,
        height,
        data,
    })
}

fn skin_json(
    f: &Fields<'_>,
    field: &'static str,
    part: Part,
    required: bool,
) -> Result<Vec<u8>, AuthError> {
    if required && f.get(field).is_none() {
        return Err(f.error(field, FieldProblem::Missing));
    }
    let bytes = f.base64(field, MAX_SKIN_JSON_LEN)?;
    if bytes.is_empty() {
        return if required {
            Err(f.error(field, FieldProblem::Invalid))
        } else {
            Ok(bytes)
        };
    }
    json::validate_object(&bytes, SKIN_JSON).map_err(|e| AuthError::Json(part, e))?;
    Ok(bytes)
}

fn animations(f: &Fields<'_>) -> Result<Vec<SkinAnimation>, AuthError> {
    f.array_or_empty("AnimatedImageData", MAX_ANIMATIONS)?
        .iter()
        .map(|entry| {
            let a = f.object_at("AnimatedImageData", entry)?;
            let frames = a.number_opt("Frames")?.unwrap_or(0.0);
            if !(0.0..=MAX_ANIMATION_FRAMES).contains(&frames) {
                return Err(a.error("Frames", FieldProblem::OutOfRange));
            }
            Ok(SkinAnimation {
                image: image(&a, ImageFields::ANIMATION, MAX_SKIN_IMAGE_LEN, false)?,
                kind: a.ranged("Type", 0..=3, Some(0))?,
                frames: frames as f32,
                expression: a.i32_or_zero("AnimationExpression")?,
            })
        })
        .collect()
}

fn persona_pieces(f: &Fields<'_>) -> Result<Vec<PersonaPiece>, AuthError> {
    f.array_or_empty("PersonaPieces", MAX_PERSONA_PIECES)?
        .iter()
        .map(|entry| {
            let p = f.object_at("PersonaPieces", entry)?;
            Ok(PersonaPiece {
                piece_id: p.text_or_empty("PieceId", MAX_SHORT_TEXT_LEN)?,
                piece_type: p.text_or_empty("PieceType", MAX_SHORT_TEXT_LEN)?,
                pack_id: p.text_or_empty("PackId", MAX_SHORT_TEXT_LEN)?,
                product_id: p.text_or_empty("ProductId", MAX_SHORT_TEXT_LEN)?,
                is_default: p.bool_or_false("IsDefault")?,
            })
        })
        .collect()
}

fn piece_tint_colors(f: &Fields<'_>) -> Result<Vec<PieceTintColor>, AuthError> {
    f.array_or_empty("PieceTintColors", MAX_PIECE_TINT_COLORS)?
        .iter()
        .map(|entry| {
            let t = f.object_at("PieceTintColors", entry)?;
            let colors = t
                .array_or_empty("Colors", MAX_TINT_COLORS_PER_PIECE)?
                .iter()
                .map(|c| match c {
                    Value::String(s)
                        if s.len() <= MAX_COLOR_LEN && s.bytes().all(|b| b.is_ascii_graphic()) =>
                    {
                        Ok(s.clone())
                    }
                    Value::String(_) => Err(t.error("Colors", FieldProblem::Invalid)),
                    _ => Err(t.error("Colors", FieldProblem::WrongType)),
                })
                .collect::<Result<_, _>>()?;
            Ok(PieceTintColor {
                piece_type: t.text_or_empty("PieceType", MAX_SHORT_TEXT_LEN)?,
                colors,
            })
        })
        .collect()
}

fn checked_required(
    f: &Fields<'_>,
    field: &'static str,
    max_len: usize,
    valid: fn(&str) -> bool,
) -> Result<String, AuthError> {
    let s = f.text(field, max_len)?;
    if valid(s) {
        Ok(s.to_owned())
    } else {
        Err(f.error(field, FieldProblem::Invalid))
    }
}

fn valid_game_version(s: &str) -> bool {
    s.split('.')
        .all(|part| !part.is_empty() && part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit()))
}

fn valid_language_code(s: &str) -> bool {
    s.len() >= 2
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_uuid(s: &str) -> bool {
    s.len() == UUID_LEN
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::JsonError;
    use crate::limits::MAX_JSON_DEPTH;
    use crate::test_util::{
        TestResult, b64url, client_data_json, client_key_der_b64, compact, es384_key, es384_sign,
    };
    use base64ct::{Base64, Encoding};

    fn field_error(field: &'static str, problem: FieldProblem) -> AuthError {
        AuthError::field(Part::ClientData, field, problem)
    }

    fn patched(overrides: &[(&str, &str)]) -> Result<ClientData, AuthError> {
        from_json(client_data_json(overrides).as_bytes())
    }

    #[test]
    fn parses_typical_client_data() -> TestResult {
        let data = patched(&[])?;
        assert_eq!(data.game_version, "1.26.70");
        assert_eq!(data.device_os, 7);
        assert_eq!(data.language_code, "en_US");
        assert_eq!(data.client_random_id, -1_234_567_890_123);
        assert_eq!(data.gui_scale, -1);
        assert_eq!(data.skin.id, "custom.skin");
        assert_eq!((data.skin.image.width, data.skin.image.height), (64, 64));
        assert_eq!(data.skin.image.data.len(), 64 * 64 * 4);
        assert!(data.skin.cape.data.is_empty());
        assert_eq!(data.skin.animations.len(), 1);
        assert_eq!(
            data.skin.animations.first().map(|a| (a.kind, a.frames)),
            Some((1, 2.0))
        );
        assert_eq!(data.skin.persona_pieces.len(), 1);
        assert_eq!(
            data.skin.piece_tint_colors.first().map(|t| t.colors.len()),
            Some(4)
        );
        assert!(!data.skin.geometry.is_empty());
        assert!(format!("{data:?}").len() < 2048);

        let cape = format!(r#""{}""#, Base64::encode_string(&[7u8; 64 * 32 * 4]));
        let with_cape = patched(&[
            ("CapeImageWidth", "64"),
            ("CapeImageHeight", "32"),
            ("CapeData", &cape),
        ])?;
        assert_eq!(with_cape.skin.cape.data.len(), 64 * 32 * 4);
        let minimal = patched(&[
            ("AnimatedImageData", "null"),
            ("PersonaPieces", "null"),
            ("PieceTintColors", "null"),
            ("SkinGeometryData", r#""""#),
            ("DeviceId", "null"),
        ])?;
        assert!(minimal.skin.animations.is_empty() && minimal.skin.geometry.is_empty());
        Ok(())
    }

    #[test]
    fn verifies_the_client_signature() -> TestResult {
        let signing = es384_key(11)?;
        let key = ClientKey::from_claim(&Value::String(client_key_der_b64(&signing)))?;
        let payload = client_data_json(&[]);
        let header = b64url(br#"{"alg":"ES384","x5u":"ignored"}"#);
        let input = format!("{header}.{}", b64url(payload.as_bytes()));
        let jwt = format!(
            "{input}.{}",
            b64url(&es384_sign(&signing, input.as_bytes()))
        );
        assert_eq!(verify(&jwt, &key)?.device_os, 7);

        let forged = format!(
            "{input}.{}",
            b64url(&es384_sign(&es384_key(12)?, input.as_bytes()))
        );
        assert_eq!(
            verify(&forged, &key),
            Err(AuthError::BadSignature(Part::ClientData))
        );

        let rs = compact(r#"{"alg":"RS256"}"#, payload.as_bytes(), b"x");
        assert_eq!(
            verify(&rs, &key),
            Err(AuthError::AlgorithmRefused(Part::ClientData))
        );
        let none = compact(r#"{"alg":"none"}"#, payload.as_bytes(), b"");
        assert_eq!(
            verify(&none, &key),
            Err(AuthError::AlgorithmRefused(Part::ClientData))
        );
        Ok(())
    }

    #[test]
    fn checks_required_fields_and_formats() {
        for (key, value, expected) in [
            (
                "GameVersion",
                "null",
                field_error("GameVersion", FieldProblem::Missing),
            ),
            (
                "GameVersion",
                r#""1..70""#,
                field_error("GameVersion", FieldProblem::Invalid),
            ),
            (
                "GameVersion",
                r#""1.26.70a""#,
                field_error("GameVersion", FieldProblem::Invalid),
            ),
            (
                "DeviceOS",
                "0",
                field_error("DeviceOS", FieldProblem::OutOfRange),
            ),
            (
                "DeviceOS",
                "16",
                field_error("DeviceOS", FieldProblem::OutOfRange),
            ),
            (
                "DeviceOS",
                r#""7""#,
                field_error("DeviceOS", FieldProblem::WrongType),
            ),
            (
                "DeviceOS",
                "null",
                field_error("DeviceOS", FieldProblem::Missing),
            ),
            (
                "LanguageCode",
                r#""e""#,
                field_error("LanguageCode", FieldProblem::Invalid),
            ),
            (
                "LanguageCode",
                r#""en US""#,
                field_error("LanguageCode", FieldProblem::Invalid),
            ),
            (
                "SelfSignedId",
                r#""not-a-uuid""#,
                field_error("SelfSignedId", FieldProblem::Invalid),
            ),
            (
                "PlatformOnlineId",
                r#""12a""#,
                field_error("PlatformOnlineId", FieldProblem::Invalid),
            ),
            (
                "PlayFabId",
                r#""ABC""#,
                field_error("PlayFabId", FieldProblem::Invalid),
            ),
            (
                "UIProfile",
                "3",
                field_error("UIProfile", FieldProblem::OutOfRange),
            ),
            (
                "GuiScale",
                "4294967296",
                field_error("GuiScale", FieldProblem::OutOfRange),
            ),
            (
                "GuiScale",
                "1.5",
                field_error("GuiScale", FieldProblem::WrongType),
            ),
            (
                "ClientRandomId",
                "1e3",
                field_error("ClientRandomId", FieldProblem::WrongType),
            ),
            (
                "DeviceModel",
                r#""a\u0000b""#,
                field_error("DeviceModel", FieldProblem::Invalid),
            ),
            (
                "SkinId",
                r#""""#,
                field_error("SkinId", FieldProblem::Invalid),
            ),
            (
                "PersonaSkin",
                "1",
                field_error("PersonaSkin", FieldProblem::WrongType),
            ),
            (
                "SkinResourcePatch",
                r#""""#,
                field_error("SkinResourcePatch", FieldProblem::Invalid),
            ),
            (
                "SkinResourcePatch",
                "null",
                field_error("SkinResourcePatch", FieldProblem::Missing),
            ),
            (
                "PersonaPieces",
                "{}",
                field_error("PersonaPieces", FieldProblem::WrongType),
            ),
            (
                "PersonaPieces",
                "[1]",
                field_error("PersonaPieces", FieldProblem::WrongType),
            ),
            (
                "PersonaPieces",
                r#"[{"PieceId":5}]"#,
                field_error("PieceId", FieldProblem::WrongType),
            ),
            (
                "PieceTintColors",
                r##"[{"Colors":["#0","#0","#0","#0","#0"]}]"##,
                field_error("Colors", FieldProblem::TooMany),
            ),
            (
                "PieceTintColors",
                r#"[{"Colors":[1]}]"#,
                field_error("Colors", FieldProblem::WrongType),
            ),
            (
                "PieceTintColors",
                r##"[{"Colors":["# 0"]}]"##,
                field_error("Colors", FieldProblem::Invalid),
            ),
        ] {
            assert_eq!(
                patched(&[(key, value)]).err(),
                Some(expected),
                "{key}: {value}"
            );
        }
    }

    #[test]
    fn bounds_text_fields_and_lists() {
        let quoted = |c: &str, n: usize| format!(r#""{}""#, c.repeat(n));
        for (key, value) in [
            ("DeviceModel", quoted("m", MAX_DEVICE_TEXT_LEN + 1)),
            ("ServerAddress", quoted("a", MAX_SERVER_ADDRESS_LEN + 1)),
            ("SkinId", quoted("s", MAX_SKIN_TEXT_LEN + 1)),
            (
                "SkinAnimationData",
                quoted("d", MAX_SKIN_ANIMATION_DATA_LEN + 1),
            ),
            ("SkinColor", quoted("c", MAX_COLOR_LEN + 1)),
            ("PlayFabId", quoted("a", MAX_CLIENT_PLAYFAB_ID_LEN + 1)),
            ("SelfSignedId", quoted("a", UUID_LEN + 1)),
        ] {
            assert_eq!(
                patched(&[(key, &value)]).err(),
                Some(field_error(key, FieldProblem::TooLong)),
                "{key}"
            );
        }
        let list = |n: usize| format!("[{}{{}}]", "{},".repeat(n));
        for (key, max) in [
            ("PersonaPieces", MAX_PERSONA_PIECES),
            ("PieceTintColors", MAX_PIECE_TINT_COLORS),
            ("AnimatedImageData", MAX_ANIMATIONS),
        ] {
            assert!(patched(&[(key, &list(max - 1))]).is_ok(), "{key}");
            assert_eq!(
                patched(&[(key, &list(max))]).err(),
                Some(field_error(key, FieldProblem::TooMany)),
                "{key}"
            );
        }
    }

    #[test]
    fn checks_image_sizes() {
        let full_length_garbage = format!(r#""{}""#, "!".repeat(b64::padded_len(64 * 64 * 4)));
        let ten_bytes = format!(r#""{}""#, Base64::encode_string(&[1u8; 10]));
        for (overrides, expected) in [
            (
                vec![("SkinImageWidth", "0")],
                field_error("SkinImageWidth", FieldProblem::OutOfRange),
            ),
            (
                vec![("SkinImageWidth", "513")],
                field_error("SkinImageWidth", FieldProblem::OutOfRange),
            ),
            (
                vec![("SkinImageWidth", "-64")],
                field_error("SkinImageWidth", FieldProblem::OutOfRange),
            ),
            (
                vec![("SkinImageWidth", "null")],
                field_error("SkinImageWidth", FieldProblem::Missing),
            ),
            (
                vec![("SkinImageWidth", "128")],
                field_error("SkinData", FieldProblem::SizeMismatch),
            ),
            (
                vec![("SkinImageWidth", "512"), ("SkinImageHeight", "512")],
                field_error("SkinData", FieldProblem::TooLong),
            ),
            (
                vec![("SkinData", "null")],
                field_error("SkinData", FieldProblem::Missing),
            ),
            (
                vec![("SkinData", "7")],
                field_error("SkinData", FieldProblem::WrongType),
            ),
            (
                vec![("SkinData", r#""!!!""#)],
                field_error("SkinData", FieldProblem::SizeMismatch),
            ),
            (
                vec![("SkinData", &full_length_garbage)],
                field_error("SkinData", FieldProblem::Invalid),
            ),
            (
                vec![
                    ("SkinImageWidth", "1"),
                    ("SkinImageHeight", "3"),
                    ("SkinData", &ten_bytes),
                ],
                field_error("SkinData", FieldProblem::SizeMismatch),
            ),
            (
                vec![("CapeImageWidth", "32"), ("CapeImageHeight", "32")],
                field_error("CapeData", FieldProblem::SizeMismatch),
            ),
            (
                vec![("CapeImageWidth", "256"), ("CapeImageHeight", "128")],
                field_error("CapeData", FieldProblem::TooLong),
            ),
            (
                vec![(
                    "AnimatedImageData",
                    r#"[{"ImageWidth":32,"ImageHeight":32,"Image":"AAAA","Type":1,"Frames":1}]"#,
                )],
                field_error("Image", FieldProblem::SizeMismatch),
            ),
            (
                vec![("AnimatedImageData", r#"[{"Type":4}]"#)],
                field_error("Type", FieldProblem::OutOfRange),
            ),
            (
                vec![("AnimatedImageData", r#"[{"Frames":-1}]"#)],
                field_error("Frames", FieldProblem::OutOfRange),
            ),
            (
                vec![("AnimatedImageData", r#"[{"Frames":1e9}]"#)],
                field_error("Frames", FieldProblem::OutOfRange),
            ),
            (
                vec![("AnimatedImageData", r#"[{"Frames":"2"}]"#)],
                field_error("Frames", FieldProblem::WrongType),
            ),
        ] {
            assert_eq!(patched(&overrides).err(), Some(expected), "{overrides:?}");
        }
    }

    #[test]
    fn validates_skin_json_blobs() {
        let encoded = |json: &[u8]| format!(r#""{}""#, Base64::encode_string(json));
        let deep = format!(
            "{{\"a\":{}{}}}",
            "[".repeat(MAX_JSON_DEPTH),
            "]".repeat(MAX_JSON_DEPTH)
        );
        let oversized = encoded(&vec![b' '; MAX_SKIN_JSON_LEN + 1]);
        for (key, value, expected) in [
            (
                "SkinGeometryData",
                encoded(b"[]"),
                AuthError::Json(Part::SkinGeometry, JsonError::NotAnObject),
            ),
            (
                "SkinGeometryData",
                encoded(b"{"),
                AuthError::Json(Part::SkinGeometry, JsonError::UnexpectedEnd),
            ),
            (
                "SkinGeometryData",
                encoded(deep.as_bytes()),
                AuthError::Json(Part::SkinGeometry, JsonError::TooDeep),
            ),
            (
                "SkinGeometryData",
                r#""%%%%""#.to_string(),
                field_error("SkinGeometryData", FieldProblem::Invalid),
            ),
            (
                "SkinGeometryData",
                oversized,
                field_error("SkinGeometryData", FieldProblem::TooLong),
            ),
            (
                "SkinResourcePatch",
                encoded(b"\"x\""),
                AuthError::Json(Part::SkinResourcePatch, JsonError::NotAnObject),
            ),
        ] {
            assert_eq!(patched(&[(key, &value)]).err(), Some(expected), "{key}");
        }
    }

    #[test]
    fn rejects_malformed_deep_and_wide_client_data_json() {
        assert_eq!(
            from_json(b"{\"GameVersion\":").err(),
            Some(AuthError::Json(Part::ClientData, JsonError::UnexpectedEnd))
        );
        assert_eq!(
            patched(&[("Extra", "[[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]")]).err(),
            Some(AuthError::Json(Part::ClientData, JsonError::TooDeep))
        );
        let wide = format!("[{}0]", "0,".repeat(5000));
        assert_eq!(
            patched(&[("Extra", &wide)]).err(),
            Some(AuthError::Json(Part::ClientData, JsonError::TooManyValues))
        );
        let duplicate = client_data_json(&[]).replacen('{', r#"{"DeviceOS":1,"#, 1);
        assert_eq!(
            from_json(duplicate.as_bytes()).err(),
            Some(AuthError::Json(Part::ClientData, JsonError::DuplicateKey))
        );
    }
}
