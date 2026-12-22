//! O relógio do modo: olha as sessões, segue a pergunta que venceu e fecha a noite na hora.
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt;
use hangar_api::session::SessionRow;
use hangar_night::{Kind, Night, Reading};

use super::asks::{self, Ask, What};
use crate::groups::link_state::blocking;
use crate::list::hub::InternalSubscription;
use crate::routes::AppState;
use crate::state::monitor::wall_now;

const TICK: Duration = Duration::from_secs(5);
/// Desligado, só confere se o arquivo apareceu; quem liga pela rota acorda na hora.
const OFF_CHECK: Duration = Duration::from_secs(60);
const FIRST_LIST: Duration = Duration::from_secs(10);
/// Quanto a subida espera as sessões voltarem antes de seguir sem elas.
const RESTORATION_DEADLINE: Duration = Duration::from_secs(300);
/// A sessão que só pergunta sem recomendada pararia de trabalhar e gastaria a noite em conversa.
const MAX_DECIDES: u8 = 5;

/// Quantas vezes cada sessão já ouviu "decida você" nesta noite.
#[derive(Default)]
struct Decided { night: String, by: HashMap<String, u8> }

pub(crate) fn spawn(st: Arc<AppState>, restoration: crate::startup::Readiness) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let ready = async { st.startup.wait().await; restoration.wait().await; };
        if tokio::time::timeout(RESTORATION_DEADLINE, ready).await.is_err() {
            tracing::warn!(code = "night_restoration_timeout", "restauro das sessões sem fim; o modo noite segue sem ele");
        }
        let (mut list, mut decided) = (None, Decided::default());
        loop {
            let on = AssertUnwindSafe(round(&st, &mut list, &mut decided)).catch_unwind().await.unwrap_or_else(|_| {
                tracing::error!(code = "night_round_panicked", "modo noite: a rodada caiu; a próxima segue");
                true
            });
            if !on { list = None; }
            let _ = tokio::time::timeout(if on { TICK } else { OFF_CHECK }, st.night.wake.notified()).await;
        }
    })
}

/// Uma rodada; `false` com o modo desligado.
async fn round(st: &Arc<AppState>, list: &mut Option<InternalSubscription>, decided: &mut Decided) -> bool {
    let at = super::home(st);
    let night = match blocking(move || Ok(hangar_night::read(&at))).await {
        Ok(Reading::Off) => return false,
        Ok(Reading::On(night)) => night,
        Ok(Reading::Unreadable) | Err(_) => {
            if crate::warn_limit::allow(None, "night_state_unreadable") {
                tracing::warn!(code = "night_state_unreadable", "modo noite: estado ilegível; as travas seguem até o dono desligar");
            }
            return true;
        }
    };
    if wall_now() >= night.ends_at {
        if let Err(code) = super::finish::finish(st, &night).await && crate::warn_limit::allow(None, "night_finish_failed") {
            tracing::warn!(code = "night_finish_failed", why = %code, "modo noite: o relatório não fechou; tenta de novo");
        }
        return true;
    }
    let sub = list.get_or_insert_with(|| st.hub.subscribe_internal(&st.list, &st.devices, &st.diag));
    let Some(rows) = sub.wait_rows(FIRST_LIST).await else { return true };
    let rows = super::keyed(st, &rows).await;
    remember(st, &night, &rows).await;
    if decided.night != night.id { *decided = Decided { night: night.id.clone(), by: HashMap::new() }; }
    super::forget_gone(&mut super::lock(&st.night.asks), &rows.iter().map(|(key, _)| key.as_str()).collect());
    for (key, row) in rows.iter().filter(|(key, row)| super::mine(row) && !night.of(key).excluded) {
        follow(st, &night, key, row, decided).await;
    }
    true
}

/// Nome trocado, sessão nova e convidado novo entram no arquivo que os hooks leem.
async fn remember(st: &AppState, night: &Night, rows: &[(String, SessionRow)]) {
    if super::refreshed(night, rows).is_none() { return; }
    let _changing = st.night.changing.lock().await;
    let (at, rows) = (super::home(st), rows.to_vec());
    let written = blocking(move || match hangar_night::read(&at) {
        Reading::On(fresh) => super::refreshed(&fresh, &rows).map_or(Ok(()), |next| next.save(&at)),
        _ => Ok(()),
    }).await;
    if let Err(error) = written { tracing::warn!(code = "night_state_write_failed", %error, "modo noite: as sessões novas não foram gravadas"); }
}

async fn follow(st: &Arc<AppState>, night: &Night, key: &str, row: &SessionRow, decided: &mut Decided) {
    let Some((id, what)) = asks::open(row) else { super::lock(&st.night.asks).remove(key); return };
    let known = super::lock(&st.night.asks).get(key).filter(|ask| ask.id == id).cloned();
    let mut ask = match known {
        Some(ask) => ask,
        None => {
            let reply = if what == What::Letters { asks::last_reply(row).await.ok().flatten() } else { None };
            Ask { id, since: wall_now(), wait: 0.0, tries: 0, settled: false, recommended: asks::has_recommended(&what, reply.as_deref()), what }
        }
    };
    ask.wait = asks::wait_of(row, super::lock(&st.night.wrote).contains(&row.name));
    if ask.due(wall_now()) {
        let tired = !ask.recommended && decided.by.get(key).is_some_and(|n| *n >= MAX_DECIDES);
        let refused = if tired || matches!(ask.what, What::Owner(_)) { true } else {
            match asks::answer(st, night, key, row, &ask).await {
                Ok(()) => {
                    if !ask.recommended { *decided.by.entry(key.to_owned()).or_default() += 1; }
                    ask.settled = true;
                    false
                }
                Err(code) => {
                    st.diag.report(super::DIARY, &row.name, &code, "modo noite: a pergunta nao foi respondida");
                    ask.tries += 1;
                    asks::gave_up(&ask)
                }
            }
        };
        if refused {
            let what = if let What::Owner(what) = ask.what { what } else { "question" };
            let detail = asks::detail(row, &ask.what).await;
            asks::journal(st, night, key, &row.name, Kind::Open { what: what.to_owned(), detail, interaction: ask.id.clone() }).await;
            ask.settled = true;
        }
    }
    super::lock(&st.night.asks).insert(key.to_owned(), ask);
}

/// A sessão no meio do turno só leria a regra no pedido seguinte, que ninguém vai fazer.
pub(super) async fn tell(st: &AppState, busy: Vec<(String, bool)>) {
    for (name, can_merge) in busy {
        let text = format!("{}\n\nSiga o que já estava fazendo; se já terminou, não comece trabalho novo.", hangar_night::rule(can_merge));
        if let Err(code) = crate::auto_continue::send_text(st, &name, &text).await {
            st.diag.report(super::DIARY, &name, &code, "modo noite: a regra nao chegou a sessao que trabalhava");
        }
    }
}
