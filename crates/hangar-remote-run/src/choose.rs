//! Quem termina antes: a espera, o envio e o tempo de sempre do comando em cada máquina. Só a conta; quem pergunta às
//! máquinas é o comando. Na dúvida, fica em casa.
use crate::history::Entry;
use crate::protocol::{Answer, FailReason, Offer, Slot};

/// Quanto uma medida vale.
const KEEP_SECS: f64 = 14.0 * 24.0 * 3600.0;
/// Comando mais curto que isto nem sai para perguntar.
const SHORT_SECS: f64 = 10.0;
/// Ir a outra máquina precisa ganhar pelo menos um décimo.
const WORTH: f64 = 0.9;
/// Palpite do envio até a primeira viagem medida.
const FIRST_SEND_SECS: f64 = 20.0;
/// A folga da espera prometida: a oferta é uma previsão.
const GRACE_SECS: f64 = 15.0;

/// O comando de agora: a chave dele e se houve filtro de teste.
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> { pub command: &'a str, pub filtered: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct Away {
    pub machine: String,
    /// Passou disto na fila de lá, o comando volta.
    pub max_wait_secs: u32,
    /// Os segundos lá e aqui. `None`: o comando ainda não tem medida.
    pub expected: Option<(f64, f64)>,
}

/// Por que o comando fica.
#[derive(Clone, Debug, PartialEq)]
pub enum Stay {
    Unmeasured,
    Short,
    /// Ele já gravou arquivos do projeto em outra máquina, e eles não voltam.
    Writes,
    /// Nenhuma outra pode, e o que cada uma disse.
    Nobody(String),
    Slower { machine: String, there: f64, here: f64 },
}

fn lasts(secs: f64) -> String { if secs < 120.0 { format!("{secs:.0} s") } else { format!("{:.0} min", secs / 60.0) } }

impl std::fmt::Display for Away {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.expected {
            Some((there, here)) => write!(f, "cerca de {} lá, {} aqui", lasts(there), lasts(here)),
            None => f.write_str("esta máquina está ocupada, e o comando ainda não tem medida"),
        }
    }
}

impl std::fmt::Display for Stay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unmeasured => f.write_str("esta máquina está livre, e o comando ainda não tem medida"),
            Self::Short => f.write_str("o comando é curto"),
            Self::Writes => f.write_str("o comando grava arquivos do projeto, que não voltam de outra máquina"),
            Self::Nobody(why) if why.is_empty() => f.write_str("não há outra máquina"),
            Self::Nobody(why) => write!(f, "nenhuma outra máquina pode agora ({why})"),
            Self::Slower { machine, there, here } => write!(f, "{machine} não compensa (cerca de {} lá, {} aqui)", lasts(*there), lasts(*here)),
        }
    }
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let half = values.len() / 2;
    let upper = *values.get(half)?;
    Some(if values.len() % 2 == 1 { upper } else { f64::midpoint(values[half - 1], upper) })
}

/// Serve de medida do tempo: verde, com a espera separada e sem instalação no meio.
fn clean(entry: &Entry) -> bool { green(entry) && entry.waited_secs.is_some() && entry.installed.is_empty() }

fn green(entry: &Entry) -> bool { (if entry.machine.is_empty() { entry.here } else { entry.there }) == Some(0) }

/// O que se sabe das últimas duas semanas. Casa é a máquina sem nome.
struct Past<'a> { recent: Vec<&'a Entry>, asked: Asked<'a> }

impl<'a> Past<'a> {
    fn new(history: &'a [Entry], asked: Asked<'a>, now: f64) -> Self {
        Self { recent: history.iter().filter(|entry| (0.0..=KEEP_SECS).contains(&(now - entry.at))).collect(), asked }
    }

    fn same(&self, entry: &Entry) -> bool { entry.command == self.asked.command && entry.filtered == self.asked.filtered }

