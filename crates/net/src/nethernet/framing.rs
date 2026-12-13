use std::borrow::Cow;
use std::fmt;

use super::sdp::OUR_MAX_MESSAGE_SIZE;

pub const HEADER_LEN: usize = 1;
pub const MAX_FRAGMENTS: usize = 255;
pub const MIN_FRAME: usize = HEADER_LEN + 1;
pub const DEFAULT_MAX_MESSAGE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FramingLimits {
    max_frame: usize,
    max_message: usize,
}

impl Default for FramingLimits {
    fn default() -> Self {
        Self {
            max_frame: OUR_MAX_MESSAGE_SIZE as usize,
            max_message: DEFAULT_MAX_MESSAGE,
        }
    }
}

impl FramingLimits {
    pub fn new(max_frame: usize, max_message: usize) -> Result<Self, FramingError> {
        if max_frame < MIN_FRAME || max_message == 0 {
            return Err(FramingError::InvalidLimits);
        }
        Ok(Self {
            max_frame,
            max_message,
        })
    }

    pub fn max_frame(&self) -> usize {
        self.max_frame
    }

    pub fn max_message(&self) -> usize {
        self.max_message
    }

    fn max_payload(&self) -> usize {
        self.max_frame.saturating_sub(HEADER_LEN)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FramingError {
    InvalidLimits,
    EmptyFrame,
    EmptyPayload,
    FrameTooLarge { len: usize, max: usize },
    UnexpectedHeader { expected: u8, got: u8 },
    TooManyFragments { count: usize },
    MessageTooLarge { len: usize, max: usize },
    FragmentedUnreliable { header: u8 },
    EmptyMessage,
}

impl fmt::Display for FramingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLimits => f.write_str("invalid framing limits"),
            Self::EmptyFrame => f.write_str("empty frame"),
            Self::EmptyPayload => f.write_str("frame without payload"),
            Self::FrameTooLarge { len, max } => write!(f, "frame of {len} bytes exceeds {max}"),
            Self::UnexpectedHeader { expected, got } => {
                write!(f, "fragment header {got}, expected {expected}")
            }
            Self::TooManyFragments { count } => {
                write!(f, "{count} fragments exceed {MAX_FRAGMENTS}")
            }
            Self::MessageTooLarge { len, max } => {
                write!(f, "message of at least {len} bytes exceeds {max}")
            }
            Self::FragmentedUnreliable { header } => {
                write!(f, "fragment header {header} on the unreliable channel")
            }
            Self::EmptyMessage => f.write_str("empty message"),
        }
    }
}

impl std::error::Error for FramingError {}

#[derive(Debug)]
struct Pending {
    next: u8,
    buf: Vec<u8>,
}

#[derive(Debug)]
pub struct Reassembler {
    limits: FramingLimits,
    pending: Option<Pending>,
}

impl Reassembler {
    pub fn new(limits: FramingLimits) -> Self {
        Self {
            limits,
            pending: None,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.pending.is_none()
    }

    pub fn buffered(&self) -> usize {
        self.pending.as_ref().map_or(0, |p| p.buf.len())
    }

    pub fn push<'a>(&mut self, frame: &'a [u8]) -> Result<Option<Cow<'a, [u8]>>, FramingError> {
        let result = self.push_inner(frame);
        if result.is_err() {
            self.pending = None;
        }
        result
    }

    fn push_inner<'a>(&mut self, frame: &'a [u8]) -> Result<Option<Cow<'a, [u8]>>, FramingError> {
        let (header, payload) = split_frame(frame, &self.limits)?;
        let max = self.limits.max_message;
        let remaining = usize::from(header);
        match self.pending.take() {
            None => {
                let count = remaining.saturating_add(1);
                if count > MAX_FRAGMENTS {
                    return Err(FramingError::TooManyFragments { count });
                }
                let at_least = payload.len().saturating_add(remaining);
                if at_least > max {
                    return Err(FramingError::MessageTooLarge { len: at_least, max });
                }
                match header.checked_sub(1) {
                    None => Ok(Some(Cow::Borrowed(payload))),
                    Some(next) => {
                        self.pending = Some(Pending {
                            next,
                            buf: payload.to_vec(),
                        });
                        Ok(None)
                    }
                }
            }
            Some(mut pending) => {
                if header != pending.next {
                    return Err(FramingError::UnexpectedHeader {
                        expected: pending.next,
                        got: header,
                    });
                }
                let len = pending.buf.len().saturating_add(payload.len());
                let at_least = len.saturating_add(remaining);
                if at_least > max {
                    return Err(FramingError::MessageTooLarge { len: at_least, max });
                }
                grow(&mut pending.buf, len, max);
                pending.buf.extend_from_slice(payload);
                match header.checked_sub(1) {
                    None => Ok(Some(Cow::Owned(pending.buf))),
                    Some(next) => {
                        pending.next = next;
                        self.pending = Some(pending);
                        Ok(None)
                    }
                }
            }
        }
    }
}

