//! ISS-007 typed-tolerance tests (owner design ruling 2026-11-30, card t_702f40ed).
//!
//! Two legs, both TDD'd red against the pre-fix base (fb4c154):
//!
//! 1. TYPED ACCEPTANCE — `ScriptHashNotification` must deserialize every observed
//!    `blockchain.scripthash.subscribe` params shape (full back-compat, ISS-001
//!    precedent): the Frigate named object `{"scripthash":…,"status":…}` including
//!    missing-or-null status, the positional sequence, and the `param_0`/`param_1`
//!    object form.
//! 2. TYPED TOLERANCE — a notification that STILL fails to parse must not be
//!    swallowed silently and must not kill the connection: the read loop survives,
//!    a warn line carrying the raw payload is emitted, and the occurrence is
//!    counted (`RequestTracker::unparsed_notification_count`) so silent protocol
//!    drift cannot persist. (The sibling t_75e29f24 skip was silent-at-warn-level
//!    and had no counter; this is the loud replacement per the ruling.)

use std::io::Cursor;
use std::sync::Mutex;
use std::sync::OnceLock;

use electrum_streaming_client::notification::Notification;
use electrum_streaming_client::{BlockingClient, Event, RawIncoming, RequestTracker};

// ---- fixtures (F4 family from tests/iss006_corpus.rs, plus status variants) ----

/// Frigate named object WITH status (corpus F4 — hypothesis shape, parallel-diagnosis
/// reconciliation comment on t_6b8428ea).
const NAMED_OBJECT_WITH_STATUS: &str = r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"scripthash":"e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c","status":"f35290a17d0b2c1c4d1f2f4fd0be2f5ef3ea4a04a9db2bcbcc3ee77c194cafe2"}}"#;

/// Named object with the status key MISSING — frigate may push before a status exists.
const NAMED_OBJECT_MISSING_STATUS: &str = r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"scripthash":"e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c"}}"#;

/// Named object with an explicit null status.
const NAMED_OBJECT_NULL_STATUS: &str = r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"scripthash":"e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c","status":null}}"#;

/// Legacy esc shape: param_0/param_1 object keys.
const PARAM_0_OBJECT: &str = r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"param_0":"e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c","param_1":"f35290a17d0b2c1c4d1f2f4fd0be2f5ef3ea4a04a9db2bcbcc3ee77c194cafe2"}}"#;

/// Known method, genuinely unparseable params (wrong shape entirely). A typed
/// tolerance must skip this LOUDLY, not parse it and not kill the socket.
const MALFORMED_LINE: &str =
    r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"bogus":1}}"#;

/// Valid header notification delivered AFTER the malformed frame — proves the read
/// loop kept consuming.
const GOOD_HEADER_LINE: &str = r#"{"jsonrpc":"2.0","method":"blockchain.headers.subscribe","params":{"header":{"hex":"00000020fcd7f7e380fd5fb5bfe1bcee32a35b9da783cb911cca22d2229955fe37862d0d080dfa886ecc24a75f1ad2f87b5e675e77661327fb54ec010998a8866ccc024cbc70046bffff7f2002000000","height":2715}}}"#;

const HASH: &str = "e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c";
const STATUS: &str = "f35290a17d0b2c1c4d1f2f4fd0be2f5ef3ea4a04a9db2bcbcc3ee77c194cafe2";

fn parse_line(line: &str) -> RawIncoming {
    serde_json::from_str(line).expect("wire line is valid JSON")
}

fn expect_scripthash(raw: &RawIncoming) -> Notification {
    match raw {
        RawIncoming::Notification(rn) => Notification::new(rn).expect("must deserialize"),
        other => panic!("expected a notification, got {other:?}"),
    }
}

// ==== Leg 1: typed acceptance of every observed scripthash shape ====

