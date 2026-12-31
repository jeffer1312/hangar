//! O que a janela decide sem desenhar: quem vai junto, os arquivos fora do git, o peso e o andamento de cada sessão. A
//! mesma regra do celular (`packages/core/src/machineMovePlan.ts`).
use super::*;
use std::collections::BTreeSet;

/// Acima disto, a pessoa marca: um item enorme não vai sem ela ver.
const STARTS_UP_TO: u64 = 100 * 1024 * 1024;

/// As outras do grupo que estão na mesma máquina e podem ir: a linha do orquestrador e a que já está de mudança ficam.
pub(super) fn companions<'a>(name: &str, rows: &'a [SessionInfo]) -> Vec<&'a SessionInfo> {
    let Some(gid) = rows.iter().find(|row| row.name == name).and_then(|row| row.pair_gid.as_ref()) else { return Vec::new() };
    rows.iter().filter(|row| row.name != name && row.pair_gid.as_ref() == Some(gid) && !row.orq() && !row.handoff.as_ref().is_some_and(moving)).collect()
}

/// Um item fora do git na tela: `session` é a primeira da pasta. `fresh`: novo e sem commit, que vai se ninguém desmarcar.
/// `shown`: a outra máquina o recebe; `sendable`: e dá para mandar.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chip { pub key: String, pub folder: String, pub session: String, pub item: Ignored, pub deletes: bool, pub fresh: bool, pub shown: bool, pub sendable: bool }

impl Chip {
    fn starts_picked(&self) -> bool { self.item.hint.is_none() && (self.fresh || self.item.bytes <= STARTS_UP_TO) }
}

/// A partir disto o arquivo novo pesa na ida e aparece antes dos outros.
const HEAVY: u64 = 1024 * 1024;

/// Os itens de cada pasta uma vez só: as sessões que a dividem levam os mesmos.
pub(super) fn chips<'a>(riders: impl IntoIterator<Item = (&'a str, &'a Preview)>) -> Vec<Chip> {
    let mut folders = BTreeSet::new();
    let mut out = Vec::new();
    for (name, preview) in riders {
        let folder = preview.folder.as_deref().unwrap_or(name);
        if !folders.insert(folder.to_owned()) { continue; }
        let chip = |item: &Ignored, fresh: bool| {
            let shown = fresh || preview.files_room.is_some();
            Chip { key: format!("{folder}\n{}", item.path), folder: folder.to_owned(), session: name.to_owned(), item: item.clone(), deletes: preview.deletes, fresh, shown, sendable: shown && !item.blocked && item.hint.as_deref() != Some("stays") }
        };
        out.extend(preview.fresh.iter().map(|item| chip(item, true)));
        out.extend(preview.ignored.iter().flatten().map(|item| chip(item, false)));
    }
    out.sort_by_key(|chip| match chip.fresh { true if chip.item.bytes >= HEAVY => 0, false => 1, true => 2 });
    out
}

/// O que a pessoa mexeu nos arquivos; o resto segue o começo de cada um.
#[derive(Clone, Debug, Default)]
pub(super) struct Picks(HashMap<String, bool>);

impl Picks {
    pub(super) fn has(&self, chip: &Chip) -> bool { chip.sendable && self.0.get(&chip.key).copied().unwrap_or_else(|| chip.starts_picked()) }
    pub(super) fn toggle(&mut self, chip: &Chip) -> bool {
        let on = !self.has(chip);
        self.0.insert(chip.key.clone(), on);
        on
    }
}

/// Quanto do pacote fica aqui com os arquivos novos desmarcados da pasta de `rider`.
pub(super) fn left_bytes(rider: (&str, &Preview), chips: &[Chip], picks: &Picks) -> u64 {
    let folder = rider.1.folder.as_deref().unwrap_or(rider.0);
    chips.iter().filter(|chip| chip.fresh && chip.folder == folder && !picks.has(chip)).map(|chip| chip.item.packed.unwrap_or(chip.item.bytes)).sum()
}

