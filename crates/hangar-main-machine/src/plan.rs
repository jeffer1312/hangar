use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::state::{Agreed, Entry, Release, State};

/// O que um lado tem numa entrada. A que não aparece em `Sides` está ausente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Present(String),
    /// Existe, mas é da máquina: endereço local, ou ajuste que a outra versão não conhece.
    Retained,
    /// Não deu para ler. Nunca vale como ausente.
    Unread,
}

/// Por entrada; a chave só com o nome do item vale para todas as dele.
pub type Sides = BTreeMap<Entry, Side>;

pub struct MainView<'a> {
    pub sides: &'a Sides,
    pub released: &'a BTreeMap<Entry, Release>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    OnlyHere,
    OnlyMain,
    Changed,
    GoneHere,
    GoneMain,
}

impl Kind {
    /// `met`: os dois lados já estiveram acertados.
    pub fn between(met: bool, here: Option<&str>, there: Option<&str>) -> Self {
        match (here, there) {
            (Some(_), None) if met => Self::GoneMain,
            (Some(_), None) => Self::OnlyHere,
            (None, _) if met => Self::GoneHere,
            (None, _) => Self::OnlyMain,
            _ => Self::Changed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub entry: Entry,
    pub kind: Kind,
    pub here: Option<String>,
    pub main: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseAction {
    Take,
    Delete,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub take: Vec<Entry>,
    pub send: Vec<Entry>,
    /// Mudou dos dois lados: vale a principal, e o daqui vai para o backup antes.
    pub conflicts: Vec<Entry>,
    /// Os de `conflicts` que já diferiam na primeira vez.
    pub first: Vec<Entry>,
    /// De `FROM_MAIN`: mudou ou nasceu só na principal, e ninguém escolheu nada diferente para esta máquina.
    pub led: Vec<Entry>,
    /// Com `returned`, os únicos caminhos que apagam.
    pub releases: Vec<(Entry, ReleaseAction, u64)>,
    /// Voltaram depois que a pessoa mandou apagar, com o hash que têm aqui: saem de novo sem pergunta.
    pub returned: Vec<(Entry, String)>,
    pub differences: Vec<Difference>,
    settled: Vec<(Entry, String)>,
    /// A mesma versão nos dois lados, gravada de outro jeito na principal.
    matched: Vec<(Entry, String, String)>,
    forgotten: Vec<Entry>,
    held: Vec<Entry>,
    spared: Vec<Entry>,
    seen: Vec<(Entry, u64)>,
    first_done: BTreeSet<String>,
    trusted: Vec<Entry>,
}

const AUTOMATIC: [&str; 5] = ["hangar_prefs", "engines", "api_keys", "hangar_settings", "claude_instructions"];
/// O que sai sozinho só da principal: a edição feita em outra máquina espera a pessoa.
pub const FROM_MAIN: [&str; 8] =
    ["claude_skills", "claude_agents", "claude_hooks", "claude_plugins", "claude_mcp", "claude_env", "claude_settings", "codex"];

fn compared_items() -> impl Iterator<Item = &'static str> {
    AUTOMATIC.into_iter().chain(FROM_MAIN)
}

fn item(entry: &str) -> &str {
    entry.split_once('/').map_or(entry, |(item, _)| item)
}

/// Entrou nas regras depois delas: na máquina que já as comparou, também tem a sua primeira vez.
const GUIDES: &str = "claude_instructions/docs";

/// O que a primeira comparação conta como um conjunto.
fn first_set(entry: &str) -> &str {
    if entry.strip_prefix(GUIDES).is_some_and(|rest| rest.starts_with('/')) { GUIDES } else { item(entry) }
}

pub fn is_automatic(entry: &str) -> bool {
    AUTOMATIC.contains(&item(entry))
}

fn side<'a>(sides: &'a Sides, entry: &str) -> Option<&'a Side> {
    match sides.get(item(entry)) {
        Some(whole @ (Side::Unread | Side::Retained)) => Some(whole),
        _ => sides.get(entry),
    }
}

/// O hash do lado, `None` se ausente; `Err` se não dá para comparar.
fn known(side: Option<&Side>) -> Result<Option<&str>, ()> {
    match side {
        None => Ok(None),
        Some(Side::Present(hash)) => Ok(Some(hash)),
        Some(Side::Retained | Side::Unread) => Err(()),
    }
}

/// Acerta o estado com quem é a principal agora, antes de `plan`. `trail` são as marcas dela, da mais velha à de agora;
/// `led_trail`, as do que só ela manda.
/// Quem diz se é a mesma é o `store`: o nome dela pode mudar.
pub fn follow(state: &mut State, main: &str, store: &str, trail: &[String], led_trail: &[String], view: &MainView) {
    let existing = |all: bool| {
        let released = view.released.iter().filter(|(_, release)| all || release.batch.is_none());
        released.map(|(entry, release)| (entry.clone(), release.number)).collect()
    };
    state.main = main.to_owned();
    if state.main_store != store {
        // Onde a nova principal já tem o valor acertado, a base fica: sem ela, uma edição ainda não enviada perderia.
        state.base.retain(|entry, agreed| {
            let hash = match known(side(view.sides, entry)) {
                Ok(Some(hash)) => hash,
                Ok(None) => return false,
                // Ainda não dá para comparar: decide quando a leitura voltar.
                Err(()) => return true,
            };
            let same = hash == agreed.main || hash == agreed.here;
            agreed.main = hash.to_owned();
            same
        });
        state.held.clear();
        state.first_done.clear();
        state.rewound.clear();
        state.first.clear();
        state.blocked.clear();
        state.erased.clear();
        state.failed.clear();
        state.end_batches();
        // A pessoa decidiu o lote por todas, também por quem chega depois.
        state.applied = existing(false);
        let batches = view.released.iter().filter(|(_, release)| release.batch.is_some());
        state.offered = batches.map(|(entry, release)| (entry.clone(), release.number)).collect();
        state.synced_at = 0;
        state.led_mark.clear();
        state.main_store = store.to_owned();
    } else if !state.main_mark.is_empty() && !trail.contains(&state.main_mark) {
        // Voltou de um backup, ou andou mais que a trilha: o que ela tem pode ser velho.
        state.rewound.extend(AUTOMATIC.map(str::to_owned));
        state.blocked.clear();
        state.applied = existing(true);
    }
    if !state.led_mark.is_empty() && !led_trail.contains(&state.led_mark) {
        state.rewound.extend(FROM_MAIN.map(str::to_owned));
    }
    state.main_mark = trail.last().cloned().unwrap_or_default();
    state.led_mark = led_trail.last().cloned().unwrap_or_default();
    suspect_entries(state, view);
}

