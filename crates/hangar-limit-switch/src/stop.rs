//! Por que a conversa Claude parou, lido no fim do transcript ou no rodapé do terminal.
use hangar_claude_engine::auth_error;
use hangar_claude_engine::protocol::UsageLimit;
use serde_json::Value;

/// A última mensagem da conversa principal no fim do transcript; as linhas de controle e as do subagente não contam.
pub fn last_main_line(tail:&str) -> Option<Value> {
    tail.lines().rev().filter_map(|line|serde_json::from_str::<Value>(line).ok()).find(is_main_line)
}

pub fn is_main_line(line:&Value) -> bool {
    matches!(line["type"].as_str(),Some("user" | "assistant")) && line["isSidechain"] != true
}

/// A última mensagem da conversa principal, se for um erro da API.
fn last_api_error(tail:&str) -> Option<Value> {
    let last = last_main_line(tail)?;
    (last["type"] == "assistant" && last["isApiErrorMessage"] == true).then_some(last)
}

/// A recusa no fim do transcript e a hora em que a linha foi gravada (segundos), quando ela diz.
fn transcript_auth_error(tail:&str) -> Option<(String,Option<f64>)> {
    let last = last_api_error(tail)?;
    Some((auth_error(last["error"].as_str(),None)?,line_at(&last)))
}

pub fn line_at(line:&Value) -> Option<f64> {
    line["timestamp"].as_str().and_then(|ts|chrono::DateTime::parse_from_rfc3339(ts).ok()).map(|ts|ts.timestamp_millis() as f64 / 1000.0)
}

#[cfg(test)]
fn transcript_limit(tail:&str,now:f64) -> Option<UsageLimit> { transcript_limit_at(tail,now).map(|(limit,_)|limit) }

/// A última mensagem da conversa principal no fim do transcript, se for o aviso de limite do plano ainda valendo.
/// `apiErrorParams` é do CLI de hoje; `quotaLimits` recusado, do antigo. O aperto temporário não traz nenhum.
/// Leva a hora em que a linha foi gravada (segundos), quando ela diz.
fn transcript_limit_at(tail:&str,now:f64) -> Option<(UsageLimit,Option<f64>)> {
    let last = last_api_error(tail)?;
    let params = &last["apiErrorParams"]["rate_limit_info"];
    let info = if last["apiError"] == "usage_limit_reached" && params.is_object() { params }
        else if last["apiError"].is_null() && last["error"] == "rate_limit" && last["quotaLimits"]["status"] == "rejected" { &last["quotaLimits"] }
        else { return None };
    let limit = UsageLimit::from_info(info);
    limit.resets_at.is_none_or(|reset|reset > now).then_some((limit,line_at(&last)))
}

/// O fim do arquivo basta: depois do aviso só vêm linhas de controle curtas.
const TAIL_BYTES:u64 = 64 * 1024;

pub fn file_limit(path:&std::path::Path,now:f64) -> Option<UsageLimit> { file_limit_at(path,now).map(|(limit,_)|limit) }

pub fn file_limit_at(path:&std::path::Path,now:f64) -> Option<(UsageLimit,Option<f64>)> {
    transcript_limit_at(&file_tail(path)?,now)
}

pub fn file_auth_error_at(path:&std::path::Path) -> Option<(String,Option<f64>)> { transcript_auth_error(&file_tail(path)?) }

pub fn file_tail(path:&std::path::Path) -> Option<String> {
    use std::io::{Read,Seek,SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES))).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    Some(String::from_utf8_lossy(&tail).into_owned())
}