#[test]
fn scripthash_named_object_with_status_parses() {
    let n = expect_scripthash(&parse_line(NAMED_OBJECT_WITH_STATUS));
    match n {
        Notification::ScriptHash(sh) => {
            assert_eq!(sh.script_hash().to_string(), HASH);
            assert_eq!(
                sh.script_status().map(|s| s.to_string()),
                Some(STATUS.to_string())
            );
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

#[test]
fn scripthash_named_object_missing_status_parses() {
    let n = expect_scripthash(&parse_line(NAMED_OBJECT_MISSING_STATUS));
    match n {
        Notification::ScriptHash(sh) => {
            assert_eq!(sh.script_hash().to_string(), HASH);
            assert_eq!(sh.script_status(), None, "missing status must read as None");
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

#[test]
fn scripthash_named_object_null_status_parses() {
    let n = expect_scripthash(&parse_line(NAMED_OBJECT_NULL_STATUS));
    match n {
        Notification::ScriptHash(sh) => {
            assert_eq!(sh.script_hash().to_string(), HASH);
            assert_eq!(sh.script_status(), None, "null status must read as None");
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

#[test]
fn scripthash_param_0_object_parses() {
    let n = expect_scripthash(&parse_line(PARAM_0_OBJECT));
    match n {
        Notification::ScriptHash(sh) => {
            assert_eq!(sh.script_hash().to_string(), HASH);
            assert_eq!(
                sh.script_status().map(|s| s.to_string()),
                Some(STATUS.to_string())
            );
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

// ==== Leg 2: typed tolerance — loud skip, connection survives ====

/// Client-level: the wire carries a malformed scripthash notification followed by a
/// valid header notification. The read thread must exit normally (socket stays up —
/// the non-negotiable), exactly one event must surface (the valid header), and a
/// warn line carrying the raw payload must have been emitted.
#[test]
fn connection_survives_malformed_notification_with_loud_warn() {
    let _log = test_logger(); // capture warn! records for this process
    let captured = test_logger_captured();

    let mut wire = String::new();
    wire.push_str(MALFORMED_LINE);
    wire.push('\n');
    wire.push_str(GOOD_HEADER_LINE);
    wire.push('\n');

    let (_client, events, read_join, _write_join) =
        BlockingClient::new(Cursor::new(wire.into_bytes()), Vec::new());

    let mut delivered: Vec<Event> = Vec::new();
    for event in events.iter() {
        delivered.push(event);
    }

    let read_result = read_join.join().expect("read thread panicked");
    assert!(
        read_result.is_ok(),
        "read thread died on the malformed notification: {read_result:?}"
    );

    assert_eq!(
        delivered.len(),
        1,
        "expected exactly one event (the valid header) after the malformed frame"
    );
    assert!(delivered.iter().any(|e| matches!(
        e,
        Event::Notification(Notification::Header(h)) if h.height() == 2715
    )));

    // LOUD, not silent: a warn record naming the method AND carrying the raw payload.
    let warns = captured.lock().unwrap().clone();
    let hit = warns.iter().find(|line| {
        line.contains("blockchain.scripthash.subscribe") && line.contains("\"bogus\":1")
    });
    assert!(
        hit.is_some(),
        "expected a warn line with method + raw payload, got: {warns:?}"
    );
}

/// Tracker-level: a malformed notification is skipped (`Ok(None)`), counted, and
/// processing continues; a well-formed notification still yields its event.
#[test]
fn handle_incoming_skips_counts_and_keeps_processing() {
    let mut tracker = RequestTracker::new();
    assert_eq!(tracker.unparsed_notification_count(), 0);

    let outcome = tracker.handle_incoming(parse_line(MALFORMED_LINE));
    assert!(
        matches!(outcome, Ok(None)),
        "malformed notification must be skipped, not fatal: {outcome:?}"
    );
    assert_eq!(
        tracker.unparsed_notification_count(),
        1,
        "the malformed occurrence must be visible in the counter"
    );

    let outcome = tracker
        .handle_incoming(parse_line(GOOD_HEADER_LINE))
        .expect("still processing");
    assert!(matches!(outcome, Some(Event::Notification(_))));
    assert_eq!(tracker.unparsed_notification_count(), 1);
}

/// Tracker-level back-compat: every accepted scripthash shape yields its event.
#[test]
fn handle_incoming_yields_all_accepted_scripthash_shapes() {
    for line in [
        NAMED_OBJECT_WITH_STATUS,
        NAMED_OBJECT_MISSING_STATUS,
        NAMED_OBJECT_NULL_STATUS,
        PARAM_0_OBJECT,
    ] {
        let mut tracker = RequestTracker::new();
        let outcome = tracker
            .handle_incoming(parse_line(line))
            .expect("must process");
        assert!(
            matches!(
                outcome,
                Some(Event::Notification(Notification::ScriptHash(_)))
            ),
            "line must yield a ScriptHash event: {line}"
        );
    }
}

// ---- minimal capturing logger (tests run in one process; register once) ----

fn test_logger() -> &'static Mutex<Vec<String>> {
    static CAPTURED: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    static INSTALL: OnceLock<()> = OnceLock::new();
    let captured = CAPTURED.get_or_init(|| Mutex::new(Vec::new()));
    INSTALL.get_or_init(|| {
        let _ = log::set_boxed_logger(Box::new(CaptureLogger {
            captured: Box::new(|| CAPTURED.get().expect("captured initialized")),
        }));
        log::set_max_level(log::LevelFilter::Debug);
    });
    captured
}

fn test_logger_captured() -> &'static Mutex<Vec<String>> {
    test_logger()
}

struct CaptureLogger {
    captured: Box<dyn Fn() -> &'static Mutex<Vec<String>> + Send + Sync>,
}

impl log::Log for CaptureLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Debug
    }

    fn log(&self, record: &log::Record) {
        (self.captured)()
            .lock()
            .unwrap()
            .push(format!("[{}] {}", record.level(), record.args()));
    }

    fn flush(&self) {}
}