/// Troca o item suspeito inteiro pelas entradas dele que diferem do acertado, assim que a principal consegue lê-lo.
fn suspect_entries(state: &mut State, view: &MainView) {
    for suspect in compared_items() {
        let whole = matches!(view.sides.get(suspect), Some(Side::Unread | Side::Retained));
        if whole || !state.rewound.remove(suspect) {
            continue;
        }
        let differs = |entry: &&Entry| {
            let agreed = state.base.get(*entry).map(|agreed| agreed.main.as_str());
            known(side(view.sides, entry)).map_or(true, |hash| hash != agreed)
        };
        let entries: Vec<Entry> = state
            .base
            .keys()
            .chain(view.sides.keys())
            .filter(|entry| entry.contains('/') && item(entry) == suspect)
            .filter(differs)
            .cloned()
            .collect();
        state.rewound.extend(entries);
    }
}

/// A versão daqui é uma das que a pessoa mandou apagar, ou era a mesma da principal, gravada aqui de outro jeito.
fn seen_by_the_person(release: &Release, here: Option<&str>, base: Option<&Agreed>) -> bool {
    here.is_none_or(|here| release.seen.contains(here) || base.is_some_and(|agreed| agreed.here == here && release.seen.contains(&agreed.main)))
}

/// A ordem de apagar ainda vale para o que reapareceu aqui. Dos ajustes automáticos não: neles, pôr de novo é uma edição como
/// as outras.
fn came_back(entry: &str, here: &str, release: Option<&Release>, state: &State) -> bool {
    let ordered = release.is_some_and(|release| release.hash.is_none() && state.applied.get(entry).is_some_and(|applied| *applied >= release.number));
    let answered = state.ignored.contains_key(entry) || state.rewound.contains(entry);
    // `applied` também marca a ordem que falhou e a que era velha demais: só o registro diz que saiu daqui.
    // O hash do plugin é só ligado ou desligado: reinstalado, ele é o mesmo plugin.
    let left = state.erased.get(entry).is_some_and(|erased| erased.hash == here || entry.starts_with("claude_plugins/plugin:"));
    !is_automatic(entry) && ordered && !answered && left
}

pub fn plan(local: &Sides, main: &MainView, state: &State) -> Plan {
    let mut plan = Plan::default();
    let entries: BTreeSet<&str> = local
        .keys()
        .chain(main.sides.keys())
        .chain(state.base.keys())
        .chain(main.released.keys())
        .map(String::as_str)
        // Apagada dos dois lados, a suspeita ainda precisa sair.
        .chain(state.rewound.iter().map(String::as_str))
        .filter(|entry| entry.contains('/'))
        .collect();
    let mut incomplete: BTreeSet<&str> = [local, main.sides]
        .into_iter()
        .flatten()
        // De `FROM_MAIN`, a entrada ilegível espera sozinha: um atalho quebrado não segura as outras.
        .filter(|(entry, side)| **side == Side::Unread && (is_automatic(entry) || !entry.contains('/')))
        .map(|(entry, _)| item(entry))
        .collect();
    for entry in entries {
        let Ok(here) = known(side(local, entry)) else {
            plan.unseen(entry, state);
            continue;
        };
        let release = main.released.get(entry).filter(|release| release.number > state.applied.get(entry).copied().unwrap_or(0));
        let retained = side(main.sides, entry) == Some(&Side::Retained);
        let there = match known(side(main.sides, entry)) {
            Ok(there) => there,
            // Apagada em todas, sobrou na principal só o que é dela: a ordem vale para as outras.
            Err(()) if retained && release.is_some_and(|release| release.hash.is_none()) => None,
            Err(()) => {
                plan.unseen(entry, state);
                continue;
            }
        };
        if let Some(release) = release.filter(|release| release.hash.as_deref() == there) {
            let kept = state.ignored.get(entry).is_some_and(|pair| pair.0.as_deref() == here);
            let copy = release.missing || release.hash.is_some() && state.offered.get(entry) == Some(&release.number);
            let spared = release.batch.is_some() && release.hash.is_none() && !seen_by_the_person(release, here, state.base.get(entry));
            if here == there || kept || copy && here.is_some() || spared {
                plan.seen.push((entry.to_owned(), release.number));
                // Fora da ordem de apagar, o retido não se compara.
                if retained && here.is_some() {
                    continue;
                }
                // Sem isto, o que só esta máquina tem de outro jeito iria sozinho à principal.
                if spared && is_automatic(entry) && !state.base.contains_key(entry) {
                    plan.held.push(entry.to_owned());
                    if !state.ignored.get(entry).is_some_and(|(a, b)| a.as_deref() == here && b.as_deref() == there) {
                        plan.differ(entry, Kind::OnlyHere, here, there);
                    }
                    continue;
                }
            } else {
                let action = if there.is_some() { ReleaseAction::Take } else { ReleaseAction::Delete };
                plan.releases.push((entry.to_owned(), action, release.number));
                incomplete.insert(item(entry));
                continue;
            }
        }
        let fresh = release.is_some();
        // Já igual, por fora da liberação: ela não segura mais as edições de depois.
        if let Some(release) = release.filter(|release| release.missing && here.is_some() && here == there) {
            plan.seen.push((entry.to_owned(), release.number));
        }
        let copied = main.released.get(entry).filter(|release| release.missing);
        if let (Some(release), Some(mine), Some(theirs)) = (copied, here, there)
            && mine != theirs
        {
            let current = release.hash.as_deref() == there;
            if current && release.from.as_deref() == here {
                plan.matched.push((entry.to_owned(), mine.to_owned(), theirs.to_owned()));
                continue;
            }
            // O que chegou à principal como cópia do que faltava não troca a versão que já existia aqui, nem na primeira vez.
            let base = state.base.get(entry);
            let automatic = is_automatic(entry);
            let replaced = |agreed: &Agreed| {
                fresh && (current || !automatic) && agreed.main != theirs && release.hash.as_deref() != Some(agreed.main.as_str())
            };
            if (automatic || base.is_some()) && base.is_none_or(replaced) {
                if base.is_some() { &mut plan.spared } else { &mut plan.held }.push(entry.to_owned());
                if !state.ignored.get(entry).is_some_and(|(a, b)| a.as_deref() == here && b.as_deref() == there) {
                    plan.differ(entry, Kind::Changed, here, there);
                }
                continue;
            }
        }
        if let (Some(hash), None) = (here, there)
            && came_back(entry, hash, main.released.get(entry), state)
        {
            plan.returned.push((entry.to_owned(), hash.to_owned()));
            continue;
        }
        plan.compare(entry, here, there, state);
    }
    plan.first_done = compared_items().chain([GUIDES]).filter(|set| !incomplete.contains(item(set))).map(str::to_owned).collect();
    plan
}

impl Plan {
    /// Na primeira vez não deu para ler: quando der, a pessoa escolhe.
    fn unseen(&mut self, entry: &str, state: &State) {
        if !is_automatic(entry) && !state.first_done.contains(item(entry)) {
            self.spared.push(entry.to_owned());
        }
    }

