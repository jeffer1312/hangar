use hangar_machine_move::git::MAX_PACKAGE_BYTES;
use hangar_machine_move::intake::{fitted, git_ceiling, git_refusal, Intake, MAX_WHOLE_BYTES, PART_BYTES};
use hangar_machine_move::mode::{ConversationMode::{self, Native, Summary}, SummaryReason};
use serde_json::json;

const MIB: u64 = 1024 * 1024;

fn goes(intake: Option<&Intake>, git: u64, conversation: u64) -> ConversationMode { fitted(Native, intake, git, conversation) }

#[test]
fn a_large_conversation_goes_whole_unless_the_other_machine_cannot_take_it() {
    let large = 550 * MIB;
    let roomy = Intake::here(Some(100 * 1024 * MIB));
    assert_eq!(goes(Some(&roomy), 1, large), Native);
    assert_eq!(goes(Some(&Intake::here(None)), 1, large), Native, "disco que não se leu não recusa");
    assert_eq!(goes(Some(&roomy), 1, MAX_WHOLE_BYTES), Summary(SummaryReason::TooBig));
    assert_eq!(goes(Some(&Intake::here(Some(large))), 0, large), Summary(SummaryReason::NoSpace), "o pacote e o conteúdo aberto ficam juntos");
    assert_eq!(goes(Some(&Intake::here(Some(850 * MIB))), 1, large), Summary(SummaryReason::NoSpace), "a que não encolhe também tem de caber");
    let other = Summary(SummaryReason::OtherPath);
    assert_eq!(fitted(other, Some(&roomy), 1, 1), other, "o que o agente não leva inteiro segue no resumo");
}

#[test]
fn local_changes_that_do_not_fit_are_refused_before_the_session_stops() {
    let code = |intake: Option<&Intake>, git| git_refusal(intake, git).map(|(code, _)| code);
    assert_eq!(code(Some(&Intake::here(Some(1024 * MIB))), 2048 * MIB), Some("machine_move_no_space"));
    assert_eq!(code(Some(&Intake::here(None)), MAX_WHOLE_BYTES + 1), Some("machine_move_package_too_big"));
    assert_eq!(code(Some(&Intake::here(Some(1024 * MIB))), 10 * MIB), None);
    assert_eq!(code(None, MAX_PACKAGE_BYTES), None);
}

#[test]
fn the_version_that_does_not_say_what_it_takes_keeps_the_old_ceiling() {
    assert_eq!(goes(None, 0, MAX_PACKAGE_BYTES), Native);
    assert_eq!(goes(None, 1, MAX_PACKAGE_BYTES), Summary(SummaryReason::PeerOutdated));
    assert_eq!((git_ceiling(None), git_ceiling(Some(&Intake::here(None)))), (MAX_PACKAGE_BYTES, MAX_WHOLE_BYTES));
}

#[test]
fn the_answer_of_the_offer_is_read_with_care() {
    let intake = Intake::here(Some(7));
    assert_eq!(Intake::of(&json!({"package": intake})), Some(intake));
    assert_eq!(Intake::of(&json!({"phase": "offered"})), None);
    for part_bytes in [0, PART_BYTES + 1] {
        assert_eq!(Intake::of(&json!({"package": {"part_bytes": part_bytes, "max_bytes": 1}})), None, "{part_bytes}");
    }
}