/// O corpo do `POST /move`. Campo vazio não vai: o servidor de antes recusa o que não conhece. O que vai e o que fica são ditos em
/// todas as sessões da pasta: a cópia de lá é uma só, e a primeira que chegar leva os arquivos.
pub(super) fn body(machine: &str, riders: &[(&str, &Preview)], chips: &[Chip], picks: &Picks) -> Value {
    let filled = |mut body: Value, (session, preview): (&str, &Preview)| {
        let folder = preview.folder.as_deref().unwrap_or(session);
        let paths = |keep: &dyn Fn(&&Chip) -> bool| chips.iter().filter(keep).map(|chip| chip.item.path.clone()).collect::<Vec<_>>();
        let files = paths(&|chip| !chip.fresh && chip.folder == folder && picks.has(chip));
        let leave = paths(&|chip| chip.fresh && chip.folder == folder && !picks.has(chip));
        if !files.is_empty() { body["files"] = json!(files); }
        if !leave.is_empty() { body["leave"] = json!(leave); }
        body
    };
    let Some((own, others)) = riders.split_first() else { return json!({"machine": machine}) };
    let mut body = filled(json!({"machine": machine}), *own);
    let also: Vec<Value> = others.iter().map(|rider| filled(json!({"name": rider.0}), *rider)).collect();
    if !also.is_empty() { body["also"] = json!(also); }
    body
}

/// Os escolhidos de alguma sessão passam do que cabe lá.
pub(super) fn over_room<'a>(riders: impl IntoIterator<Item = (&'a str, &'a Preview)>, picked: &[&Chip]) -> bool {
    riders.into_iter().any(|(name, preview)| {
        let folder = preview.folder.as_deref().unwrap_or(name);
        preview.files_room.is_some_and(|room| picked.iter().filter(|chip| !chip.fresh && chip.folder == folder).map(|chip| chip.item.bytes).sum::<u64>() > room)
    })
}

/// O arquivo novo desmarcado segura a pasta daqui.
pub(super) fn stays(folder: &str, chips: &[Chip], picks: &Picks) -> bool { chips.iter().any(|chip| chip.fresh && chip.folder == folder && !picks.has(chip)) }

/// O que some daqui com a pasta e não foi marcado; o que se refaz não entra.
pub(super) fn lost(chips: &[Chip], picks: &Picks) -> Vec<String> {
    chips.iter().filter(|chip| chip.deletes && !stays(&chip.folder, chips, picks) && chip.item.hint.as_deref() != Some("rebuilt") && !picks.has(chip)).map(|chip| chip.item.path.clone()).collect()
}

/// O tamanho como a janela o mostra: sem casa decimal que não ajuda ("287 MB", "1,8 MB").
pub(crate) fn short_size(bytes: u64) -> String {
    let (value, unit) = match bytes {
        b if b >= 1 << 30 => (b as f64 / (1u64 << 30) as f64, "GB"),
        b if b >= 1 << 20 => (b as f64 / (1 << 20) as f64, "MB"),
        b if b >= 1 << 10 => (b as f64 / 1024., "KB"),
        b => return format!("{b} B"),
    };
    let text = if value < 10. && unit != "KB" { format!("{value:.1}").replace('.', &tr("decimal")) } else { format!("{value:.0}") };
    format!("{text} {unit}")
}

fn counted(n: u64, one: &str, many: &str) -> Option<String> {
    match n { 0 => None, 1 => Some(tr_shared(one, &[])), n => Some(tr_shared(many, &[("n", &n.to_string())])) }
}