fn grow(buf: &mut Vec<u8>, needed: usize, max: usize) {
    if buf.capacity() < needed {
        let target = needed.max(buf.capacity().saturating_mul(2)).min(max);
        buf.reserve_exact(target.saturating_sub(buf.len()));
    }
}

fn split_frame<'a>(
    frame: &'a [u8],
    limits: &FramingLimits,
) -> Result<(u8, &'a [u8]), FramingError> {
    let (&header, payload) = frame.split_first().ok_or(FramingError::EmptyFrame)?;
    if frame.len() > limits.max_frame {
        return Err(FramingError::FrameTooLarge {
            len: frame.len(),
            max: limits.max_frame,
        });
    }
    if payload.is_empty() {
        return Err(FramingError::EmptyPayload);
    }
    Ok((header, payload))
}

pub fn unreliable_payload<'a>(
    frame: &'a [u8],
    limits: &FramingLimits,
) -> Result<&'a [u8], FramingError> {
    let (header, payload) = split_frame(frame, limits)?;
    if header != 0 {
        return Err(FramingError::FragmentedUnreliable { header });
    }
    if payload.len() > limits.max_message {
        return Err(FramingError::MessageTooLarge {
            len: payload.len(),
            max: limits.max_message,
        });
    }
    Ok(payload)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fragment<'a> {
    pub header: u8,
    pub payload: &'a [u8],
}

impl Fragment<'_> {
    pub fn write_into(&self, out: &mut Vec<u8>) {
        out.reserve(self.payload.len().saturating_add(HEADER_LEN));
        out.push(self.header);
        out.extend_from_slice(self.payload);
    }

    pub fn to_frame(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_into(&mut out);
        out
    }
}

#[derive(Debug, Clone)]
pub struct Fragments<'a> {
    chunks: std::slice::Chunks<'a, u8>,
    remaining: u8,
}

impl<'a> Iterator for Fragments<'a> {
    type Item = Fragment<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let payload = self.chunks.next()?;
        let header = self.remaining;
        self.remaining = self.remaining.saturating_sub(1);
        Some(Fragment { header, payload })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.chunks.size_hint()
    }
}

impl ExactSizeIterator for Fragments<'_> {}

pub fn fragments<'a>(
    message: &'a [u8],
    limits: &FramingLimits,
) -> Result<Fragments<'a>, FramingError> {
    if message.is_empty() {
        return Err(FramingError::EmptyMessage);
    }
    if message.len() > limits.max_message {
        return Err(FramingError::MessageTooLarge {
            len: message.len(),
            max: limits.max_message,
        });
    }
    let size = limits.max_payload().max(1);
    let count = message.len().div_ceil(size);
    let remaining = count
        .checked_sub(1)
        .and_then(|r| u8::try_from(r).ok())
        .filter(|_| count <= MAX_FRAGMENTS)
        .ok_or(FramingError::TooManyFragments { count })?;
    Ok(Fragments {
        chunks: message.chunks(size),
        remaining,
    })
}

