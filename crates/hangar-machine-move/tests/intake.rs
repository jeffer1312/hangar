use hangar_machine_move::git::MAX_PACKAGE_BYTES;
use hangar_machine_move::intake::{files_room, fitted, git_ceiling, git_excess, git_refusal, Intake, MAX_WHOLE_BYTES, PART_BYTES};
use hangar_machine_move::mode::{ConversationMode::{self, Native, Summary}, SummaryReason};
use serde_json::json;

const MIB: u64 = 1024 * 1024;

fn goes(intake: Option<&Intake>, git: u64, conversation: u64) -> ConversationMode { fitted(Native, intake, git, conversation, 0) }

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
    assert_eq!(fitted(other, Some(&roomy), 1, 1, 0), other, "o que o agente não leva inteiro segue no resumo");
}

#[test]
fn local_changes_that_do_not_fit_are_refused_before_the_session_stops() {
    let code = |intake: Option<&Intake>, git| git_refusal(intake, git, 0).map(|(code, _)| code);
    assert_eq!(code(Some(&Intake::here(Some(1024 * MIB))), 2048 * MIB), Some("machine_move_no_space"));
    assert_eq!(code(Some(&Intake::here(None)), MAX_WHOLE_BYTES + 1), Some("machine_move_package_too_big"));
    assert_eq!(code(Some(&Intake::here(Some(1024 * MIB))), 10 * MIB), None);
    assert_eq!(code(None, MAX_PACKAGE_BYTES), None);
}

#[test]
fn chosen_files_need_a_machine_that_takes_them_and_room_for_them() {
    let code = |intake: Option<&Intake>, files| git_refusal(intake, MIB, files).map(|(code, _)| code);
    let roomy = Intake::here(Some(1024 * MIB));
    let before = Intake { files: false, ..roomy.clone() };
    assert_eq!((code(None, 1), code(Some(&before), 1)), (Some("machine_move_files_outdated"), Some("machine_move_files_outdated")));
    assert_eq!((code(Some(&roomy), 10 * MIB), code(Some(&roomy), 2048 * MIB)), (None, Some("machine_move_no_space")));
    assert_eq!((files_room(None, 0, 0), files_room(Some(&before), 0, 0)), (None, None));
    let room = files_room(Some(&roomy), MIB, 100 * MIB).unwrap();
    assert_eq!((code(Some(&roomy), room), fitted(Native, Some(&roomy), MIB, 100 * MIB, room)), (None, Native), "o que a prévia diz que cabe não é recusado depois");
    assert_eq!(fitted(Native, Some(&roomy), MIB, 100 * MIB, room + MIB), Summary(SummaryReason::NoSpace), "a conversa e os arquivos dividem o espaço de lá");
    assert_eq!(files_room(Some(&Intake::here(Some(MIB))), MIB, 0), Some(0));
    assert_eq!(files_room(Some(&Intake::here(None)), MIB, 0), Some(MAX_WHOLE_BYTES - MIB));
}

#[test]
fn the_excess_says_how_much_of_the_new_files_must_stay() {
    let roomy = Intake::here(None);
    assert_eq!(git_excess(Some(&roomy), MAX_WHOLE_BYTES + 10, 0), Some(10));
    assert_eq!(git_excess(None, MAX_PACKAGE_BYTES + 7, 0), Some(7), "a versão que só recebe o pacote cru");
    let tight = Intake::here(Some(4_000));
    assert_eq!((git_excess(Some(&tight), 1_500, 0), git_excess(Some(&tight), 900, 0)), (Some(500), Some(0)));
    assert_eq!(git_excess(Some(&tight), 1_500, 1_000), Some(1_000), "a conversa divide o disco de lá com o git");
    assert_eq!(git_excess(Some(&tight), 0, 3_000), None, "a conversa sozinha não cabe");
    for (git, conversation) in [(1_000, 0), (500, 1_000)] {
        assert_eq!((git_excess(Some(&tight), git, conversation), goes(Some(&tight), git, conversation)), (Some(0), Native));
    }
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
