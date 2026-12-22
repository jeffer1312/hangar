//! A regra do modo noite no contexto do prompt. No Claude vai uma vez por conversa e de novo depois de compactar, como a
//! lista de sessões; nos outros, em todo prompt.
use std::collections::BTreeMap;

use crate::{Context, input, sessions};

const ENDED: &str = "[hangar] O modo noite acabou: volte a perguntar ao dono o que for dele.";

pub(crate) fn text(stdin: &[u8], context: &Context) -> Option<String> {
    sessions::person_prompt(stdin)?;
    let lines: BTreeMap<String, String> = rule(context, input::now()).map(|rule| ("night".to_owned(), rule)).into_iter().collect();
    sessions::unsent(stdin, context, crate::NIGHT_SENT, &lines, |lines| lines.values().cloned().collect(),
        |_, now| now.values().next().cloned().unwrap_or_else(|| ENDED.to_owned()))
}

/// A regra desta sessão, quando o modo vale para ela agora.
pub fn rule(context: &Context, now: f64) -> Option<String> {
    let hangar_night::Reading::On(night) = hangar_night::read(context.home.as_ref()?) else { return None };
    let key = context.var("CP_SESSION_KEY").or_else(|| context.var("HANGAR_CANO_KEY"));
    hangar_night::member(&night, key, context.var("CP_SESSION_NAME"), now).map(|(_, member)| hangar_night::rule(member.can_merge))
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
        assert_eq!(rule(&context, 5.0), None);
        let member = Member { name: "a".into(), excluded: false, can_merge: true };
        Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 10.0, notify: false, sessions: BTreeMap::from([("k1".to_owned(), member)]) }
            .save(home.path()).unwrap();
        assert_eq!(rule(&context, 5.0), Some(hangar_night::rule(true)));
        assert_eq!(rule(&context, 10.0), None);
        context.vars.insert("CP_SESSION_KEY".into(), "k2".into());
        assert_eq!(rule(&context, 5.0), Some(hangar_night::rule(false)));
    }
}