pub fn unreliable_frame(message: &[u8], limits: &FramingLimits) -> Result<Vec<u8>, FramingError> {
    let mut it = fragments(message, limits)?;
    match (it.next(), it.next()) {
        (Some(fragment), None) => Ok(fragment.to_frame()),
        _ => Err(FramingError::TooManyFragments {
            count: it.len().saturating_add(2),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn limits(max_frame: usize, max_message: usize) -> Result<FramingLimits, FramingError> {
        FramingLimits::new(max_frame, max_message)
    }

    #[test]
    fn single_frame_is_borrowed() -> TestResult {
        let mut r = Reassembler::new(FramingLimits::default());
        let out = r.push(&[0, 1, 2, 3])?;
        assert!(matches!(out, Some(Cow::Borrowed(&[1, 2, 3]))));
        assert!(r.is_idle());
        Ok(())
    }

    #[test]
    fn round_trip() -> TestResult {
        let l = limits(5, 1000)?;
        let message: Vec<u8> = (0..=255u8).cycle().take(999).collect();
        let frames: Vec<Vec<u8>> = fragments(&message, &l)?.map(|f| f.to_frame()).collect();
        assert_eq!(frames.len(), 250);
        assert_eq!(frames.first().and_then(|f| f.first()), Some(&249));
        assert_eq!(frames.last().and_then(|f| f.first()), Some(&0));
        let mut r = Reassembler::new(l);
        let mut out = None;
        for f in &frames {
            assert!(out.is_none());
            out = r.push(f)?.map(Cow::into_owned);
        }
        assert_eq!(out, Some(message));
        assert!(r.is_idle());
        Ok(())
    }

    #[test]
    fn fragment_count_limits() -> TestResult {
        let l = limits(2, usize::MAX)?;
        assert_eq!(fragments(&[7; 255], &l)?.len(), 255);
        assert_eq!(
            fragments(&[7; 256], &l).map(|_| ()),
            Err(FramingError::TooManyFragments { count: 256 })
        );
        assert_eq!(
            fragments(&[], &l).map(|_| ()),
            Err(FramingError::EmptyMessage)
        );
        let small = limits(2, 3)?;
        assert_eq!(
            fragments(&[1; 4], &small).map(|_| ()),
            Err(FramingError::MessageTooLarge { len: 4, max: 3 })
        );
        Ok(())
    }

    #[test]
    fn hostile_frames() -> TestResult {
        let l = limits(8, 64)?;
        let mut r = Reassembler::new(l);
        assert_eq!(r.push(&[]), Err(FramingError::EmptyFrame));
        assert_eq!(r.push(&[0]), Err(FramingError::EmptyPayload));
        assert_eq!(
            r.push(&[0; 9]),
            Err(FramingError::FrameTooLarge { len: 9, max: 8 })
        );
        assert_eq!(
            r.push(&[255, 1]),
            Err(FramingError::TooManyFragments { count: 256 })
        );
        assert_eq!(
            r.push(&[100, 1]),
            Err(FramingError::MessageTooLarge { len: 101, max: 64 })
        );

        assert_eq!(r.push(&[2, 1])?, None);
        assert_eq!(
            r.push(&[2, 1]),
            Err(FramingError::UnexpectedHeader {
                expected: 1,
                got: 2
            })
        );
        assert!(r.is_idle());

        assert_eq!(r.push(&[2, 1])?, None);
        assert_eq!(
            r.push(&[0, 1]),
            Err(FramingError::UnexpectedHeader {
                expected: 1,
                got: 0
            })
        );

        assert_eq!(r.push(&[3, 1, 2, 3, 4, 5, 6, 7])?, None);
        assert_eq!(r.buffered(), 7);
        Ok(())
    }

    #[test]
    fn message_cap_counts_buffered_data() -> TestResult {
        let l = limits(8, 20)?;
        let mut r = Reassembler::new(l);
        assert_eq!(r.push(&[2, 1, 1, 1, 1, 1, 1, 1])?, None);
        assert_eq!(r.push(&[1, 1, 1, 1, 1, 1, 1, 1])?, None);
        assert_eq!(
            r.push(&[0, 1, 1, 1, 1, 1, 1, 1]),
            Err(FramingError::MessageTooLarge { len: 21, max: 20 })
        );
        assert!(r.is_idle());
        Ok(())
    }

    #[test]
    fn buffer_never_exceeds_cap() -> TestResult {
        let l = limits(1001, 3000)?;
        let mut r = Reassembler::new(l);
        let mut frame = vec![2u8];
        frame.extend_from_slice(&[9; 1000]);
        assert_eq!(r.push(&frame)?, None);
        if let Some(f) = frame.first_mut() {
            *f = 1;
        }
        assert_eq!(r.push(&frame)?, None);
        assert!(r.pending.as_ref().map_or(0, |p| p.buf.capacity()) <= 3000);
        Ok(())
    }

    #[test]
    fn unreliable_channel() -> TestResult {
        let l = limits(4, 16)?;
        assert_eq!(unreliable_payload(&[0, 1, 2], &l)?, &[1, 2]);
        assert_eq!(
            unreliable_payload(&[1, 1, 2], &l),
            Err(FramingError::FragmentedUnreliable { header: 1 })
        );
        assert_eq!(
            unreliable_payload(&[0], &l),
            Err(FramingError::EmptyPayload)
        );
        assert_eq!(unreliable_frame(&[1, 2, 3], &l)?, vec![0, 1, 2, 3]);
        assert_eq!(
            unreliable_frame(&[1, 2, 3, 4], &l),
            Err(FramingError::TooManyFragments { count: 2 })
        );
        Ok(())
    }

    #[test]
    fn invalid_limits() {
        assert_eq!(FramingLimits::new(1, 10), Err(FramingError::InvalidLimits));
        assert_eq!(FramingLimits::new(2, 0), Err(FramingError::InvalidLimits));
    }
}