    /// A mediana da máquina; sem amostra nela, a das outras. Só entra a rodada parecida enquanto houver escolha: `alike` vai
    /// da mais exigente para a menos.
    fn usual(&self, about: impl Fn(&Entry) -> bool, secs: impl Fn(&Entry) -> f64, machine: &str, alike: &[&dyn Fn(&Entry) -> bool]) -> Option<f64> {
        let of = |own: bool, alike: &dyn Fn(&Entry) -> bool| median(self.recent.iter()
            .filter(|entry| clean(entry) && about(entry) && (entry.machine == machine) == own && alike(entry)).map(|entry| secs(entry)).collect());
        alike.iter().copied().chain(std::iter::once(&(|_: &Entry| true) as &dyn Fn(&Entry) -> bool)).find_map(|alike| of(true, alike).or_else(|| of(false, alike)))
    }

    fn run(&self, machine: &str, warm: bool, empty: bool) -> Option<f64> {
        self.usual(|entry| self.same(entry), |entry| entry.ran_secs, machine, &[&|entry| entry.cold != warm && entry.empty == empty, &|entry| entry.cold != warm])
    }

    /// O envio não depende do comando: só a cópia nova recebe o código inteiro.
    fn send(&self, machine: &str, empty: bool) -> f64 {
        self.usual(|entry| !entry.machine.is_empty(), |entry| entry.sent_secs, machine, &[&|entry| entry.empty == empty]).unwrap_or(FIRST_SEND_SECS)
    }

    /// A parte das vezes em que o comando não sai verde na máquina, e por isso se repete em casa. As de casa contam: erro do
    /// código aparece em qualquer uma.
    fn repeats(&self, machine: &str) -> f64 {
        let ended: Vec<_> = self.recent.iter().filter(|entry| self.same(entry) && (entry.machine == machine || entry.machine.is_empty())
            && !matches!(entry.reason, Some(FailReason::Cancelled | FailReason::Busy))).collect();
        if ended.is_empty() { return 0.0; }
        ended.iter().filter(|entry| !green(entry)).count() as f64 / ended.len() as f64
    }

    /// Sem saber quanto falta, vale a espera de sempre em casa.
    fn home_wait(&self, home: &Slot) -> f64 {
        if home.now { return 0.0; }
        home.left_secs.or_else(|| median(self.recent.iter().filter(|entry| entry.machine.is_empty()).filter_map(|entry| entry.waited_secs).filter(|waited| *waited > 0.0).collect()))
            .unwrap_or(0.0)
    }
}

/// O comando que fica só pelo que já aconteceu com ele. O filtro de teste não conta para o que ele grava: na dúvida, fica.
pub fn settled(history: &[Entry], asked: Asked, now: f64) -> Option<Stay> {
    let past = Past::new(history, asked, now);
    if past.recent.iter().any(|entry| entry.command == asked.command && entry.reason == Some(FailReason::WroteFiles)) { return Some(Stay::Writes); }
    past.run("", true, false).is_some_and(|secs| secs < SHORT_SECS).then_some(Stay::Short)
}

/// O comando que fica sem precisar perguntar a ninguém. `now`: segundos desde 1970. `home`: se ele começaria na hora aqui.
pub fn stays(history: &[Entry], asked: Asked, now: f64, home: &Slot) -> Option<Stay> {
    settled(history, asked, now).or_else(|| (home.now && Past::new(history, asked, now).run("", true, false).is_none()).then_some(Stay::Unmeasured))
}

pub fn choose(history: &[Entry], asked: Asked, now: f64, home: &Slot, answers: &[Answer]) -> Result<Away, Stay> {
    if let Some(stay) = stays(history, asked, now, home) { return Err(stay); }
    let past = Past::new(history, asked, now);
    let able: Vec<(&str, &Offer, f64)> = answers.iter().filter_map(|answer| {
        let offer = answer.offer.as_ref().filter(|offer| offer.refused.is_none())?;
        Some((&*answer.machine, offer, if offer.slot.now { 0.0 } else { offer.slot.left_secs? }))
    }).collect();
    let away = |machine: &str, wait: f64, expected| Away { machine: machine.to_owned(), max_wait_secs: (wait + GRACE_SECS).ceil() as u32, expected };
    let nobody = || Stay::Nobody(answers.iter().map(why_not).collect::<Vec<_>>().join(", "));
    let Some(run_here) = past.run("", true, false) else {
        return able.iter().filter(|(_, offer, _)| offer.slot.now).max_by_key(|(_, offer, _)| offer.free_memory)
            .map(|(machine, _, wait)| away(machine, *wait, None)).ok_or_else(nobody);
    };
    let here = past.home_wait(home) + run_here;
    let total = |machine: &str, offer: &Offer, wait: f64| {
        Some(wait + past.send(machine, offer.empty) + past.run(machine, offer.warm, offer.empty)? + past.repeats(machine) * run_here)
    };
    let (machine, wait, there) = able.iter().filter_map(|(machine, offer, wait)| Some((*machine, *wait, total(machine, offer, *wait)?)))
        .min_by(|a, b| a.2.total_cmp(&b.2)).ok_or_else(nobody)?;
    if there > here * WORTH { return Err(Stay::Slower { machine: machine.to_owned(), there, here }); }
    Ok(away(machine, wait, Some((there, here))))
}