/// "3 commits · 7 arquivos alterados"; o que é zero não aparece.
pub(super) fn git_text(p: &Preview) -> String {
    [counted(p.local_commits, "machine_move_git_commits_one", "machine_move_git_commits"),
        counted(p.changed + p.untracked, "machine_move_git_files_one", "machine_move_git_files")].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Como as conversas vão: inteiras ou, nas que não cabem, o resumo com o motivo.
pub(super) fn weight_text(riders: &[(&str, &Preview)]) -> String {
    let short: Vec<_> = riders.iter().filter(|(_, preview)| preview.summarized()).collect();
    let Some((_, first)) = short.first() else { return tr_shared(if riders.len() > 1 { "machine_move_weight_whole" } else { "machine_move_weight_whole_one" }, &[]) };
    let names = short.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
    match first.summary_reason() {
        Some(reason) => tr_shared("machine_move_weight_summary", &[("names", &names), ("reason", &reason)]),
        None => tr_shared("machine_move_weight_summary_plain", &[("names", &names)]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepKind { Queued, Turn, Preparing, Sending, Opening, Returning, Silent, Done, Failed, Stopped }

/// Onde uma sessão está na ida. `part`: de 0 a 1, para a barra e a esfera. `seen`: a linha dela já mostrou a mudança.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step { pub kind: StepKind, pub part: f32, pub bytes: Option<u64>, pub reason: Option<String>, pub seen: bool }

impl Step {
    pub(crate) fn waiting() -> Self { Self { kind: StepKind::Queued, part: 0., bytes: None, reason: None, seen: false } }

    pub(crate) fn at(kind: StepKind, part: f32, bytes: Option<u64>) -> Self { Self { kind, part, bytes, reason: None, seen: true } }

    pub(super) fn failed(reason: Option<String>) -> Self { Self { reason, ..Self::at(StepKind::Failed, 0., None) } }

    pub(crate) fn settled(&self) -> bool { matches!(self.kind, StepKind::Done | StepKind::Failed | StepKind::Stopped) }

    /// O próximo passo pela linha daqui e pela de lá. A linha que sai daqui depois de abrir lá é o fim.
    pub(super) fn next(&self, here: Option<&SessionInfo>, there: bool, id: Option<&str>) -> Self {
        if self.settled() { return self.clone(); }
        let Some(h) = here.and_then(|row| row.handoff.as_ref()).filter(|h| h.machine.is_some() && h.move_id.as_deref() == id) else {
            return match here {
                None if there || matches!(self.kind, StepKind::Opening | StepKind::Silent) => Self { kind: StepKind::Done, part: 1., ..self.clone() },
                // Sem a mudança na linha: cancelada ou desfeita. Antes de ela aparecer, a lista é que ainda não chegou.
                Some(_) if self.seen => Self { kind: StepKind::Stopped, part: 0., ..self.clone() },
                _ => self.clone(),
            };
        };
        if failed(h) { return Self::failed(h.code.as_deref().filter(|code| !code.is_empty()).map(code_text)); }
        if h.uncertain { return Self::at(StepKind::Silent, 0.94, None); }
        match h.move_phase.as_deref() {
            Some("parked" | "packed") => Self::at(StepKind::Preparing, 0.05, None),
            Some("restoring") => Self::at(StepKind::Returning, 0., None),
            Some("sent") => {
                let total = h.package_bytes.unwrap_or(0);
                let sent = h.sent_bytes.unwrap_or(0).min(total);
                let part = if total == 0 { 0.08 } else { 0.08 + 0.8 * (sent as f64 / total as f64) as f32 };
                Self::at(StepKind::Sending, part, Some(if sent > 0 { sent } else { total }).filter(|bytes| *bytes > 0))
            }
            Some("opening") => Self::at(StepKind::Opening, 0.94, None),
            Some("closing_source") => Self::at(StepKind::Opening, 0.98, None),
            Some("complete") => Self::at(StepKind::Done, 1., None),
            _ => Self::at(if here.is_some_and(|row| row.state == "working") { StepKind::Turn } else { StepKind::Queued }, 0., None),
        }
    }

    pub(crate) fn text(&self, machine: &str) -> String {
        let there = [("machine", machine)];
        match self.kind {
            StepKind::Queued => tr_shared("machine_move_step_queued", &[]),
            StepKind::Turn => tr_shared("machine_move_step_turn", &[]),
            StepKind::Preparing => tr_shared("machine_move_step_preparing", &[]),
            StepKind::Sending => match self.bytes {
                Some(bytes) => tr_shared("machine_move_step_sending", &[("size", &short_size(bytes))]),
                None => tr_shared("machine_move_step_preparing", &[]),
            },
            StepKind::Opening => tr_shared("machine_move_step_opening", &there),
            StepKind::Returning => tr_shared("machine_move_restoring", &[]),
            StepKind::Silent => tr_shared("machine_move_step_silent", &there),
            StepKind::Done => tr_shared("machine_move_step_done", &there),
            StepKind::Stopped => tr_shared("machine_move_step_stopped", &[]),
            StepKind::Failed => match &self.reason {
                Some(reason) => tr_shared("machine_move_step_failed", &[("reason", reason)]),
                None => tr_shared("machine_move_step_stopped", &[]),
            },
        }
    }
}

/// Como a ida acabou: todas foram, algumas ou nenhuma.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End { All, Some, None }

/// `None`: alguma ainda anda.
pub(super) fn end<'a>(steps: impl IntoIterator<Item = &'a Step>) -> Option<End> {
    let (mut gone, mut total) = (0, 0);
    for step in steps {
        if !step.settled() { return None; }
        total += 1;
        gone += usize::from(step.kind == StepKind::Done);
    }
    Some(match gone { 0 => End::None, gone if gone < total => End::Some, _ => End::All })
}

/// O título e a frase da ida, e o fim quando todas acabaram.
pub(crate) fn headline(steps: &[Step], machine: &str) -> (String, String, Option<End>) {
    let total = steps.len();
    let there = [("machine", machine)];
    let Some(end) = end(steps) else {
        let sub = if total > 1 { "machine_move_taking_sub" } else { "machine_move_taking_sub_one" };
        return (tr_shared("machine_move_taking", &there), tr_shared(sub, &[]), None);
    };
    let gone = steps.iter().filter(|step| step.kind == StepKind::Done).count();
    let (n, of) = (gone.to_string(), total.to_string());
    let (title, sub) = match end {
        End::None => (tr_shared("machine_move_end_none", &[]), tr_shared(if total > 1 { "machine_move_end_none_sub" } else { "machine_move_end_none_sub_one" }, &[])),
        End::Some => (tr_shared("machine_move_end_some", &[("n", &n), ("total", &of), ("machine", machine)]), tr_shared("machine_move_end_some_sub", &[])),
        End::All if gone == 1 => (tr_shared("machine_move_end_one", &there), tr_shared("machine_move_end_one_sub", &[])),
        End::All => (tr_shared("machine_move_end_group", &there), tr_shared("machine_move_end_group_sub", &[("n", &n)])),
    };
    (title, sub, Some(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const MB: u64 = 1024 * 1024;

    fn row(value: Value) -> SessionInfo { serde_json::from_value(value).unwrap() }

    fn shared(folder: &str) -> Preview {
        serde_json::from_value(json!({"ok": true, "folder": folder, "deletes": true, "files_room": 10 * MB, "bytes": 1000, "conversation": {"mode": "native", "bytes": 5000},
            "ignored": [{"path": "planos/", "bytes": 2000}, {"path": ".env", "bytes": 10, "keep": true, "hint": "secret"},
                {"path": "node_modules/", "bytes": 400 * MB, "hint": "rebuilt"}, {"path": "videos/", "bytes": 900 * MB}]})).unwrap()
    }

    #[test]
    fn the_group_brings_the_others_of_this_machine_that_can_still_go() {
        let going = json!({"state": "running", "provider": "claude", "account": "", "machine": "casa", "move_phase": "sent"});
        let rows = [json!({"name": "a", "pair_gid": "g"}), json!({"name": "b", "pair_gid": "g"}), json!({"name": "c", "pair_gid": "outro"}),
            json!({"name": "orq", "pair_gid": "g", "provider": "orq"}), json!({"name": "d", "pair_gid": "g", "handoff": going})].map(|mut value| {
                for (key, fallback) in [("provider", "claude"), ("state", "idle")] { if value[key].is_null() { value[key] = json!(fallback); } }
                row(value)
            });
        assert_eq!(companions("a", &rows).iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["b"]);
        assert!(companions("sumiu", &rows).is_empty());
    }

    #[test]
    fn each_folder_shows_its_files_once_and_only_the_harmless_ones_start_picked() {
        let (a, c) = (shared("/r/a"), shared("/r/c"));
        let riders = [("a", &a), ("b", &a), ("c", &c)];
        let chips = chips(riders);
        assert_eq!(chips.len(), 8, "a pasta dividida entra uma vez");
        let mut picks = Picks::default();
        let picked = |picks: &Picks| chips.iter().filter(|chip| picks.has(chip)).cloned().collect::<Vec<_>>();
        let first = picked(&picks);
        let refs: Vec<&Chip> = first.iter().collect();
        assert_eq!(body("casa", &riders, &chips, &picks), json!({"machine": "casa", "files": ["planos/"], "also": [{"name": "b", "files": ["planos/"]}, {"name": "c", "files": ["planos/"]}]}));
        assert_eq!(body("casa", &riders[..1], &[], &picks), json!({"machine": "casa"}), "o servidor de antes recusa campo que não conhece");
        assert_eq!(lost(&chips, &picks), [".env", "videos/", ".env", "videos/"]);
        assert!(!over_room(riders, &refs));
        assert!(picks.toggle(&chips[3]));
        let now = picked(&picks);
        assert!(over_room(riders, &now.iter().collect::<Vec<_>>()));
    }

    /// O vídeo novo vai se ninguém desmarcar; desmarcado, fica dito em todas as sessões da pasta, e a pasta daqui fica.
    #[test]
    fn a_new_file_left_behind_keeps_the_folder_and_is_told_for_every_session_of_it() {
        let a: Preview = serde_json::from_value(json!({"ok": true, "folder": "/r/a", "deletes": true, "bytes": 90 * MB, "ignored": [{"path": ".env", "bytes": 10, "hint": "secret"}],
            "fresh": [{"path": "videos/", "bytes": 80 * MB}, {"path": "nota.txt", "bytes": 5}]})).unwrap();
        let riders = [("a", &a), ("b", &a)];
        let chips = chips(riders);
        assert_eq!(chips.iter().map(|chip| chip.item.path.as_str()).collect::<Vec<_>>(), ["videos/", ".env", "nota.txt"]);
        let mut picks = Picks::default();
        assert!(!picks.has(&chips[1]), "a outra máquina não recebe o que o git ignora");
        assert_eq!((lost(&chips, &picks), left_bytes(riders[0], &chips, &picks)), (vec![".env".to_owned()], 0));
        assert!(!picks.toggle(&chips[0]));
        assert_eq!(body("casa", &riders, &chips, &picks), json!({"machine": "casa", "leave": ["videos/"], "also": [{"name": "b", "leave": ["videos/"]}]}));
        assert_eq!((lost(&chips, &picks), left_bytes(riders[1], &chips, &picks)), (Vec::new(), 80 * MB));
    }

    /// O texto que comprime não abre o espaço do tamanho dele, o que não se copia não se marca nem o que já ficou aqui.
    #[test]
    fn what_is_left_behind_counts_as_it_weighs_in_the_package() {
        let a: Preview = serde_json::from_value(json!({"ok": true, "folder": "/r/a", "files_room": 10, "ignored": [{"path": "pgdata/", "blocked": true}],
            "fresh": [{"path": "tabela.csv", "bytes": 1000, "packed": 100, "hint": "stays"}, {"path": "a.txt", "bytes": 5}]})).unwrap();
        let chips = chips([("a", &a)]);
        let (picks, of) = (Picks::default(), |path: &str| chips.iter().find(|chip| chip.item.path == path).unwrap());
        assert_eq!(left_bytes(("a", &a), &chips, &picks), 100);
        assert_eq!(["pgdata/", "tabela.csv", "a.txt"].map(|path| (of(path).shown, of(path).sendable, picks.has(of(path)))), [(true, false, false), (true, false, false), (true, true, true)]);
    }

    fn going(phase: &str, extra: Value) -> SessionInfo {
        let mut handoff = json!({"state": "running", "provider": "claude", "account": "", "machine": "casa", "move_id": "m1", "move_phase": phase});
        if let (Some(base), Some(more)) = (handoff.as_object_mut(), extra.as_object()) { base.extend(more.clone()); }
        row(json!({"name": "a", "state": "working", "provider": "claude", "handoff": handoff}))
    }

    fn still() -> SessionInfo { row(json!({"name": "a", "state": "idle", "provider": "claude"})) }

    fn run(steps: &[(Option<SessionInfo>, bool)]) -> Step {
        steps.iter().fold(Step::waiting(), |step, (here, there)| step.next(here.as_ref(), *there, Some("m1")))
    }

    #[test]
    fn a_session_follows_the_phases_and_ends_when_it_leaves_this_machine() {
        assert_eq!(run(&[(Some(still()), false)]).kind, StepKind::Queued, "a lista ainda não trouxe a mudança");
        assert_eq!(run(&[(Some(going("waiting_idle", json!({}))), false)]).kind, StepKind::Turn);
        let half = run(&[(Some(going("sent", json!({"package_bytes": 100, "sent_bytes": 50}))), false)]);
        assert_eq!((half.kind, half.bytes), (StepKind::Sending, Some(50)));
        assert_eq!(run(&[(Some(going("opening", json!({}))), false), (None, true)]).kind, StepKind::Done);
        assert_eq!(run(&[(Some(going("sent", json!({}))), false), (None, false)]).kind, StepKind::Sending, "a lista que falhou não termina a ida");
        assert_eq!(run(&[(Some(going("waiting_idle", json!({}))), false), (Some(still()), false)]).kind, StepKind::Stopped);
        assert_eq!(run(&[(Some(going("failed", json!({"code": "machine_move_no_space"}))), false)]).kind, StepKind::Failed);
        assert_eq!(run(&[(Some(going("failed", json!({"move_id": "m0"}))), false)]).kind, StepKind::Queued, "a falha de antes não conta");
    }

    #[test]
    fn the_end_says_if_all_some_or_none_went() {
        let (done, failed) = (Step::at(StepKind::Done, 1., None), Step::failed(None));
        let end = |steps: &[Step]| headline(steps, "Casa").2;
        assert_eq!(end(&[done.clone(), Step::waiting()]), None);
        assert_eq!((end(&[done.clone(), done.clone()]), end(&[done, failed.clone()]), end(&[failed])), (Some(End::All), Some(End::Some), Some(End::None)));
    }

    #[test]
    fn sizes_drop_the_decimal_that_does_not_help() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!((short_size(287 * MB), short_size(1_887_437), short_size(84 * 1024), short_size(3 * 1024 * MB / 2), short_size(12)),
            ("287 MB".into(), "1,8 MB".into(), "84 KB".into(), "1,5 GB".into(), "12 B".into()));
    }
}
