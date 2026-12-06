use std::path::Path;

use hangar_machine_move::manifest::Provider;
use hangar_machine_move::mode::{mode, ConversationMode, SummaryReason};

const HERE: &str = "/home/a/repo";
const OTHER: &str = "/home/b/.hangar/worktrees/repo/feat";

#[test]
fn claude_and_codex_always_go_native() {
    for provider in [Provider::Claude, Provider::Codex] {
        assert_eq!(mode(provider, Path::new(HERE), Path::new(OTHER)), ConversationMode::Native);
        assert_eq!(mode(provider, Path::new(HERE), Path::new(HERE)), ConversationMode::Native);
    }
}

#[test]
fn pi_omp_and_kimi_go_native_only_on_the_same_absolute_path() {
    for provider in [Provider::Pi, Provider::Omp, Provider::Kimi] {
        assert_eq!(mode(provider, Path::new(HERE), Path::new("/home/a/repo/")), ConversationMode::Native, "{provider:?}");
        assert_eq!(mode(provider, Path::new(HERE), Path::new(OTHER)), ConversationMode::Summary(SummaryReason::OtherPath), "{provider:?}");
    }
}

#[test]
fn antigravity_goes_by_summary() {
    assert_eq!(mode(Provider::Antigravity, Path::new(HERE), Path::new(HERE)), ConversationMode::Summary(SummaryReason::UnprovenFormat));
}
