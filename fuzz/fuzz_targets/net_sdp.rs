#![no_main]

use lesslands_net::nethernet::identity;
use lesslands_net::nethernet::sdp::{
    Answer, Candidate, CandidateKind, IceCredentials, OUR_MAX_MESSAGE_SIZE, Offer, SdpLimits,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = SdpLimits::default();
    let Ok(offer) = Offer::parse(data, &limits) else {
        return;
    };
    assert!(offer.candidates.len() <= limits.max_candidates);
    assert!((2..=OUR_MAX_MESSAGE_SIZE).contains(&offer.max_message_size));
    let _ = format!("{offer:?}");
    let _ = identity::fingerprint_payload(&[offer.fingerprint]);

    let ice = IceCredentials {
        ufrag: offer.ice_ufrag.clone(),
        pwd: offer.ice_pwd.clone(),
    };
    let candidates = if offer.candidates.is_empty() {
        vec![Candidate {
            foundation: "1".to_string(),
            priority: 1,
            address: ([192, 0, 2, 1], 19132).into(),
            kind: CandidateKind::Host,
            related: None,
        }]
    } else {
        offer.candidates.clone()
    };
    let identity = offer.identity.as_deref().unwrap_or("QQ==");
    let answer = Answer {
        session_id: u64::from(offer.sctp_port),
        ice: &ice,
        fingerprint: offer.fingerprint,
        identity,
        mid: &offer.mid,
        candidates: &candidates,
    }
    .to_sdp();
    let Ok(answer) = answer else {
        panic!("answer from a valid offer failed: {answer:?}");
    };

    let flipped = answer.replace("a=setup:active", "a=setup:actpass");
    let Ok(again) = Offer::parse(flipped.as_bytes(), &limits) else {
        panic!("answer does not parse back");
    };
    assert_eq!(again.ice_ufrag, offer.ice_ufrag);
    assert_eq!(again.ice_pwd, offer.ice_pwd);
    assert_eq!(again.fingerprint, offer.fingerprint);
    assert_eq!(again.mid, offer.mid);
    assert_eq!(again.identity.as_deref(), Some(identity));
    assert_eq!(again.max_message_size, OUR_MAX_MESSAGE_SIZE);
    assert_eq!(again.candidates.len(), candidates.len());
    for (a, b) in again.candidates.iter().zip(&candidates) {
        assert_eq!(
            (&a.foundation, a.priority, a.address, a.kind),
            (&b.foundation, b.priority, b.address, b.kind)
        );
    }
});
