//! A regra do modo noite no contexto do prompt. No Claude vai uma vez por conversa e de novo depois de compactar, como a
//! lista de sessões; nos outros, em todo prompt.
use std::collections::BTreeMap;

use hangar_night::{ENDED, Reading};

use crate::{Context, input, sessions};

pub(crate) fn text(stdin: &[u8], context: &Context) -> Option<String> {
    sessions::person_prompt(stdin)?;
    if hangar_night::read(context.home.as_ref()?) == Reading::Unreadable { return None; }
    let said = notice(context, input::now());
    let ended = said.as_deref() == Some(ENDED);
    let lines: BTreeMap<String, String> = said.filter(|_| !ended).map(|rule| ("night".to_owned(), rule)).into_iter().collect();
    sessions::unsent(stdin, context, crate::NIGHT_SENT, &lines, |lines| lines.values().cloned().collect(),
        |_, now| now.values().next().cloned().unwrap_or_else(|| ENDED.to_owned())).or_else(|| ended.then(|| ENDED.to_owned()))
}

/// A regra desta sessão, quando o modo vale para ela agora, ou o fim dele.
pub fn notice(context: &Context, now: f64) -> Option<String> {
    hangar_night::notice(context.home.as_ref()?, context.session_key(), context.var("CP_SESSION_NAME"), now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_night::{Member, Night};

    #[test]
    fn the_rule_reaches_who_is_in_the_mode_and_only_until_its_hour() {
        let home = tempfile::tempdir().unwrap();
        let mut context = Context { home: Some(home.path().to_owned()), ..Context::default() };
        context.vars.insert("CP_SESSION_KEY".into(), "k1".into());
        assert_eq!(notice(&context, 5.0), None);
        let member = Member { name: "a".into(), can_merge: true, ..Default::default() };
        Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 10.0, notify: false, merge_all: false, sessions: BTreeMap::from([("k1".to_owned(), member)]) }
            .save(home.path()).unwrap();
        assert_eq!(notice(&context, 5.0), Some(hangar_night::rule(true)));
        assert_eq!((notice(&context, 10.0).as_deref(), notice(&context, 10.0)), (Some(ENDED), None));
        context.vars.insert("CP_SESSION_KEY".into(), "k2".into());
        assert_eq!(notice(&context, 5.0), Some(hangar_night::rule(false)));
    }

    #[test]
    fn an_unreadable_state_says_nothing_and_only_the_real_end_is_told() {
        let home = tempfile::tempdir().unwrap();
        let mut context = Context { home: Some(home.path().to_owned()), ..Context::default() };
        for (key, value) in [("CP_SESSION_KEY", "k1"), ("CP_PROVIDER", "claude")] { context.vars.insert(key.into(), value.into()); }
        let prompt = br#"{"hook_event_name": "UserPromptSubmit", "session_id": "s1", "prompt": "siga"}"#;
        let night = Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 1e12, notify: false, merge_all: false, sessions: BTreeMap::new() };
        night.save(home.path()).unwrap();
        assert_eq!(text(prompt, &context), Some(hangar_night::rule(false)));
        std::fs::write(home.path().join(".hangar/night/state.json"), "{").unwrap();
        assert_eq!(text(prompt, &context), None);
        night.save(home.path()).unwrap();
        assert_eq!(text(prompt, &context), None, "a marca ficou: a regra não vai de novo");
        Night::clear(home.path()).unwrap();
        assert_eq!(text(prompt, &context), Some(ENDED.to_owned()));
        assert_eq!(text(prompt, &context), None);
        context.vars.insert("CP_PROVIDER".into(), "codex".into());
        night.save(home.path()).unwrap();
        assert_eq!((text(prompt, &context), text(prompt, &context)), (Some(hangar_night::rule(false)), Some(hangar_night::rule(false))));
        Night::clear(home.path()).unwrap();
        assert_eq!((text(prompt, &context).as_deref(), text(prompt, &context)), (Some(ENDED), None));
    }
}
