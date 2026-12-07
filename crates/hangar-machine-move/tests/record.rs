use hangar_machine_move::record::{IncomingPhase, IncomingRecord, OutgoingPhase, OutgoingRecord, Recovery, Store, OFFER_TTL_SECS};

const OUT_ALL: [OutgoingPhase; 11] = [
    OutgoingPhase::Checking, OutgoingPhase::WaitingIdle, OutgoingPhase::Parked, OutgoingPhase::Packed, OutgoingPhase::Sent,
    OutgoingPhase::Opening, OutgoingPhase::ClosingSource, OutgoingPhase::Complete, OutgoingPhase::Restoring,
    OutgoingPhase::RolledBack, OutgoingPhase::Failed,
];

#[test]
fn outgoing_happy_path_and_restore_are_valid() {
    let mut record = OutgoingRecord::new("t3-a", "s", "b", 1.0);
    for next in [OutgoingPhase::WaitingIdle, OutgoingPhase::Parked, OutgoingPhase::Packed, OutgoingPhase::Sent,
        OutgoingPhase::Opening, OutgoingPhase::ClosingSource, OutgoingPhase::Complete] {
        record.advance(next, 2.0).unwrap();
    }
    assert_eq!(record.phase, OutgoingPhase::Complete);
    for from in [OutgoingPhase::Parked, OutgoingPhase::Packed, OutgoingPhase::Sent, OutgoingPhase::Opening] {
        assert!(from.can_go_to(OutgoingPhase::Restoring), "{from:?}");
    }
    assert!(OutgoingPhase::Restoring.can_go_to(OutgoingPhase::RolledBack));
    assert!(OutgoingPhase::WaitingIdle.can_go_to(OutgoingPhase::RolledBack));
}

#[test]
fn outgoing_invalid_transitions_are_refused() {
    for (from, to) in [
        (OutgoingPhase::ClosingSource, OutgoingPhase::Restoring),
        (OutgoingPhase::Opening, OutgoingPhase::Parked),
        (OutgoingPhase::Checking, OutgoingPhase::Packed),
        (OutgoingPhase::Sent, OutgoingPhase::Packed),
        (OutgoingPhase::Complete, OutgoingPhase::Restoring),
        (OutgoingPhase::RolledBack, OutgoingPhase::Parked),
        (OutgoingPhase::Failed, OutgoingPhase::Checking),
        (OutgoingPhase::Opening, OutgoingPhase::Complete),
    ] {
        assert!(!from.can_go_to(to), "{from:?} -> {to:?}");
    }
    let mut record = OutgoingRecord::new("t3-a", "s", "b", 1.0);
    let error = record.advance(OutgoingPhase::Sent, 2.0).unwrap_err();
    assert_eq!(error.code(), "machine_move_bad_transition");
    assert_eq!((record.phase, record.phase_at), (OutgoingPhase::Checking, 1.0));
}

#[test]
fn incoming_opened_never_goes_back_to_undone() {
    for (from, to) in [
        (IncomingPhase::Opened, IncomingPhase::Undone),
        (IncomingPhase::Committed, IncomingPhase::Undone),
        (IncomingPhase::Offered, IncomingPhase::Opened),
        (IncomingPhase::Undone, IncomingPhase::Opening),
        (IncomingPhase::Committed, IncomingPhase::Opened),
    ] {
        assert!(!from.can_go_to(to), "{from:?} -> {to:?}");
    }
    let mut record = IncomingRecord::new("t3-b", "s", "a", 1.0);
    for next in [IncomingPhase::Received, IncomingPhase::Opening, IncomingPhase::Opened, IncomingPhase::Committed] {
        record.advance(next, 2.0).unwrap();
    }
    for from in [IncomingPhase::Offered, IncomingPhase::Received, IncomingPhase::Opening] {
        assert!(from.can_go_to(IncomingPhase::Undone), "{from:?}");
    }
}

#[test]
fn only_parked_to_closing_source_blocks_revival() {
    let blocking: Vec<_> = OUT_ALL.into_iter().filter(|phase| phase.blocks_revival()).collect();
    assert_eq!(blocking, [OutgoingPhase::Parked, OutgoingPhase::Packed, OutgoingPhase::Sent, OutgoingPhase::Opening,
        OutgoingPhase::ClosingSource]);
}

#[test]
fn recovery_follows_the_spec_table() {
    use OutgoingPhase::*;
    for (phase, action) in [
        (Checking, Recovery::Cancel), (WaitingIdle, Recovery::Cancel),
        (Parked, Recovery::ReopenHere), (Packed, Recovery::ReopenHere),
        (Sent, Recovery::AbortThenReopen), (Opening, Recovery::AskTarget),
        (ClosingSource, Recovery::FinishClosing), (Complete, Recovery::Nothing),
    ] {
        assert_eq!(phase.recovery_action(), action, "{phase:?}");
    }
}

#[test]
fn offer_and_received_expire_after_one_hour() {
    assert_eq!(OFFER_TTL_SECS, 3600.0);
    let mut record = IncomingRecord::new("t3-b", "s", "a", 1000.0);
    assert!(!record.expired(1000.0 + 3599.0));
    assert!(record.expired(1000.0 + 3600.0));
    record.advance(IncomingPhase::Received, 5000.0).unwrap();
    assert!(!record.expired(5000.0 + 3599.0));
    assert!(record.expired(5000.0 + 3600.0));
    record.advance(IncomingPhase::Opening, 9000.0).unwrap();
    record.advance(IncomingPhase::Opened, 9000.0).unwrap();
    assert!(!record.expired(9000.0 + 100_000.0));
}

#[test]
fn records_are_saved_and_loaded_under_their_folders() {
    let base = tempfile::Builder::new().prefix("t3-record").tempdir().unwrap();
    let outgoing = Store::outgoing(base.path());
    let incoming = Store::incoming(base.path());
    let mut sent = OutgoingRecord::new("t3-a", "s", "b", 1.0);
    sent.advance(OutgoingPhase::Parked, 2.0).unwrap();
    outgoing.save("t3-a", &sent).unwrap();
    let offered = IncomingRecord::new("t3-b", "s", "a", 3.0);
    incoming.save("t3-b", &offered).unwrap();

    assert!(base.path().join("t3-a.json").is_file());
    assert!(base.path().join("incoming/t3-b.json").is_file());
    assert_eq!(outgoing.load::<OutgoingRecord>("t3-a").unwrap(), Some(sent.clone()));
    assert_eq!(incoming.load::<IncomingRecord>("t3-b").unwrap(), Some(offered));
    assert_eq!(outgoing.load::<OutgoingRecord>("t3-missing").unwrap(), None);
    let listed: Vec<OutgoingRecord> = outgoing.list().unwrap().into_iter().map(Result::unwrap).collect();
    assert_eq!(listed, [sent]);
    outgoing.remove("t3-a").unwrap();
    assert_eq!(outgoing.load::<OutgoingRecord>("t3-a").unwrap(), None);
}

#[test]
fn unreadable_record_is_an_error_with_code() {
    let base = tempfile::Builder::new().prefix("t3-record").tempdir().unwrap();
    std::fs::write(base.path().join("t3-bad.json"), b"{not json").unwrap();
    let store = Store::outgoing(base.path());
    assert_eq!(store.load::<OutgoingRecord>("t3-bad").unwrap_err().code(), "machine_move_record_unreadable");
    let listed = store.list::<OutgoingRecord>().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].as_ref().unwrap_err().code(), "machine_move_record_unreadable");
    assert_eq!(store.save("../t3-x", &1).unwrap_err().code(), "machine_move_bad_id");
}