/// O menu "What do you want to do?" do Claude Code ao bater o limite, no rodapé do pane.
pub fn limit_menu_open(screen:&str) -> bool {
    // Só o rodapé: o menu que subiu com a conversa já foi respondido.
    let tail:Vec<&str> = screen.trim_end().lines().rev().take(12).collect();
    tail.iter().any(|line|line.contains("What do you want to do?")) && tail.iter().any(|line|line.contains("Stop and wait for limit to reset"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FIVE_HOUR:&str = include_str!("../../hangar-server/tests/it/fixtures/usage_limit/claude_five_hour_sdk.jsonl");
    const SEVEN_DAY:&str = include_str!("../../hangar-server/tests/it/fixtures/usage_limit/claude_seven_day_tui.jsonl");
    const OLD_CLI:&str = include_str!("../../hangar-server/tests/it/fixtures/usage_limit/claude_old_cli.jsonl");

    #[test]
    fn the_limit_line_at_the_end_of_the_transcript_gives_window_and_reset() {
        assert_eq!(transcript_limit(FIVE_HOUR,1791570000.0),Some(UsageLimit { window:"five_hour".into(),resets_at:Some(1791577800.0) }));
        assert_eq!(transcript_limit(SEVEN_DAY,1791900000.0),Some(UsageLimit { window:"seven_day".into(),resets_at:Some(1791928800.0) }));
        assert_eq!(transcript_limit(OLD_CLI,1789560000.0),Some(UsageLimit { window:"five_hour".into(),resets_at:Some(1789566600.0) }));
        // O limite semanal do CLI de 10/2026, entre `api-request` e `turn_duration`.
        let weekly = include_str!("../../hangar-server/tests/it/fixtures/usage_limit/claude_weekly_limit_tui_2026_10.jsonl");
        assert_eq!(transcript_limit(weekly,1792249428.0),Some(UsageLimit { window:"seven_day".into(),resets_at:Some(1792270800.0) }));
    }

    #[test]
    fn bookkeeping_lines_after_the_limit_do_not_hide_it() {
        let tail = format!("{FIVE_HOUR}{}\n{}\n{}\n",
            json!({"type":"last-prompt","lastPrompt":"x","sessionId":"s"}),
            json!({"type":"assistant","isSidechain":true,"message":{"content":[]}}),
            json!({"type":"queue-operation","operation":"enqueue"}));
        assert!(transcript_limit(&tail,1791570000.0).is_some());
    }

    #[test]
    fn a_login_refusal_is_told_apart_from_a_limit_and_from_a_later_message() {
        let refused = json!({"type":"assistant","isSidechain":false,"isApiErrorMessage":true,"error":"authentication_failed",
            "message":{"content":[{"type":"text","text":"Failed to authenticate: OAuth session expired and could not be refreshed"}]}}).to_string();
        assert_eq!(transcript_auth_error(&refused),Some(("authentication_failed".to_owned(),None)));
        assert_eq!(transcript_limit(&refused,1791570000.0),None);
        assert_eq!(transcript_auth_error(FIVE_HOUR),None,"limite não é recusa de login");
        let later = format!("{refused}\n{}\n",json!({"type":"user","isSidechain":false,"message":{"content":"segue"}}));
        assert_eq!(transcript_auth_error(&later),None,"a conversa seguiu depois do erro");
        assert_eq!(auth_error(None,Some(401)).as_deref(),Some("api_401"));
        assert_eq!(auth_error(Some("rate_limit"),Some(429)),None);
    }

    #[test]
    fn a_passed_reset_or_a_later_message_is_not_the_current_limit() {
        assert_eq!(transcript_limit(FIVE_HOUR,1791577801.0),None,"o reset já passou");
        let later = format!("{FIVE_HOUR}{}\n",json!({"type":"user","isSidechain":false,"message":{"content":"segue"}}));
        assert_eq!(transcript_limit(&later,1791570000.0),None,"a conversa seguiu depois do aviso");
        let throttle = json!({"type":"assistant","isSidechain":false,"isApiErrorMessage":true,"error":"rate_limit",
            "message":{"content":[{"type":"text","text":"API Error: rate limited"}]}}).to_string();
        assert_eq!(transcript_limit(&throttle,1791570000.0),None,"aperto temporário não é a cota");
        let mut other:Value = serde_json::from_str(FIVE_HOUR.trim()).unwrap();
        other["apiError"] = json!("overloaded");
        assert_eq!(transcript_limit(&other.to_string(),1791570000.0),None,"a reserva da cota recusada é só do CLI sem apiError");
        assert_eq!(transcript_limit("{\"type\":\"assistant\",\"isSidechain\":false,tor",1791570000.0),None);
    }
}
