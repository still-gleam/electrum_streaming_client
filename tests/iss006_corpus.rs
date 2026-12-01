//! ISS-006 validation corpus — A/B deserializer tests over captured wire frames.
//!
//! Provenance: every frame marked `captured` was taken verbatim from a raw-socket
//! session against frigate 1.4.1 regtest on 2026-11-30 (log /tmp/iss006-fatal-frame.log,
//! /tmp/iss006-nc-raw.log on the code host; copies in the card report). Frames marked
//! `hypothesis` are reconstructed from the parallel-diagnosis reconciliation comment on
//! board card t_6b8428ea and were NOT observed on the wire (frigate 1.4.1's
//! `blockchain.scripthash.*` methods returned stub data and never pushed in any
//! reproduced flow).
//!
//! ARM A asserted the behavior of the pre-ISS-007 deserializer and pinned the defect
//! surface; with the typed-tolerance fix (card t_702f40ed, owner design ruling
//! 2026-11-30) landed, the named-object-fails pin is RETIRED — its red-state evidence
//! lives in this branch's history (tests failed with `missing field param_0` on the
//! pre-fix base) and in the standalone probe crate pinned to esc@01a6d42
//! (/tmp/iss006-deser-probe on the code host).
//! ARM B encodes the TARGET behavior spec per the ruling: named-object frames (incl.
//! missing-or-null status) must deserialize; a still-unparsable notification is
//! skipped LOUDLY (warn with raw payload + counter) while the connection survives.
//!
//! dsh-review fixes (2026-11-30): file gated on the `frigate` feature (SP variants
//! are cfg-gated upstream); the duplicated ARM B header test removed (the captured
//! params-object header frame already parses on this ISS-001-patched branch — the
//! ARM A test pins it); ARM B scripthash assertion strengthened to field level.
#![cfg(feature = "frigate")]

use electrum_streaming_client::notification::Notification;
use electrum_streaming_client::protocol::RawIncoming;

// ---- captured frames (verbatim bytes from the 2026-11-30 rig sessions) ----

/// SP subscription confirmation push, captured 17:22:44.53 (frigate 1.4.1).
/// Note frigate pushes notifications as NAMED OBJECTS with a dummy `"id":1`.
const F1_SP_PUSH_EMPTY_HISTORY: &str = r#"{"jsonrpc":"2.0","method":"blockchain.silentpayments.subscribe","params":{"subscription":{"address":"sprt1qqv4up7mpr77h2j3kcym4ns0yqwjv2d6alrmje77jkhfv06w6yr38cqkp7dwu4053dskq802wms25g4eak9969za7ypmxrfntac89k5k90gzspszp","labels":[0],"start_height":0},"progress":1.0,"history":[]},"id":1}"#;

/// SP push carrying the mempool leg (first-delivery candidate), captured 17:22:59.86.
const F2_SP_PUSH_MEMPOOL_HISTORY: &str = r#"{"jsonrpc":"2.0","method":"blockchain.silentpayments.subscribe","params":{"subscription":{"address":"sprt1qqv4up7mpr77h2j3kcym4ns0yqwjv2d6alrmje77jkhfv06w6yr38cqkp7dwu4053dskq802wms25g4eak9969za7ypmxrfntac89k5k90gzspszp","labels":[0],"start_height":0},"progress":1.0,"history":[{"height":0,"tx_hash":"57a17609b3eab8555fbf7aa5e479800cc522ffbf2dae6c8e26cbb85867788fbe","tweak_key":"03dedecfce7ccc8614bf6691f230c4d23bd6ed4c12ff16906a0f1849f9de2e08bc"}]},"id":1}"#;

/// Header notification push, frigate params-OBJECT shape (ISS-001), captured 17:22:54.86.
const F3_HEADER_PARAMS_OBJECT: &str = r#"{"jsonrpc":"2.0","method":"blockchain.headers.subscribe","params":{"header":{"height":14024,"hex":"000000204f1d5857563a67393fef3d0d716be0f86d8badad09ad76740f56e0a45866907801f21b66c71247d679a2024e9d610b18b420c80827b99dc9d159283be230f38ddba20d6bffff7f2001000000"}},"id":1}"#;

// ---- hypothesis frame (reconciliation comment; never observed on the wire) ----

/// scripthash.subscribe pushed as a named object — the parallel-diagnosis
/// hypothesis for the fatal frame.
const F4_SCRIPTHASH_NAMED_OBJECT: &str = r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"scripthash":"e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c","status":"f35290a17d0b2c1c4d1f2f4fd0be2f5ef3ea4a04a9db2bcbcc3ee77c194cafe2"}}"#;

// ---- standard-electrum control shapes ----

const F5_HEADER_SEQ: &str = r#"{"jsonrpc":"2.0","method":"blockchain.headers.subscribe","params":[{"height":14024,"hex":"000000204f1d5857563a67393fef3d0d716be0f86d8badad09ad76740f56e0a45866907801f21b66c71247d679a2024e9d610b18b420c80827b99dc9d159283be230f38ddba20d6bffff7f2001000000"}]}"#;