    /// O que viria sozinho e `held` segura vira pergunta.
    pub fn hold_back(&mut self, local: &Sides, main: &Sides, held: impl Fn(&str) -> bool) {
        let (asked, led) = std::mem::take(&mut self.led).into_iter().partition(|entry: &Entry| held(entry));
        self.led = led;
        for entry in asked {
            let [here, there] = [local, main].map(|sides| known(side(sides, &entry)).ok().flatten());
            self.differ(&entry, if here.is_some() { Kind::Changed } else { Kind::OnlyMain }, here, there);
        }
        self.differences.sort_by(|a, b| a.entry.cmp(&b.entry));
    }

    fn compare(&mut self, entry: &str, here: Option<&str>, there: Option<&str>, state: &State) {
        let automatic = is_automatic(entry);
        let base = state.base.get(entry);
        let asked = state.rewound.contains(entry) || state.ignored.contains_key(entry);
        if here == there {
            match here {
                Some(hash) => self.settled.push((entry.to_owned(), hash.to_owned())),
                // Apagada aqui ou recusada: se a principal voltar a ter, a pergunta também volta.
                None if !automatic && asked => {}
                None if base.is_some() || state.rewound.contains(entry) => self.forgotten.push(entry.to_owned()),
                _ => {}
            }
            return;
        }
        let ignored = state.ignored.get(entry).is_some_and(|(a, b)| a.as_deref() == here && b.as_deref() == there);
        if ignored {
            return;
        }
        if !automatic {
            // O destino pode ter gravado a entrada liberada de outro jeito (caminho de programa): não é diferença.
            if base.is_some_and(|agreed| here == Some(agreed.here.as_str()) && there == Some(agreed.main.as_str())) {
                self.trusted.push(entry.to_owned());
                return;
            }
            let met = state.first_done.contains(item(entry));
            let only_there = match (base, here, there) {
                (Some(agreed), Some(hash), Some(_)) => hash == agreed.here,
                (None, None, Some(_)) => true,
                _ => false,
            };
            if only_there && met && !asked {
                self.led.push(entry.to_owned());
                return;
            }
            // O que falta aqui, ou já diferia na primeira vez, continua esperando a pessoa nas próximas rodadas.
            if here.is_none() || !met {
                self.spared.push(entry.to_owned());
            }
            self.differ(entry, Kind::between(base.is_some(), here, there), here, there);
            return;
        }
        let rewound = state.rewound.contains(entry);
        match (base, here, there) {
            (Some(_), None, _) => self.differ(entry, Kind::GoneHere, here, there),
            (Some(_), _, None) => self.differ(entry, Kind::GoneMain, here, there),
            (Some(Agreed { here: old_here, main: old_main }), Some(hash), Some(main_hash)) => {
                match (hash != old_here, main_hash != old_main) {
                    (false, false) => self.trusted.push(entry.to_owned()),
                    (true, false) => self.send.push(entry.to_owned()),
                    (_, true) if rewound => self.differ(entry, Kind::Changed, here, there),
                    (false, true) => self.take.push(entry.to_owned()),
                    (true, true) => self.conflicts.push(entry.to_owned()),
                }
            }
            (None, None, _) if rewound => self.differ(entry, Kind::OnlyMain, here, there),
            (None, None, _) => self.take.push(entry.to_owned()),
            // Esperava o toque quando a principal ganhou outra versão: a pessoa escolhe, e nada daqui se troca sozinho.
            (None, Some(_), Some(_)) if rewound || state.held.contains(entry) => self.differ(entry, Kind::Changed, here, there),
            (None, Some(_), Some(_)) => {
                if state.first.contains(entry) || !state.first_done.contains(first_set(entry)) {
                    self.first.push(entry.to_owned());
                }
                self.conflicts.push(entry.to_owned());
            }
            (None, Some(_), None) => {
                if state.first_done.contains(first_set(entry)) && !state.held.contains(entry) {
                    self.send.push(entry.to_owned());
                } else {
                    self.held.push(entry.to_owned());
                    self.differ(entry, Kind::OnlyHere, here, there);
                }
            }
        }
    }

    fn differ(&mut self, entry: &str, kind: Kind, here: Option<&str>, main: Option<&str>) {
        self.differences.push(Difference {
            entry: entry.to_owned(),
            kind,
            here: here.map(str::to_owned),
            main: main.map(str::to_owned),
        });
    }

