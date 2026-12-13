use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonError {
    NotUtf8,
    UnexpectedEnd,
    UnexpectedCharacter,
    TrailingCharacters,
    TooDeep,
    TooManyValues,
    InvalidNumber,
    NumberOutOfRange,
    InvalidEscape,
    InvalidSurrogate,
    ControlCharacter,
    DuplicateKey,
    NotAnObject,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotUtf8 => "not UTF-8",
            Self::UnexpectedEnd => "unexpected end",
            Self::UnexpectedCharacter => "unexpected character",
            Self::TrailingCharacters => "trailing characters",
            Self::TooDeep => "nesting too deep",
            Self::TooManyValues => "too many values",
            Self::InvalidNumber => "invalid number",
            Self::NumberOutOfRange => "number out of range",
            Self::InvalidEscape => "invalid escape",
            Self::InvalidSurrogate => "invalid surrogate pair",
            Self::ControlCharacter => "unescaped control character",
            Self::DuplicateKey => "duplicate key",
            Self::NotAnObject => "not an object",
        })
    }
}

impl std::error::Error for JsonError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    ConnectionRequest,
    Envelope,
    Token,
    ClientData,
    SkinGeometry,
    SkinResourcePatch,
    Assertion,
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ConnectionRequest => "connection request",
            Self::Envelope => "envelope",
            Self::Token => "identity token",
            Self::ClientData => "client data",
            Self::SkinGeometry => "skin geometry",
            Self::SkinResourcePatch => "skin resource patch",
            Self::Assertion => "identity assertion",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldProblem {
    Missing,
    WrongType,
    TooLong,
    TooMany,
    Invalid,
    OutOfRange,
    SizeMismatch,
}

impl fmt::Display for FieldProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Missing => "missing",
            Self::WrongType => "wrong type",
            Self::TooLong => "too long",
            Self::TooMany => "too many entries",
            Self::Invalid => "invalid",
            Self::OutOfRange => "out of range",
            Self::SizeMismatch => "size does not match dimensions",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    TooLarge(Part),
    Truncated(Part),
    LengthOutOfRange(Part),
    TrailingBytes(usize),
    Json(Part, JsonError),
    Field {
        part: Part,
        field: &'static str,
        problem: FieldProblem,
    },
    AuthenticationTypeRefused,
    MalformedJws(Part),
    AlgorithmRefused(Part),
    CriticalHeader(Part),
    UnknownKeyId,
    BadSignature(Part),
    WrongIssuer,
    WrongAudience,
    Expired,
    NotYetValid,
    IssuedInFuture,
    InvalidClientKey,
}

impl AuthError {
    pub(crate) fn field(part: Part, field: &'static str, problem: FieldProblem) -> Self {
        Self::Field {
            part,
            field,
            problem,
        }
    }

    pub fn is_likely_benign(&self) -> bool {
        matches!(
            self,
            Self::Expired | Self::NotYetValid | Self::IssuedInFuture | Self::UnknownKeyId
        )
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(part) => write!(f, "{part} too large"),
            Self::Truncated(part) => write!(f, "{part} truncated"),
            Self::LengthOutOfRange(part) => write!(f, "{part} length out of range"),
            Self::TrailingBytes(n) => write!(f, "{n} trailing bytes after the client data"),
            Self::Json(part, e) => write!(f, "{part}: malformed JSON: {e}"),
            Self::Field {
                part,
                field,
                problem,
            } => write!(f, "{part}: field {field} {problem}"),
            Self::AuthenticationTypeRefused => f.write_str("authentication type refused"),
            Self::MalformedJws(part) => write!(f, "{part}: malformed JWS"),
            Self::AlgorithmRefused(part) => write!(f, "{part}: signature algorithm refused"),
            Self::CriticalHeader(part) => write!(f, "{part}: unsupported critical header"),
            Self::UnknownKeyId => f.write_str("identity token signed by an unknown key"),
            Self::BadSignature(part) => write!(f, "{part}: bad signature"),
            Self::WrongIssuer => f.write_str("identity token from another issuer"),
            Self::WrongAudience => f.write_str("identity token for another audience"),
            Self::Expired => f.write_str("identity token expired"),
            Self::NotYetValid => f.write_str("identity token not yet valid"),
            Self::IssuedInFuture => f.write_str("identity token issued in the future"),
            Self::InvalidClientKey => f.write_str("client public key is not a P-384 point"),
        }
    }
}

impl std::error::Error for AuthError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwksError {
    TooLarge,
    Json(JsonError),
    MissingKeys,
    TooManyKeys,
    InvalidKey { index: usize, field: &'static str },
    WeakKey { index: usize },
    DuplicateKeyId,
    NoUsableKey,
}

impl fmt::Display for JwksError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("key set too large"),
            Self::Json(e) => write!(f, "key set: malformed JSON: {e}"),
            Self::MissingKeys => f.write_str("key set has no keys array"),
            Self::TooManyKeys => f.write_str("key set has too many keys"),
            Self::InvalidKey { index, field } => write!(f, "key {index}: invalid {field}"),
            Self::WeakKey { index } => write!(f, "key {index}: modulus size out of range"),
            Self::DuplicateKeyId => f.write_str("key set repeats a key id"),
            Self::NoUsableKey => f.write_str("key set has no RSA signing key"),
        }
    }
}

impl std::error::Error for JwksError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwksFileError {
    Io(std::io::ErrorKind),
    NotAFile,
    Invalid(JwksError),
}

impl fmt::Display for JwksFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(kind) => write!(f, "cannot read the key set file: {kind}"),
            Self::NotAFile => f.write_str("the key set path is not a regular file"),
            Self::Invalid(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for JwksFileError {}
