//! Regression tests: a malformed server notification must NOT kill the connection.
//!
//! Escape analysis (frigate-restart card t_75e29f24, defect A class): a server-initiated
//! notification whose params fail to deserialize made `RequestTracker::handle_incoming`
//! return `ProcessError::CannotDeserializeNotification`, which the client read loop turned
//! into an IO error — tearing down the connection on a single bad frame. Recovery must not
//! be the delivery mechanism: the client survives, logs the payload, and skips it.

use std::io::Cursor;

use electrum_streaming_client::notification::Notification;
use electrum_streaming_client::{BlockingClient, Event, RawIncoming, RequestTracker};

// Real regtest header mined on the dana test rig (height 2715) — same fixture as
// tests/header_notification_shapes.rs; embedded verbatim in GOOD_LINE below.
const HEIGHT: u32 = 2715;

// Known method, unparseable params (unknown key — fails HeaderNotification deserialization).
const MALFORMED_LINE: &str = "{\"jsonrpc\":\"2.0\",\"method\":\"blockchain.headers.subscribe\",\"params\":{\"bogus\":1}}";
// Valid Frigate-shaped header notification (the shape ISS-001 fixed).
const GOOD_LINE: &str = "{\"jsonrpc\":\"2.0\",\"method\":\"blockchain.headers.subscribe\",\"params\":{\"header\":{\"hex\":\"00000020fcd7f7e380fd5fb5bfe1bcee32a35b9da783cb911cca22d2229955fe37862d0d080dfa886ecc24a75f1ad2f87b5e675e77661327fb54ec010998a8866ccc024cbc70046bffff7f2002000000\",\"height\":2715}}}";

/// Client-level: the wire carries a malformed notification followed by a valid one; the
/// connection survives the malformed frame and the valid notification is still delivered.
#[test]
fn connection_survives_a_malformed_notification() {
    let mut wire = String::new();
    wire.push_str(MALFORMED_LINE);
    wire.push('\n');
    wire.push_str(GOOD_LINE);
    wire.push('\n');

    let (_client, events, read_join, _write_join) =
        BlockingClient::new(Cursor::new(wire.into_bytes()), Vec::new());

    let mut delivered: Vec<Event> = Vec::new();
    for event in events.iter() {
        delivered.push(event);
    }

    // The read thread must have exited NORMALLY (connection survived), not with the
    // IO-wrapped deserialize error.
    let read_result = read_join.join().expect("read thread panicked");
    assert!(
        read_result.is_ok(),
        "read thread died on the malformed notification: {:?}",
        read_result
    );

    // The malformed payload was skipped (no event surfaced for it) and the valid
    // notification that followed was still delivered — exactly one event total
    // (dsh review nit: pins that the skipped frame surfaces nothing, of any kind).
    assert_eq!(
        delivered.len(),
        1,
        "expected exactly one event (the valid header) after the malformed frame"
    );
    let headers: Vec<u32> = delivered
        .iter()
        .filter_map(|event| match event {
            Event::Notification(Notification::Header(header)) => Some(header.height()),
            _ => None,
        })
        .collect();
    assert_eq!(
        headers,
        vec![HEIGHT],
        "expected exactly the valid header notification after the malformed frame"
    );
}

/// Tracker-level: `handle_incoming` logs-and-skips a malformed notification (`Ok(None)`)
/// instead of erroring, and a well-formed notification around it still processes.
#[test]
fn handle_incoming_skips_malformed_notification_and_keeps_processing() {
    let mut tracker = RequestTracker::new();

    let malformed: RawIncoming = serde_json::from_str(MALFORMED_LINE).expect("wire line parses");
    let outcome = tracker.handle_incoming(malformed);
    assert!(
        matches!(outcome, Ok(None)),
        "malformed notification must be skipped, not fatal: {:?}",
        outcome
    );

    let good: RawIncoming = serde_json::from_str(GOOD_LINE).expect("wire line parses");
    let outcome = tracker.handle_incoming(good).expect("still processing");
    assert!(matches!(outcome, Some(Event::Notification(_))));
}
