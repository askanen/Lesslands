use std::fmt;
use std::time::{Duration, Instant};

use str0m::config::DtlsCert;

use super::sdp::Fingerprint;

pub const DEFAULT_ROTATION: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CertificateError;

impl fmt::Display for CertificateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DTLS certificate generation failed")
    }
}

impl std::error::Error for CertificateError {}

#[derive(Clone)]
pub struct DtlsIdentity {
    certificate: DtlsCert,
    fingerprint: Fingerprint,
    created: Instant,
}

impl fmt::Debug for DtlsIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DtlsIdentity")
            .field("fingerprint", &self.fingerprint.digest_text())
            .finish_non_exhaustive()
    }
}

impl DtlsIdentity {
    pub fn generate(now: Instant) -> Result<Self, CertificateError> {
        let certificate =
            dimpl::certificate::generate_self_signed_certificate().map_err(|_| CertificateError)?;
        let digest: [u8; 32] = certificate
            .fingerprint()
            .try_into()
            .map_err(|_| CertificateError)?;
        Ok(Self {
            certificate,
            fingerprint: Fingerprint(digest),
            created: now,
        })
    }

    pub fn certificate(&self) -> &DtlsCert {
        &self.certificate
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    pub fn is_older_than(&self, age: Duration, now: Instant) -> bool {
        now.saturating_duration_since(self.created) >= age
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_distinct_p256_certificates() -> Result<(), CertificateError> {
        let now = Instant::now();
        let a = DtlsIdentity::generate(now)?;
        let b = DtlsIdentity::generate(now)?;
        assert_ne!(a.fingerprint(), b.fingerprint());
        assert!(!a.certificate().certificate.is_empty());
        assert!(!format!("{a:?}").contains("private"));
        assert!(!a.is_older_than(DEFAULT_ROTATION, now));
        assert!(a.is_older_than(DEFAULT_ROTATION, now + DEFAULT_ROTATION));
        Ok(())
    }
}