    /// Grava o que a comparação já resolveu sem transporte. O que foi trazido ou mandado entra na base por
    /// `State::agree`, com o hash relido dos dois lados.
    pub fn record(&self, state: &mut State) {
        for (entry, hash) in &self.settled {
            state.agree(entry, hash.clone(), hash.clone());
        }
        for (entry, here, main) in &self.matched {
            state.agree(entry, here.clone(), main.clone());
        }
        for entry in &self.forgotten {
            state.forget(entry);
        }
        state.rewound.extend(self.spared.iter().cloned());
        state.held.extend(self.held.iter().cloned());
        state.first.extend(self.first.iter().cloned());
        state.applied.extend(self.seen.iter().cloned());
        state.first_done.extend(self.first_done.iter().cloned());
        for entry in &self.trusted {
            state.rewound.remove(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Erased;

    const RULE: &str = "claude_instructions/AGENTS.md";
    const SKILL: &str = "claude_skills/x";

    #[test]
    fn the_apps_read_these_names() {
        use crate::Role;
        let kinds = [Kind::OnlyHere, Kind::OnlyMain, Kind::Changed, Kind::GoneHere, Kind::GoneMain];
        assert_eq!(serde_json::to_value(kinds).unwrap(), serde_json::json!(["only_here", "only_main", "changed", "gone_here", "gone_main"]));
        assert_eq!(serde_json::to_value([Role::Main, Role::Follower, Role::Apart]).unwrap(), serde_json::json!(["main", "follower", "apart"]));
    }

    /// Uma máquina de mentira: o valor é o próprio hash.
    #[derive(Default)]
    struct Machine {
        sides: Sides,
        state: State,
    }

    impl Machine {
        fn with(values: &[(&str, &str)]) -> Self {
            let mut machine = Self::default();
            for (entry, value) in values {
                machine.set(entry, value);
            }
            machine
        }

        fn main(id: &str, values: &[(&str, &str)]) -> Self {
            let mut machine = Self::with(values);
            machine.state.become_main(|| id.to_owned());
            machine
        }

        fn set(&mut self, entry: &str, value: &str) {
            self.sides.insert(entry.into(), Side::Present(value.into()));
            self.moved();
        }

        fn moved(&mut self) {
            self.state.step();
            let view = self.state.counter.to_string();
            self.state.count_led(&view);
        }

        fn drop(&mut self, entry: &str) {
            self.sides.remove(entry);
            self.moved();
        }

        fn get(&self, entry: &str) -> Option<&str> {
            known(self.sides.get(entry)).unwrap()
        }

        fn round(&mut self, main: &mut Machine) -> Plan {
            let name = main.state.store_id.clone();
            self.round_with(main, &name)
        }

        fn round_with(&mut self, main: &mut Machine, name: &str) -> Plan {
            let view = MainView { sides: &main.sides, released: &main.state.released };
            follow(&mut self.state, name, &main.state.store_id, &main.state.trail, &main.state.led_trail, &view);
            let plan = plan(&self.sides, &view, &self.state);
            plan.record(&mut self.state);
            for (entry, action, number) in &plan.releases {
                match action {
                    ReleaseAction::Take => self.copy_from(main, entry),
                    ReleaseAction::Delete => {
                        let hash = self.get(entry).map(str::to_owned);
                        self.sides.remove(entry);
                        self.state.forget(entry);
                        self.state.erased.extend(hash.map(|hash| (entry.clone(), Erased { hash, ..Erased::default() })));
                    }
                }
                self.state.applied.insert(entry.clone(), *number);
            }
            for (entry, _) in &plan.returned {
                self.sides.remove(entry);
                self.state.forget(entry);
            }
            for entry in plan.take.iter().chain(&plan.conflicts).chain(&plan.led) {
                self.copy_from(main, entry);
            }
            for entry in &plan.send {
                let value = self.get(entry).unwrap().to_owned();
                main.set(entry, &value);
                self.state.agree(entry, value.clone(), value);
            }
            plan
        }

        fn copy_from(&mut self, main: &Machine, entry: &str) {
            let value = main.get(entry).unwrap().to_owned();
            self.sides.insert(entry.into(), Side::Present(value.clone()));
            self.state.agree(entry, value.clone(), value);
        }
    }

    fn kinds(plan: &Plan) -> Vec<(&str, Kind)> {
        plan.differences.iter().map(|difference| (difference.entry.as_str(), difference.kind)).collect()
    }

    #[test]
    fn an_edit_on_any_machine_reaches_the_others_and_then_everything_rests() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let (mut b, mut c) = (Machine::default(), Machine::default());
        b.round(&mut main);
        c.round(&mut main);
        assert_eq!((b.get(RULE), c.get(RULE)), (Some("1"), Some("1")), "a máquina nova recebe tudo");
        b.set(RULE, "2");
        assert_eq!(b.round(&mut main).send, [RULE]);
        assert_eq!(c.round(&mut main).take, [RULE]);
        assert_eq!((main.get(RULE), c.get(RULE)), (Some("2"), Some("2")));
        b.set("engines/novo", "1");
        assert_eq!(b.round(&mut main).send, ["engines/novo"], "criada depois da primeira vez");
        b.round(&mut main);
        let resting = b.round(&mut main);
        assert!(resting.take.is_empty() && resting.send.is_empty() && resting.differences.is_empty());
    }

    #[test]
    fn guides_are_a_first_time_on_a_machine_that_already_compared_the_rules() {
        const GUIDE: &str = "claude_instructions/docs/guia.md";
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        // O estado gravado por um Hangar que não conhecia os guias.
        b.state.first_done.remove(GUIDES);
        b.set(GUIDE, "1");
        let first = b.round(&mut main);
        assert!(first.send.is_empty());
        assert_eq!(kinds(&first), [(GUIDE, Kind::OnlyHere)]);
        b.set("claude_instructions/docs/novo.md", "1");
        assert_eq!(b.round(&mut main).send, ["claude_instructions/docs/novo.md"], "criado depois da primeira vez");
    }

    #[test]
    fn when_both_changed_the_main_one_wins_as_a_conflict() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.set(RULE, "daqui");
        main.set(RULE, "de lá");
        assert_eq!(b.round(&mut main).conflicts, [RULE]);
        assert_eq!(b.get(RULE), Some("de lá"));
        let mut first = Machine::with(&[(RULE, "outra")]);
        assert_eq!(first.round(&mut main).conflicts, [RULE], "na primeira vez também");
    }

    #[test]
    fn a_first_time_stays_one_until_it_is_settled() {
        let mut main = Machine::main("a", &[(RULE, "de lá")]);
        let mut b = Machine::with(&[(RULE, "daqui")]);
        let decide = |b: &mut Machine, main: &Machine| {
            let view = MainView { sides: &main.sides, released: &main.state.released };
            follow(&mut b.state, "a", &main.state.store_id, &main.state.trail, &main.state.led_trail, &view);
            let plan = plan(&b.sides, &view, &b.state);
            plan.record(&mut b.state);
            plan.first
        };
        // A troca da primeira rodada não aconteceu.
        assert_eq!(decide(&mut b, &main), [RULE]);
        assert_eq!(decide(&mut b, &main), [RULE]);
        b.round(&mut main);
        for machine in [&mut b, &mut main] {
            machine.set(RULE, if machine.state.main.is_empty() { "lá de novo" } else { "aqui de novo" });
            machine.set("engines/nova", if machine.state.main.is_empty() { "lá" } else { "aqui" });
        }
        let plan = b.round(&mut main);
        assert_eq!((plan.conflicts.len(), plan.first), (2, vec![]), "depois disso, mudou dos dois lados");
    }

    #[test]
    fn what_existed_only_here_the_first_time_waits_for_a_tap() {
        let mut main = Machine::main("a", &[]);
        let mut b = Machine::with(&[("engines/meu", "1")]);
        for _ in 0..2 {
            assert_eq!(kinds(&b.round(&mut main)), [("engines/meu", Kind::OnlyHere)]);
        }
        assert_eq!(main.get("engines/meu"), None);
    }

    #[test]
    fn nothing_disappears_by_itself() {
        let mut main = Machine::main("a", &[(RULE, "1"), ("engines/x", "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.drop(RULE);
        main.drop("engines/x");
        let plan = b.round(&mut main);
        assert_eq!(kinds(&plan), [(RULE, Kind::GoneHere), ("engines/x", Kind::GoneMain)]);
        assert!(plan.releases.is_empty());
        assert_eq!((main.get(RULE), b.get("engines/x")), (Some("1"), Some("1")));
    }

    #[test]
    fn an_entry_erased_on_both_sides_and_made_again_travels() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.drop(RULE);
        main.drop(RULE);
        b.round(&mut main);
        main.set(RULE, "2");
        assert_eq!(b.round(&mut main).take, [RULE]);
    }

    #[test]
    fn unread_or_retained_changes_nothing_on_either_side() {
        let mut main = Machine::main("a", &[(RULE, "1"), ("hangar_prefs/llm", "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        let base = b.state.base.clone();
        b.sides = [("hangar_prefs".to_owned(), Side::Unread), (RULE.to_owned(), Side::Retained)].into();
        main.set("hangar_prefs/llm", "2");
        let plan = b.round(&mut main);
        assert!(plan.take.is_empty() && plan.send.is_empty() && plan.differences.is_empty());
        assert_eq!(b.state.base, base);
    }

    #[test]
    fn a_destination_that_stores_it_differently_does_not_bounce() {
        let mut main = Machine::main("a", &[("hangar_prefs/placement", "novo")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.set("hangar_prefs/placement", "sem o campo novo");
        b.state.agree("hangar_prefs/placement", "sem o campo novo".into(), "novo".into());
        for _ in 0..2 {
            let plan = b.round(&mut main);
            assert!(plan.take.is_empty() && plan.send.is_empty() && plan.conflicts.is_empty());
        }
    }

    #[test]
    fn a_new_main_machine_does_not_lose_an_edit_still_to_send() {
        let mut a = Machine::main("a", &[(RULE, "1"), ("engines/x", "1")]);
        let (mut b, mut c) = (Machine::default(), Machine::default());
        b.round(&mut a);
        c.round(&mut a);
        c.set(RULE, "editada");
        b.set("engines/x", "outra");
        b.state.become_main(|| "b".into());
        let plan = c.round(&mut b);
        assert_eq!(plan.send, [RULE]);
        assert_eq!(plan.conflicts, ["engines/x"], "sem base comum, vale a principal com backup");
    }

    #[test]
    fn a_main_machine_restored_from_an_old_backup_does_not_revert_the_others() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let (sides, state) = (main.sides.clone(), main.state.clone());
        let mut b = Machine::default();
        main.set(RULE, "2");
        b.round(&mut main);
        (main.sides, main.state) = (sides, state);
        for _ in 0..2 {
            assert_eq!(kinds(&b.round(&mut main)), [(RULE, Kind::Changed)]);
            main.state.step();
        }
        assert_eq!(b.get(RULE), Some("2"));
        main.set(RULE, "2");
        b.round(&mut main);
        main.set(RULE, "3");
        assert_eq!(b.round(&mut main).take, [RULE], "resolvida a diferença, volta a andar sozinho");
    }

    #[test]
    fn an_old_backup_is_noticed_even_after_its_counter_catches_up() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let (sides, state) = (main.sides.clone(), main.state.clone());
        let mut b = Machine::default();
        main.set(RULE, "2");
        b.round(&mut main);
        let seen = main.state.counter;
        (main.sides, main.state) = (sides, state);
        main.set("engines/novo", "1");
        main.set("engines/outro", "1");
        assert!(main.state.counter > seen);
        assert_eq!(kinds(&b.round(&mut main)), [(RULE, Kind::Changed), ("engines/novo", Kind::OnlyMain), ("engines/outro", Kind::OnlyMain)]);
        assert_eq!(b.get(RULE), Some("2"));
    }

    #[test]
    fn a_new_name_for_the_same_main_machine_is_not_a_new_main_machine() {
        let mut main = Machine::main("a", &[(RULE, "1"), (SKILL, "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.set("engines/meu", "1");
        main.state.release(SKILL, Some("1".into()), false);
        let plan = b.round_with(&mut main, "outro nome");
        assert_eq!((b.state.main.as_str(), plan.send.as_slice()), ("outro nome", ["engines/meu".to_owned()].as_slice()));
        assert_eq!(b.get(SKILL), Some("1"), "a liberação ainda não aplicada não se perde");
    }

    #[test]
    fn who_returns_after_being_apart_starts_over() {
        let mut main = Machine::main("a", &[(RULE, "1"), ("engines/x", "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.state.leave_main();
        b.set(RULE, "só da separada");
        b.set("engines/meu", "1");
        b.drop("engines/x");
        let plan = b.round(&mut main);
        assert!(plan.send.is_empty(), "nada do tempo separada vai sozinho");
        assert_eq!((plan.conflicts.as_slice(), plan.take.as_slice()), ([RULE.to_owned()].as_slice(), ["engines/x".to_owned()].as_slice()));
        assert_eq!(kinds(&plan), [("engines/meu", Kind::OnlyHere)]);
        assert_eq!(main.get(RULE), Some("1"));
    }

    #[test]
    fn a_released_entry_stored_differently_is_not_a_difference() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut b = Machine::default();
        b.set(SKILL, "1 daqui");
        b.state.agree(SKILL, "1 daqui".into(), "1".into());
        assert!(b.round(&mut main).differences.is_empty());
        main.set(SKILL, "2");
        assert_eq!(b.round(&mut main).led, [SKILL]);
    }

    #[test]
    fn what_changes_or_is_born_on_the_main_one_goes_by_itself_and_nothing_else_does() {
        const NEW: &str = "claude_skills/nova";
        let mut main = Machine::main("a", &[(SKILL, "1"), ("claude_skills/faltava", "1")]);
        let mut b = Machine::with(&[(SKILL, "1")]);
        for _ in 0..2 {
            assert_eq!(kinds(&b.round(&mut main)), [("claude_skills/faltava", Kind::OnlyMain)], "a primeira vez pergunta, e continua perguntando");
        }
        main.set(SKILL, "2");
        main.set(NEW, "1");
        assert_eq!(b.round(&mut main).led, [NEW, SKILL]);
        assert_eq!((b.get(SKILL), b.get(NEW)), (Some("2"), Some("1")));
        b.set(SKILL, "daqui");
        b.set("claude_skills/minha", "1");
        let asked = [("claude_skills/faltava", Kind::OnlyMain), ("claude_skills/minha", Kind::OnlyHere), (SKILL, Kind::Changed)];
        for value in ["2", "3"] {
            main.set(SKILL, value);
            let plan = b.round(&mut main);
            assert_eq!((plan.led.len(), kinds(&plan)), (0, asked.to_vec()));
        }
        b.drop(NEW);
        main.set(NEW, "2");
        assert!(b.round(&mut main).led.is_empty(), "apagada aqui, não volta sozinha");
    }

    #[test]
    fn what_was_left_as_it_is_is_not_replaced_by_a_later_edit_of_the_main_one() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut b = Machine::with(&[(SKILL, "1")]);
        b.round(&mut main);
        b.state.ignored.insert(SKILL.into(), (Some("1".into()), Some("2".into())));
        for (value, shown) in [("2", 0), ("3", 1)] {
            main.set(SKILL, value);
            let plan = b.round(&mut main);
            assert_eq!((plan.led.len(), plan.differences.len()), (0, shown));
        }
        assert_eq!(b.get(SKILL), Some("1"));
    }

    #[test]
    fn what_was_erased_here_is_asked_again_when_the_main_one_loses_it_and_has_it_back() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut b = Machine::with(&[(SKILL, "1")]);
        b.round(&mut main);
        b.drop(SKILL);
        for back in ["1", "2"] {
            b.round(&mut main);
            main.drop(SKILL);
            assert!(b.round(&mut main).differences.is_empty());
            main.set(SKILL, back);
            assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::GoneHere)]);
        }
        let mut c = Machine::with(&[(SKILL, "2")]);
        c.round(&mut main);
        c.drop(SKILL);
        main.drop(SKILL);
        c.round(&mut main);
        main.set(SKILL, "3");
        assert_eq!(c.round(&mut main).led, [SKILL], "apagada nas duas e refeita, é nova");
    }

    #[test]
    fn a_skill_that_cannot_be_read_waits_alone() {
        const BROKEN: &str = "claude_skills/quebrada";
        let mut main = Machine::main("a", &[]);
        main.sides.insert(BROKEN.into(), Side::Unread);
        let mut b = Machine::default();
        b.round(&mut main);
        main.set(SKILL, "1");
        assert_eq!(b.round(&mut main).led, [SKILL]);
        main.set(BROKEN, "1");
        assert_eq!(kinds(&b.round(&mut main)), [(BROKEN, Kind::OnlyMain)], "na primeira vez não deu para saber");
    }

    #[test]
    fn who_was_the_main_one_does_not_get_back_what_it_erased_then() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut b = Machine::with(&[(SKILL, "1")]);
        b.round(&mut main);
        b.state.become_main(|| "b".into());
        b.drop(SKILL);
        main.set("claude_skills/y", "1");
        let plan = b.round(&mut main);
        assert_eq!((plan.led.len(), kinds(&plan)), (0, vec![(SKILL, Kind::GoneHere), ("claude_skills/y", Kind::OnlyMain)]));
    }

    #[test]
    fn what_reached_the_main_one_as_a_copy_stays_out_even_after_an_edit_there() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut away = Machine::with(&[(SKILL, "1")]);
        away.round(&mut main);
        main.drop(SKILL);
        main.set(SKILL, "outra");
        main.state.release(SKILL, Some("outra".into()), true);
        main.set(SKILL, "outra editada");
        for _ in 0..2 {
            assert_eq!(kinds(&away.round(&mut main)), [(SKILL, Kind::Changed)]);
        }
        assert_eq!(away.get(SKILL), Some("1"));
        away.set(SKILL, "outra editada");
        away.round(&mut main);
        main.set(SKILL, "3");
        assert_eq!(away.round(&mut main).led, [SKILL], "igualada à mão, volta a seguir");
    }

    #[test]
    fn an_old_backup_or_an_undo_makes_the_skill_wait_until_it_is_equal_again() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let (sides, state) = (main.sides.clone(), main.state.clone());
        let mut b = Machine::with(&[(SKILL, "1")]);
        b.round(&mut main);
        main.set(SKILL, "2");
        b.round(&mut main);
        (main.sides, main.state) = (sides, state);
        for _ in 0..2 {
            assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::Changed)], "backup antigo");
        }
        main.set(SKILL, "2");
        b.round(&mut main);
        let before = b.state.settlement(SKILL);
        main.set(SKILL, "3");
        b.round(&mut main);
        b.set(SKILL, "2");
        b.state.restore(SKILL, &before);
        for _ in 0..2 {
            assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::Changed)], "desfeito só aqui");
        }
        main.set(SKILL, "2");
        b.round(&mut main);
        main.set(SKILL, "4");
        assert_eq!(b.round(&mut main).led, [SKILL], "igual de novo, volta a andar sozinha");
    }

    #[test]
    fn an_unread_round_keeps_the_guard_against_an_old_backup() {
        let mut main = Machine::main("a", &[("hangar_prefs/llm", "1")]);
        let (sides, state) = (main.sides.clone(), main.state.clone());
        let mut b = Machine::default();
        main.set("hangar_prefs/llm", "2");
        b.round(&mut main);
        (main.sides, main.state) = (sides.clone(), state);
        main.sides.insert("hangar_prefs".into(), Side::Unread);
        b.round(&mut main);
        main.sides = sides;
        assert_eq!(kinds(&b.round(&mut main)), [("hangar_prefs/llm", Kind::Changed)]);
        assert_eq!(b.get("hangar_prefs/llm"), Some("2"));
    }

    #[test]
    fn what_was_erased_does_not_return_from_an_old_backup_read_late() {
        let mut main = Machine::main("a", &[("hangar_prefs/llm", "1")]);
        let (sides, state) = (main.sides.clone(), main.state.clone());
        let mut b = Machine::default();
        b.round(&mut main);
        b.drop("hangar_prefs/llm");
        main.drop("hangar_prefs/llm");
        b.round(&mut main);
        (main.sides, main.state) = (sides.clone(), state);
        main.sides.insert("hangar_prefs".into(), Side::Unread);
        b.round(&mut main);
        main.sides = sides;
        assert_eq!(kinds(&b.round(&mut main)), [("hangar_prefs/llm", Kind::OnlyMain)]);
        assert_eq!(b.get("hangar_prefs/llm"), None);
        main.drop("hangar_prefs/llm");
        b.round(&mut main);
        main.set("hangar_prefs/llm", "3");
        assert_eq!(b.round(&mut main).take, ["hangar_prefs/llm"], "apagada e recriada, volta a andar sozinha");
    }

    #[test]
    fn a_new_main_machine_still_unread_does_not_cost_an_edit_to_send() {
        let mut a = Machine::main("a", &[(RULE, "1")]);
        let mut c = Machine::default();
        c.round(&mut a);
        let mut b = Machine::main("b", &[(RULE, "1")]);
        c.set(RULE, "editada");
        b.sides.insert("claude_instructions".into(), Side::Unread);
        c.round(&mut b);
        b.sides.remove("claude_instructions");
        assert_eq!(c.round(&mut b).send, [RULE]);
    }

    #[test]
    fn a_released_skill_is_applied_once_and_a_later_edit_stays() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut b = Machine::default();
        assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::OnlyMain)]);
        main.state.release(SKILL, Some("1".into()), false);
        assert_eq!(b.round(&mut main).releases.len(), 1);
        assert_eq!(b.get(SKILL), Some("1"));
        b.set(SKILL, "editada");
        let plan = b.round(&mut main);
        assert_eq!((plan.releases.len(), kinds(&plan)), (0, vec![(SKILL, Kind::Changed)]));
        main.state.release(SKILL, Some("1".into()), false);
        main.set(SKILL, "2");
        assert!(b.round(&mut main).releases.is_empty(), "o que está lá não é o liberado");
    }

    #[test]
    fn copying_what_is_missing_never_replaces_another_version() {
        const KEY: &str = "api_keys/k1";
        for entry in [SKILL, KEY] {
            let mut main = Machine::main("a", &[]);
            let (mut without, mut with) = (Machine::default(), Machine::with(&[(entry, "dela")]));
            without.round(&mut main);
            assert_eq!(kinds(&with.round(&mut main)), [(entry, Kind::OnlyHere)]);
            main.set(entry, "1");
            main.state.release(entry, Some("1".into()), true);
            without.round(&mut main);
            assert_eq!(without.get(entry), Some("1"));
            for _ in 0..2 {
                let plan = with.round(&mut main);
                assert!(plan.releases.is_empty() && plan.conflicts.is_empty());
                assert_eq!(kinds(&plan), [(entry, Kind::Changed)], "vira uma escolha");
                assert_eq!(with.get(entry), Some("dela"));
            }
            main.state.release(entry, Some("1".into()), false);
            with.round(&mut main);
            assert_eq!(with.get(entry), Some("1"), "a versão escolhida pela pessoa vale para todas");
        }
    }

    #[test]
    fn copying_what_is_missing_spares_who_was_away_even_the_first_time() {
        for known in [false, true] {
            let mut main = Machine::main("a", &[]);
            let mut away = Machine::default();
            if known {
                away.round(&mut main);
            }
            away.set(RULE, "dela");
            main.set(RULE, "1");
            main.state.release(RULE, Some("1".into()), true);
            for value in ["1", "2"] {
                main.set(RULE, value);
                let plan = away.round(&mut main);
                assert!(plan.conflicts.is_empty() && plan.take.is_empty() && plan.send.is_empty(), "já seguia: {known}");
                assert_eq!((kinds(&plan), away.get(RULE)), (vec![(RULE, Kind::Changed)], Some("dela")), "já seguia: {known}");
            }
        }
    }

    #[test]
    fn copying_back_what_the_main_one_lost_spares_the_agreed_version() {
        for entry in [RULE, SKILL] {
            let mut main = Machine::main("a", &[(entry, "1")]);
            let mut away = Machine::with(&[(entry, "1")]);
            away.round(&mut main);
            main.drop(entry);
            main.set(entry, "outra");
            main.state.release(entry, Some("outra".into()), true);
            for _ in 0..2 {
                assert_eq!(kinds(&away.round(&mut main)), [(entry, Kind::Changed)]);
                assert_eq!(away.get(entry), Some("1"));
            }
        }
    }

    #[test]
    fn a_copied_setting_keeps_following_when_it_returns_to_the_copied_value() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        main.state.release(RULE, Some("1".into()), true);
        let mut b = Machine::default();
        b.round(&mut main);
        for value in ["2", "1"] {
            main.set(RULE, value);
            assert_eq!(b.round(&mut main).take, [RULE]);
            assert_eq!(b.get(RULE), Some(value));
        }
    }

    #[test]
    fn who_already_had_the_copied_version_is_equal_even_if_the_main_one_wrote_it_differently() {
        let mut main = Machine::main("a", &[]);
        let mut same = Machine::with(&[(SKILL, "mandada")]);
        same.round(&mut main);
        main.set(SKILL, "gravada");
        main.state.release(SKILL, Some("gravada".into()), true);
        main.state.released.get_mut(SKILL).unwrap().from = Some("mandada".into());
        for _ in 0..2 {
            let plan = same.round(&mut main);
            assert!(plan.releases.is_empty() && plan.differences.is_empty());
        }
        same.set(SKILL, "editada");
        assert_eq!(kinds(&same.round(&mut main)), [(SKILL, Kind::Changed)]);
    }

    #[test]
    fn erasing_everywhere_spares_who_arrives_later() {
        let mut main = Machine::main("a", &[]);
        let mut b = Machine::with(&[(SKILL, "1")]);
        b.round(&mut main);
        main.state.release(SKILL, None, false);
        assert_eq!(b.round(&mut main).releases[0].1, ReleaseAction::Delete);
        assert_eq!(b.get(SKILL), None);
        let mut late = Machine::with(&[(SKILL, "dela")]);
        assert_eq!(kinds(&late.round(&mut main)), [(SKILL, Kind::OnlyHere)]);
        assert_eq!(late.get(SKILL), Some("dela"));
    }

    impl Machine {
        /// Uma ordem de lote: sem `hash`, apagar o que a pessoa viu em `seen`.
        fn order(&mut self, entry: &str, hash: Option<&str>, seen: &[&str]) {
            self.state.release(entry, hash.map(str::to_owned), false);
            let release = self.state.released.get_mut(entry).unwrap();
            release.batch = Some("lote".into());
            release.seen = seen.iter().map(|hash| (*hash).to_owned()).collect();
        }
    }

    #[test]
    fn what_returns_after_being_erased_leaves_again_without_a_question() {
        let plugin = "claude_plugins/plugin:p@loja";
        for (entry, back) in [(SKILL, "1"), (plugin, "ligado")] {
            for batch in [true, false] {
                let mut main = Machine::main("a", &[]);
                let mut b = Machine::with(&[(entry, "1")]);
                b.round(&mut main);
                if batch {
                    main.order(entry, None, &["1"]);
                } else {
                    main.state.release(entry, None, false);
                }
                assert_eq!(b.round(&mut main).releases.len(), 1);
                for _ in 0..2 {
                    b.set(entry, back);
                    let plan = b.round(&mut main);
                    assert_eq!((plan.returned.len(), kinds(&plan)), (1, vec![]), "{entry}, com lote: {batch}");
                    assert_eq!((b.get(entry), main.get(entry)), (None, None));
                }
            }
        }
    }

    #[test]
    fn what_returns_different_answered_or_after_the_undo_is_still_a_question() {
        let start = || {
            let mut main = Machine::main("a", &[]);
            let mut b = Machine::with(&[(SKILL, "1")]);
            b.round(&mut main);
            main.order(SKILL, None, &["1"]);
            b.round(&mut main);
            (main, b)
        };
        let (mut main, mut b) = start();
        b.set(SKILL, "2");
        let plan = b.round(&mut main);
        assert_eq!((plan.returned.len(), kinds(&plan)), (0, vec![(SKILL, Kind::OnlyHere)]), "outra versão");

        let (mut main, mut b) = start();
        main.state.finish_undo("lote");
        b.set(SKILL, "1");
        assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::OnlyHere)], "a ordem foi desfeita");

        let (mut main, mut b) = start();
        b.state.erased.clear();
        b.set(SKILL, "1");
        assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::OnlyHere)], "a ordem constava como vista, mas nada saiu daqui");

        let (mut main, mut b) = start();
        b.state.ignored.insert(SKILL.into(), (Some("1".into()), None));
        b.set(SKILL, "1");
        let plan = b.round(&mut main);
        assert!(plan.returned.is_empty() && plan.differences.is_empty(), "a pessoa deixou só aqui");

        let (mut main, mut b) = start();
        main.set(SKILL, "1");
        b.round(&mut main);
        assert_eq!(b.get(SKILL), Some("1"), "a principal voltou a ter: vale o dela");
        main.drop(SKILL);
        assert_eq!(kinds(&b.round(&mut main)), [(SKILL, Kind::GoneMain)]);
        assert!(b.state.erased.is_empty());
    }

    #[test]
    fn a_later_order_for_another_machine_keeps_what_was_erased_here() {
        let mut main = Machine::main("a", &[]);
        let mut b = Machine::with(&[(SKILL, "1")]);
        b.round(&mut main);
        main.order(SKILL, None, &["1"]);
        b.round(&mut main);
        main.order(SKILL, None, &["2"]);
        b.round(&mut main);
        b.set(SKILL, "1");
        assert_eq!(b.round(&mut main).returned.len(), 1);
    }

    #[test]
    fn a_setting_put_back_after_being_erased_is_an_edit() {
        let mut main = Machine::main("a", &[]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.set("engines/x", "1");
        b.round(&mut main);
        main.drop("engines/x");
        main.order("engines/x", None, &["1"]);
        b.round(&mut main);
        assert_eq!(b.get("engines/x"), None);
        b.set("engines/x", "1");
        assert_eq!(b.round(&mut main).send, ["engines/x"]);
    }

    #[test]
    fn a_batch_erases_only_the_version_the_person_saw_also_in_who_arrives_later() {
        for (entry, item) in [(SKILL, "claude_skills"), ("engines/x", "engines")] {
            for known in [false, true] {
                let mut main = Machine::main("a", &[]);
                let (mut same, mut other) = (Machine::default(), Machine::default());
                if known {
                    same.round(&mut main);
                    other.round(&mut main);
                }
                same.set(entry, "vista");
                other.set(entry, "outra");
                same.state.held.insert(entry.into());
                other.state.held.insert(entry.into());
                main.order(entry, None, &["vista"]);
                assert_eq!(same.round(&mut main).releases.len(), 1, "{item}, já seguia: {known}");
                assert_eq!(same.get(entry), None);
                for _ in 0..2 {
                    let plan = other.round(&mut main);
                    assert!(plan.releases.is_empty() && plan.send.is_empty(), "{item}, já seguia: {known}");
                    assert_eq!(kinds(&plan), [(entry, Kind::OnlyHere)]);
                    assert_eq!(other.get(entry), Some("outra"));
                }
            }
        }
    }

    #[test]
    fn a_setting_created_after_the_batch_erased_another_version_is_not_sent_by_itself() {
        let mut main = Machine::main("a", &[]);
        let mut b = Machine::default();
        b.round(&mut main);
        main.order("engines/x", None, &["vista"]);
        b.set("engines/x", "nova");
        for _ in 0..2 {
            assert_eq!(kinds(&b.round(&mut main)), [("engines/x", Kind::OnlyHere)]);
        }
        assert_eq!(main.get("engines/x"), None);
    }

    #[test]
    fn the_first_contact_takes_what_a_batch_released_and_is_missing_here() {
        let mut main = Machine::main("a", &[(SKILL, "1"), ("claude_skills/y", "1")]);
        main.order(SKILL, Some("1"), &[]);
        main.state.release("claude_skills/y", Some("1".into()), false);
        let (mut without, mut with) = (Machine::default(), Machine::with(&[(SKILL, "dela")]));
        assert_eq!(kinds(&without.round(&mut main)), [("claude_skills/y", Kind::OnlyMain)], "sem lote, só espera o toque");
        assert_eq!(without.get(SKILL), Some("1"));
        for _ in 0..2 {
            let plan = with.round(&mut main);
            assert!(plan.releases.is_empty());
            assert_eq!(kinds(&plan)[0], (SKILL, Kind::Changed));
            assert_eq!(with.get(SKILL), Some("dela"));
        }
        main.order(SKILL, Some("1"), &[]);
        with.round(&mut main);
        assert_eq!(with.get(SKILL), Some("1"), "a ordem dada depois do primeiro contato troca");
    }

    #[test]
    fn what_was_once_equal_and_waits_the_touch_tells_erased_from_never_seen() {
        let mut main = Machine::main("a", &[(SKILL, "1"), ("claude_skills/y", "1")]);
        let mut b = Machine::with(&[(SKILL, "1"), ("claude_skills/y", "1"), ("claude_skills/z", "1")]);
        main.set("claude_skills/w", "1");
        b.round(&mut main);
        b.drop(SKILL);
        main.drop("claude_skills/y");
        let expected = [("claude_skills/w", Kind::OnlyMain), (SKILL, Kind::GoneHere), ("claude_skills/y", Kind::GoneMain), ("claude_skills/z", Kind::OnlyHere)];
        assert_eq!(kinds(&b.round(&mut main)), expected);
    }

    #[test]
    fn what_could_not_be_undone_waits_for_the_person() {
        let mut main = Machine::main("a", &[(RULE, "1")]);
        let mut b = Machine::default();
        b.round(&mut main);
        b.set(RULE, "da pessoa");
        b.state.doubt(RULE);
        main.set(RULE, "de antes");
        assert_eq!(kinds(&b.round(&mut main)), [(RULE, Kind::Changed)]);
        assert_eq!(b.get(RULE), Some("da pessoa"));
    }

    #[test]
    fn erasing_everywhere_reaches_the_others_when_the_main_one_keeps_a_local_part() {
        const SERVICE: &str = "hangar_prefs/service:transcription";
        let mut main = Machine::main("a", &[(SERVICE, "1")]);
        let (mut b, mut c) = (Machine::default(), Machine::default());
        b.round(&mut main);
        c.round(&mut main);
        main.sides.insert(SERVICE.into(), Side::Retained);
        assert!(b.round(&mut main).releases.is_empty(), "sem a ordem, as outras continuam como estão");
        main.state.release(SERVICE, None, false);
        assert_eq!(b.round(&mut main).releases[0].1, ReleaseAction::Delete);
        assert_eq!(b.get(SERVICE), None);
        c.state.ignored.insert(SERVICE.into(), (Some("1".into()), None));
        let plan = c.round(&mut main);
        assert!(plan.releases.is_empty() && plan.send.is_empty() && plan.differences.is_empty());
        assert_eq!(c.get(SERVICE), Some("1"), "deixada como estava");
    }

    #[test]
    fn an_old_release_does_not_run_again_when_the_main_role_comes_back() {
        let mut a = Machine::main("a", &[(SKILL, "1")]);
        let mut c = Machine::default();
        c.round(&mut a);
        a.state.release(SKILL, Some("1".into()), false);
        c.round(&mut a);
        let mut b = Machine::main("b", &[(SKILL, "1")]);
        c.round(&mut b);
        c.set(SKILL, "editada");
        assert!(c.round(&mut a).releases.is_empty());
        assert_eq!(c.get(SKILL), Some("editada"));
    }

    #[test]
    fn a_setting_asked_again_after_the_main_role_moves_does_not_go_by_itself() {
        let mut a = Machine::main("a", &[]);
        let mut b = Machine::with(&[(RULE, "1")]);
        b.round(&mut a);
        b.state.ignored.insert(RULE.into(), (Some("1".into()), None));
        let mut c = Machine::main("c", &[]);
        assert!(b.round(&mut c).differences.is_empty());
        b.state.ignored.remove(RULE);
        b.state.doubt(RULE);
        let plan = b.round(&mut c);
        assert_eq!((kinds(&plan), plan.send.len()), (vec![(RULE, Kind::OnlyHere)], 0));
    }

    #[test]
    fn leave_it_so_beats_a_release_until_the_content_here_changes() {
        let mut main = Machine::main("a", &[(SKILL, "1")]);
        let mut b = Machine::with(&[(SKILL, "minha")]);
        b.round(&mut main);
        b.state.ignored.insert(SKILL.into(), (Some("minha".into()), Some("1".into())));
        assert!(b.round(&mut main).differences.is_empty());
        main.set(SKILL, "2");
        main.state.release(SKILL, Some("2".into()), false);
        assert!(b.round(&mut main).releases.is_empty());
        assert_eq!(b.get(SKILL), Some("minha"));
        main.state.release(SKILL, Some("2".into()), false);
        b.set(SKILL, "mexida");
        assert_eq!(b.round(&mut main).releases.len(), 1);
    }
}