fn why_not(answer: &Answer) -> String {
    let machine = &answer.machine;
    match &answer.offer {
        None => format!("{machine} não respondeu"),
        Some(Offer { refused: Some(why), .. }) => format!("{machine} {why}"),
        Some(_) => format!("{machine} está ocupada"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Refused;

    const NOW: f64 = 1_700_000_000.0;
    const FREE: Slot = Slot { now: true, left_secs: Some(0.0) };
    const BUSY: Slot = Slot { now: false, left_secs: None };
    const K: Asked = Asked { command: "k", filtered: false };

    /// Uma rodada verde do comando `k`: em casa quando `machine` é vazio.
    fn ran(machine: &str, secs: f64) -> Entry {
        let (there, here) = if machine.is_empty() { (None, Some(0)) } else { (Some(0), None) };
        Entry { at: NOW - 60.0, machine: machine.into(), command: "k".into(), waited_secs: Some(0.0), ran_secs: secs, sent_secs: if machine.is_empty() { 0.0 } else { 10.0 }, there, here, ..Entry::default() }
    }
    fn offer(now: bool, left_secs: Option<f64>) -> Offer { Offer { refused: None, warm: true, empty: false, slot: Slot { now, left_secs }, free_memory: 1, reports_writes: true } }
    fn answer(machine: &str, offer: Offer) -> Answer { Answer { machine: machine.into(), offer: Some(offer) } }
    fn free(machine: &str) -> Answer { answer(machine, offer(true, Some(0.0))) }
    fn pick(history: &[Entry], home: &Slot, answers: &[Answer]) -> Result<Away, Stay> { choose(history, K, NOW, home, answers) }
    /// Os segundos lá e aqui, tenha ido ou ficado.
    fn sums(history: &[Entry], home: &Slot, answers: &[Answer]) -> (f64, f64) {
        match pick(history, home, answers) {
            Ok(Away { expected: Some(sums), .. }) => sums,
            Err(Stay::Slower { there, here, .. }) => (there, here),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn it_goes_to_who_ends_first_and_only_for_a_tenth_or_more() {
        let history = [ran("", 400.0), ran("a", 350.0), ran("b", 250.0), ran("c", 300.0)];
        let away = pick(&history, &FREE, &[free("a"), free("b"), free("c")]).unwrap();
        assert_eq!((away.machine.as_str(), away.max_wait_secs, away.expected), ("b", 15, Some((260.0, 400.0))));
        assert!(pick(&history, &FREE, &[free("a")]).is_ok(), "360 de 400 é um décimo");
        assert_eq!(pick(&[ran("", 399.0), ran("a", 350.0)], &FREE, &[free("a")]), Err(Stay::Slower { machine: "a".into(), there: 360.0, here: 399.0 }));
        // A fila de lá conta, e vira o prazo prometido.
        let queued = pick(&history, &FREE, &[answer("b", offer(false, Some(60.5)))]).unwrap();
        assert_eq!((queued.max_wait_secs, queued.expected), (76, Some((320.5, 400.0))));
        assert_eq!(pick(&history, &FREE, &[answer("b", offer(false, Some(60.0))), free("c")]).unwrap().machine, "c");
    }

    #[test]
    fn a_short_command_and_a_free_home_without_samples_ask_nobody() {
        assert_eq!(stays(&[], K, NOW, &FREE), Some(Stay::Unmeasured));
        assert_eq!(stays(&[], K, NOW, &BUSY), None);
        assert_eq!((stays(&[ran("", 9.9)], K, NOW, &BUSY), stays(&[ran("", 10.0)], K, NOW, &FREE)), (Some(Stay::Short), None));
        assert_eq!(pick(&[ran("", 9.9)], &BUSY, &[free("a")]), Err(Stay::Short));
    }

    #[test]
    fn without_any_sample_a_busy_home_sends_to_the_roomiest_with_a_slot() {
        let roomy = |memory: u64, now: bool| Offer { free_memory: memory, ..offer(now, Some(5.0)) };
        let away = pick(&[], &BUSY, &[answer("a", roomy(8, true)), answer("b", roomy(16, true)), answer("c", roomy(64, false))]).unwrap();
        assert_eq!((away.machine.as_str(), away.expected), ("b", None));
        assert!(matches!(pick(&[], &BUSY, &[answer("c", roomy(64, false))]), Err(Stay::Nobody(_))));
    }

    #[test]
    fn whoever_refuses_does_not_answer_or_does_not_know_when_is_out() {
        let answers = [answer("a", Offer::refusing(Refused::Battery)), Answer { machine: "b".into(), offer: None }, answer("c", offer(false, None))];
        let Err(stay) = pick(&[ran("", 400.0), ran("a", 1.0)], &BUSY, &answers) else { panic!("não devia sair") };
        assert_eq!(stay.to_string(), "nenhuma outra máquina pode agora (a está na bateria, b não respondeu, c está ocupada)");
        assert_eq!(pick(&[ran("", 400.0)], &FREE, &[]), Err(Stay::Nobody(String::new())));
    }

    #[test]
    fn a_machine_without_samples_uses_the_median_of_the_others() {
        let history = [ran("", 400.0), ran("b", 100.0), ran("c", 200.0), ran("c", 300.0)];
        assert_eq!(sums(&history, &FREE, &[free("a")]), (260.0, 400.0));
        assert_eq!(sums(&history[1..], &FREE, &[free("b")]), (110.0, 200.0), "casa também");
        // Sem viagem medida, o envio é palpite.
        assert_eq!(sums(&[ran("", 400.0)], &FREE, &[free("a")]), (420.0, 400.0));
    }

    #[test]
    fn only_recent_green_runs_with_the_wait_apart_enter_the_median() {
        let good = ran("a", 100.0);
        let bad = [
            Entry { at: NOW - KEEP_SECS - 1.0, ..ran("a", 1.0) },
            Entry { at: NOW + 1.0, ..ran("a", 1.0) },
            Entry { waited_secs: None, ..ran("a", 1.0) },
            Entry { installed: vec!["x".into()], ..ran("a", 1.0) },
            Entry { command: "outro".into(), ..ran("a", 1.0) },
            Entry { there: Some(101), reason: Some(FailReason::Cancelled), ..ran("a", 1.0) },
        ];
        let history: Vec<_> = bad.into_iter().chain([good, ran("", 400.0)]).collect();
        assert_eq!(sums(&history, &FREE, &[free("a")]), (110.0, 400.0));
    }

    #[test]
    fn a_filtered_test_does_not_make_the_whole_suite_look_short() {
        let some = Entry { filtered: true, ..ran("", 5.0) };
        let history = [some.clone(), some.clone(), some, ran("", 600.0)];
        let stays = |filtered: bool| stays(&history, Asked { filtered, ..K }, NOW, &BUSY);
        assert_eq!((stays(true), stays(false)), (Some(Stay::Short), None));
        assert_eq!(sums(&history, &FREE, &[free("a")]).1, 600.0);
    }

    #[test]
    fn a_new_copy_is_compared_with_new_copies() {
        let cold = Entry { cold: true, empty: true, sent_secs: 30.0, ..ran("a", 300.0) };
        let history = [ran("", 400.0), ran("a", 100.0), cold.clone()];
        let new = answer("a", Offer { warm: false, empty: true, ..offer(true, None) });
        assert_eq!((sums(&history, &FREE, &[new.clone()]).0, sums(&history, &FREE, &[free("a")]).0), (330.0, 110.0));
        assert_eq!(sums(&[ran("", 400.0), cold], &FREE, &[free("a")]).0, 430.0, "o tempo da fria não é o da quente: vale o de casa");
        assert_eq!(sums(&[ran("", 400.0), ran("b", 100.0)], &FREE, &[answer("b", Offer { warm: false, empty: true, ..offer(true, None) })]).0, 110.0);
    }

    #[test]
    fn a_command_new_to_a_ready_copy_is_neither_warm_nor_a_whole_send() {
        let created = Entry { command: "outro".into(), cold: true, empty: true, sent_secs: 180.0, ..ran("a", 20.0) };
        let first = Entry { cold: true, ..ran("a", 300.0) };
        let history = [ran("", 400.0), ran("a", 100.0), created, first];
        let ready = answer("a", Offer { warm: false, ..offer(true, None) });
        assert_eq!((sums(&history, &FREE, &[ready.clone()]).0, sums(&history, &FREE, &[free("a")]).0), (310.0, 110.0));
        // Só com a rodada de uma cópia nova, ela ainda diz mais que a quente.
        let whole = Entry { cold: true, empty: true, sent_secs: 180.0, ..ran("a", 300.0) };
        assert_eq!(sums(&[ran("", 400.0), ran("a", 100.0), whole], &FREE, &[ready]).0, 310.0);
    }

    #[test]
    fn a_red_run_costs_repeating_it_at_home() {
        let red = Entry { there: Some(101), here: Some(101), ..ran("a", 5.0) };
        let history = [ran("", 400.0), ran("a", 100.0), ran("a", 100.0), red.clone()];
        assert_eq!(sums(&history, &FREE, &[free("a")]), (210.0, 400.0));
        // A máquina que só falha deixa de ser escolhida; a ocupada e o cancelado não são falha.
        let broken = Entry { there: None, reason: Some(FailReason::NoTool), ..red.clone() };
        assert_eq!(sums(&[ran("", 400.0), ran("b", 100.0), broken], &FREE, &[free("a")]).0, 460.0);
        for reason in [FailReason::Busy, FailReason::Cancelled] {
            let ended = Entry { there: None, reason: Some(reason), ..red.clone() };
            assert_eq!(sums(&[ran("", 400.0), ran("a", 100.0), ended], &FREE, &[free("a")]).0, 110.0, "{reason:?}");
        }
    }

    #[test]
    fn a_command_that_wrote_files_there_stays_for_two_weeks() {
        let wrote = Entry { at: NOW - KEEP_SECS, there: None, here: Some(0), reason: Some(FailReason::WroteFiles), filtered: true, ..ran("a", 5.0) };
        let history = [ran("", 400.0), ran("b", 100.0), wrote];
        assert_eq!((stays(&history, K, NOW, &BUSY), pick(&history, &BUSY, &[free("b")])), (Some(Stay::Writes), Err(Stay::Writes)));
        assert_eq!(settled(&history, Asked { command: "outro", filtered: false }, NOW), None);
        assert!(choose(&history, K, NOW + 1.0, &FREE, &[free("b")]).is_ok());
    }

    #[test]
    fn a_sending_that_never_ended_counts_as_a_bad_run_of_that_machine() {
        let late = Entry { there: None, here: Some(0), reason: None, ..ran("a", 0.0) };
        assert_eq!(sums(&[ran("", 400.0), ran("b", 100.0), late], &FREE, &[free("a")]).0, 460.0);
    }

    #[test]
    fn the_wait_at_home_is_what_is_left_or_the_usual_one() {
        let waited = Entry { waited_secs: Some(200.0), ..ran("", 100.0) };
        let history = [waited, ran("", 100.0), ran("a", 100.0)];
        let here = |home: Slot| sums(&history, &home, &[free("a")]).1;
        assert_eq!((here(FREE), here(BUSY)), (100.0, 300.0));
        assert_eq!(here(Slot { left_secs: Some(50.0), ..BUSY }), 150.0);
    }

    #[test]
    fn the_reason_is_short() {
        let away = pick(&[ran("", 400.0), ran("a", 80.0)], &FREE, &[free("a")]).unwrap();
        assert_eq!(away.to_string(), "cerca de 90 s lá, 7 min aqui");
    }
}
