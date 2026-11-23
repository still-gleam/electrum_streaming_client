//! ISS-001 regression tests: HeaderNotification must accept every observed
//! `blockchain.headers.subscribe` notification params shape.
//!
//! Shapes:
//! - standard Electrum: params = one-element seq `[{"hex":...,"height":N}]`
//! - Frigate 1.4.1:     params = object `{"header":{"hex":...,"height":N}}`
//! - esc-legacy object: params = `{"param_0":{"hex":...,"height":N}}`
//!
//! The Frigate shape previously failed to deserialize, and
//! `RequestTracker::handle_incoming` turned that parse error into an IO error,
//! killing the connection on every new block (the ISS-001 reconnect loop).

use electrum_streaming_client::notification::HeaderNotification;

// Real regtest header mined on the dana test rig (height 2715).
const HEX: &str = "00000020fcd7f7e380fd5fb5bfe1bcee32a35b9da783cb911cca22d2229955fe37862d0d080dfa886ecc24a75f1ad2f87b5e675e77661327fb54ec010998a8866ccc024cbc70046bffff7f2002000000";
const HEIGHT: u32 = 2715;

#[test]
fn header_notification_accepts_standard_seq_params() {
    let params = serde_json::json!([{ "hex": HEX, "height": HEIGHT }]);
    let n: HeaderNotification = serde_json::from_value(params).expect("seq shape must parse");
    assert_eq!(n.height(), HEIGHT);
    assert_eq!(n.header().block_hash().to_string().len(), 64);
}

#[test]
fn header_notification_accepts_frigate_object_params() {
    // Exact shape observed on the rig 2026-11-23 (raw socket probe):
    // {"method":"blockchain.headers.subscribe","params":{"header":{"height":N,"hex":...}}}
    let params = serde_json::json!({ "header": { "hex": HEX, "height": HEIGHT } });
    let n: HeaderNotification = serde_json::from_value(params).expect("frigate shape must parse");
    assert_eq!(n.height(), HEIGHT);
    assert_eq!(n.header().block_hash().to_string().len(), 64);
}

#[test]
fn header_notification_accepts_legacy_param_0_params() {
    let params = serde_json::json!({ "param_0": { "hex": HEX, "height": HEIGHT } });
    let n: HeaderNotification = serde_json::from_value(params).expect("legacy shape must parse");
    assert_eq!(n.height(), HEIGHT);
}

#[test]
fn header_notification_rejects_garbage() {
    let params = serde_json::json!({ "unknown_key": { "hex": HEX, "height": HEIGHT } });
    assert!(serde_json::from_value::<HeaderNotification>(params).is_err());
}