const F6_SCRIPTHASH_SEQ: &str = r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":["e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c","f35290a17d0b2c1c4d1f2f4fd0be2f5ef3ea4a04a9db2bcbcc3ee77c194cafe2"]}"#;

fn classify(raw: &str) -> Result<Notification, String> {
    let value: serde_json::Value = serde_json::from_str(raw).expect("corpus frame is valid json");
    match serde_json::from_value::<RawIncoming>(value) {
        Err(e) => Err(format!("RawIncoming classification failed: {e}")),
        Ok(RawIncoming::Response(_)) => {
            Err("frame classified as a response, not a notification".into())
        }
        Ok(RawIncoming::Notification(rn)) => {
            Notification::new(&rn).map_err(|e| format!("deserialize failed: {e}"))
        }
    }
}

// ============ ARM A — current (unpatched) behavior, must pass TODAY ============

#[test]
fn arma_sp_push_with_mempool_history_parses_on_unpatched() {
    let n = classify(F2_SP_PUSH_MEMPOOL_HISTORY).expect("SP push must parse");
    match n {
        Notification::SpSubscribe(sp) => {
            assert_eq!(sp.subscription.labels, vec![0]);
            assert_eq!(sp.history.len(), 1);
            assert_eq!(sp.history[0].height, 0); // mempool entry, height 0 — parses fine
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

#[test]
fn arma_sp_push_empty_history_parses_on_unpatched() {
    let n = classify(F1_SP_PUSH_EMPTY_HISTORY).expect("SP push must parse");
    assert!(matches!(n, Notification::SpSubscribe(_)));
}

#[test]
fn arma_header_params_object_on_iss001_patched_branch_parses() {
    // This validation branch carries the ISS-001 header fix (32780dc), so the
    // captured params-object header push PARSES here. On the unpatched 01a6d42
    // base it FAILS with `missing field param_0` — reproduced independently by the
    // standalone probe crate (/tmp/iss006-deser-probe on the code host), which pins
    // esc to bitcoindevkit@01a6d42 exactly; that probe output is the ARM-A red
    // evidence for the header shape.
    let n = classify(F3_HEADER_PARAMS_OBJECT).expect("header params-object parses on iss001 fix");
    assert!(matches!(n, Notification::Header(_)));
}

#[test]
fn arma_header_seq_control_parses() {
    let n = classify(F5_HEADER_SEQ).expect("standard header seq must parse");
    assert!(matches!(n, Notification::Header(_)));
}

#[test]
fn arma_scripthash_seq_control_parses() {
    let n = classify(F6_SCRIPTHASH_SEQ).expect("standard scripthash seq must parse");
    match n {
        Notification::ScriptHash(sh) => {
            assert_eq!(
                sh.script_hash().to_string(),
                "e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c"
            );
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

// ==== ARM B — TARGET behavior spec, landed by the ISS-007 typed-tolerance fix ====
// Owner design ruling 2026-11-30 (card t_702f40ed): skip-as-Unknown was rejected;
// named-object frames (incl. missing-or-null status) parse into ScriptHashNotification,
// and a still-unparsable notification is skipped LOUDLY (warn + counter) with the
// connection surviving. All assertions below are active in CI.

#[test]
fn armb_scripthash_named_object_parses_after_fix() {
    let n = classify(F4_SCRIPTHASH_NAMED_OBJECT).expect("named object must parse after fix");
    match n {
        Notification::ScriptHash(sh) => {
            assert_eq!(
                sh.script_hash().to_string(),
                "e0a5b3d347536e18579df8e7fa02a4ba00098d306a7d504440f78108638dcd0c"
            );
            assert_eq!(
                sh.script_status().map(|s| s.to_string()),
                Some(
                    "f35290a17d0b2c1c4d1f2f4fd0be2f5ef3ea4a04a9db2bcbcc3ee77c194cafe2".to_string()
                )
            );
        }
        other => panic!("wrong variant: {other:?}"),
    }
}

// ==== malformed-frame expectation, ENCODED per the owner ruling (2026-11-30) ====
// A notification that still fails to parse is NOT swallowed into
// Notification::Unknown silently: the connection survives, a warn line carries the
// raw payload, and the occurrence is counted. Full client-level coverage (read loop
// survival + warn capture) lives in tests/iss007_typed_tolerance.rs.

#[test]
fn armb_malformed_scripthash_frame_is_skipped_loudly_not_fatal() {
    use electrum_streaming_client::RequestTracker;

    let raw = serde_json::from_str::<RawIncoming>(
        r#"{"jsonrpc":"2.0","method":"blockchain.scripthash.subscribe","params":{"bogus":1}}"#,
    )
    .expect("wire line is valid JSON");

    let mut tracker = RequestTracker::new();
    let outcome = tracker.handle_incoming(raw);
    assert!(
        matches!(outcome, Ok(None)),
        "malformed frame must be skipped, not fatal: {outcome:?}"
    );
    assert_eq!(tracker.unparsed_notification_count(), 1, "must be counted");
}
