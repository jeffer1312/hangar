use super::*;
use std::sync::atomic::AtomicUsize;

fn at_noon() -> DateTime<Utc> { DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc) }

/// Roteiro: a rodada `n` falha o bloco Máquina quando `fails[n]`; o resto vem com um Servidor fixo.
struct Script { rounds: AtomicUsize, fails: Vec<bool> }

impl Script {
    fn new(fails: Vec<bool>) -> Arc<Self> { Arc::new(Self { rounds: AtomicUsize::new(0), fails }) }
    fn rounds(&self) -> usize { self.rounds.load(Ordering::SeqCst) }
}

fn server_block() -> ServerBlock {
    ServerBlock { version: "0.1.0.10824".into(), commit: None, pid: 7, started_at: "2026-11-17T10:00:00Z".into(), rss_bytes: 1,
        cpu_pct: None, rss_series: vec![], cpu_series: vec![], rss_avg_bytes: None, cpu_avg_pct: None }
}

impl Collect for Script {
    fn collect(&self, _due: Due) -> BoxFuture<'_, Reading> {
        let round = self.rounds.fetch_add(1, Ordering::SeqCst);
        let fail = self.fails.get(round).copied().unwrap_or(false);
        Box::pin(async move {
            Reading { package_version: Some("0.1.0.10824".into()), server: Some(Ok(Some(server_block()))),
                host: Some(if fail { Err("status_test_failed") } else { Ok(None) }), ..Reading::default() }
        })
    }
}

fn quiet() -> Report { Arc::new(|_, _| {}) }

async fn settle_tasks() {
    for _ in 0..20 { tokio::task::yield_now().await; }
}

#[tokio::test(start_paused = true)]
async fn status_hub_runs_only_while_someone_watches() {
    let hub = Arc::new(Hub::default());
    let script = Script::new(vec![true, true, true, false, true]);
    assert!(!hub.running(), "sem tela, sem produtor");

    let make = { let script = script.clone(); move || script as Arc<dyn Collect> };
    let mut first = hub.subscribe(make, quiet(), false);
    assert!(hub.running(), "liga com o primeiro assinante");
    assert!(first.first().await.is_some());
    let second = hub.subscribe(|| unreachable!("o produtor já está ligado"), quiet(), true);

    while script.rounds() < 5 { tokio::time::sleep(Duration::from_secs(1)).await; }
    assert_eq!(hub.reported.load(Ordering::Relaxed), 2, "três rodadas em falha são um episódio; a quinta abre outro");

    drop(first);
    settle_tasks().await;
    assert!(hub.running(), "ainda há uma tela aberta");
    drop(second);
    settle_tasks().await;
    assert!(hub.running(), "sem assinante, espera o prazo de graça");
    let idle_at = script.rounds();
    tokio::time::sleep(STOP_GRACE + Duration::from_secs(1)).await;
    settle_tasks().await;
    assert!(!hub.running(), "passado o prazo, para");
    assert_eq!(script.rounds(), idle_at, "no prazo de graça não coleta");
    let stopped_at = script.rounds();
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(script.rounds(), stopped_at, "parado não coleta");
    assert!(hub.tx.borrow().is_none(), "quem abrir depois não recebe o retrato antigo");

    let again = Script::new(vec![]);
    let mut back = hub.subscribe({ let again = again.clone(); move || again as Arc<dyn Collect> }, quiet(), false);
    assert!(back.first().await.is_some());
    assert!(hub.running() && again.rounds() >= 1, "quem abre depois religa");
}

/// Cada rodada lê a sessão "a" com a CPU igual ao número da rodada.
struct Counting(AtomicUsize);

impl Collect for Counting {
    fn collect(&self, _due: Due) -> BoxFuture<'_, Reading> {
        let round = self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Reading { sessions: Some(Ok(Some(sessions_with(&[("a", round as f64)])))), ..Reading::default() } })
    }
}

/// A série da sessão "a" no último retrato publicado.
fn series_of(subscription: &mut Subscription) -> Vec<f64> {
    let snapshot: StatusSnapshot = subscription.current().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
    snapshot.sessions.and_then(|s| s.items).and_then(|items| items.into_iter().next()).map(|a| a.cpu_series).unwrap_or_default()
}

#[tokio::test(start_paused = true)]
async fn status_hub_keeps_the_series_when_someone_comes_back_within_the_grace() {
    let hub = Arc::new(Hub::default());
    let script = Arc::new(Counting(AtomicUsize::new(0)));
    let mut first = hub.subscribe({ let script = script.clone(); move || script as Arc<dyn Collect> }, quiet(), true);
    while series_of(&mut first).len() < 2 { tokio::time::sleep(Duration::from_secs(1)).await; }
    drop(first);
    settle_tasks().await;
    assert!(hub.tx.borrow().is_none(), "no prazo de graça o retrato publicado não vale como atual");

    // A troca leve↔completo: solta e reassina antes do prazo.
    tokio::time::sleep(STOP_GRACE - Duration::from_secs(1)).await;
    assert!(hub.running(), "ainda no prazo de graça");
    let collected = script.0.load(Ordering::SeqCst);
    let mut back = hub.subscribe(|| unreachable!("o mesmo produtor continua"), quiet(), false);
    assert!(back.current().is_none(), "quem assina na graça não recebe o retrato antigo");
    let started = tokio::time::Instant::now();
    assert!(back.first().await.is_some());
    assert_eq!(started.elapsed(), Duration::ZERO, "quem assina acorda o produtor, que coleta na hora");
    assert_eq!(script.0.load(Ordering::SeqCst), collected + 1, "o primeiro retrato é de coleta nova");
    assert_eq!(series_of(&mut back), [0.0, 1.0, 2.0], "a série segue de onde estava");

    drop(back);
    settle_tasks().await;
    tokio::time::sleep(STOP_GRACE + Duration::from_secs(1)).await;
    settle_tasks().await;
    assert!(!hub.running() && hub.tx.borrow().is_none(), "sem ninguém depois do prazo, para");
}

#[tokio::test]
async fn status_snapshot_keeps_the_last_reading_and_drops_a_failing_block() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let host = Some(Ok(Some(hangar_api::status::HostBlock {
        mem_total: 1, mem_available: 1, swap_total: 0, swap_used: 0, load: None, cpus: 1,
        disk_home: hangar_api::status::DiskUse { used: 95, total: 100 }, disk_tmp: None,
        dir_hangar: hangar_api::status::DirSize { bytes: None, computing: true },
        dir_build_cache: hangar_api::status::DirSize { bytes: None, computing: true }, cpu_pct: None,
    })));
    parts.absorb(&hub, Reading { host, server: Some(Ok(Some(server_block()))), ..Reading::default() }, &quiet());
    let snapshot = parts.snapshot(at_noon());
    assert!(snapshot.host.is_some() && snapshot.server.is_some());
    assert_eq!(snapshot.attention.iter().map(|a| a.code.as_str()).collect::<Vec<_>>(), vec!["disk_full"]);

    parts.absorb(&hub, Reading::default(), &quiet());
    assert!(parts.snapshot(at_noon()).host.is_some(), "bloco não lido na rodada fica como estava");
    parts.absorb(&hub, Reading { host: Some(Err("status_test_failed")), ..Reading::default() }, &quiet());
    let snapshot = parts.snapshot(at_noon());
    assert!(snapshot.host.is_none() && snapshot.attention.is_empty(), "bloco que falha sai ausente, sem ponto inventado");
    assert!(snapshot.server.is_some());
}

fn sessions_with(items: &[(&str, f64)]) -> SessionsBlock {
    SessionsBlock { open: u32::try_from(items.len()).unwrap(), by_provider: vec![], by_process: vec![], dead: vec![], asleep: 0,
        queued: 0, oldest_queued_secs: None, items: Some(items.iter().map(|(name, cpu)| hangar_api::status::SessionUse {
            name: (*name).into(), provider: "claude".into(), headless: false, asleep: false, state: "idle".into(),
            rss_bytes: Some(1), cpu_pct: Some(*cpu), created_at: None, cpu_series: vec![] }).collect()) }
}

#[test]
fn status_series_take_one_point_per_session_round_and_a_closed_session_starts_over() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let host = || Some(Ok(Some(HostBlock { mem_total: 100, mem_available: 50, swap_total: 0, swap_used: 0, load: None, cpus: 1,
        disk_home: hangar_api::status::DiskUse { used: 1, total: 100 }, disk_tmp: None,
        dir_hangar: hangar_api::status::DirSize { bytes: None, computing: false },
        dir_build_cache: hangar_api::status::DirSize { bytes: None, computing: false }, cpu_pct: Some(10.0) })));
    let mut server = server_block();
    server.cpu_pct = Some(1.0);
    let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
    let round = |parts: &mut Parts, sessions: Option<&[(&str, f64)]>, secs: i64| {
        let reading = Reading { host: host(), server: Some(Ok(Some(server.clone()))), machine_cpu: Some(10.0),
            sessions: sessions.map(|list| Ok(Some(sessions_with(list)))), ..Reading::default() };
        parts.absorb(&hub, reading, &quiet());
        parts.snapshot(base + chrono::Duration::seconds(secs)).clone()
    };
    for (i, v) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() { round(&mut parts, Some(&[("a", v)]), i as i64 * 15); }
    let snap = round(&mut parts, None, 65);
    let items = snap.sessions.as_ref().and_then(|s| s.items.as_deref()).unwrap();
    assert_eq!(items[0].cpu_series, [1.0, 2.0, 3.0, 4.0], "a rodada sem sessões não acrescenta ponto");
    let pc = snap.pc.expect("faixas com máquina e sessões");
    assert_eq!(pc.cpu_history.iter().map(|p| p.ts.as_str()).collect::<Vec<_>>(),
        ["2026-12-04T12:00:00Z", "2026-12-04T12:00:15Z", "2026-12-04T12:00:30Z", "2026-12-04T12:00:45Z"]);
    assert_eq!((pc.cpu_history[0].hangar, pc.cpu_history[0].agents, pc.cpu_history[0].rest), (1.0, 0.0, 9.0));
    assert_eq!(pc.hangar_parts[0].cpu_series, [1.0; 4]);

    round(&mut parts, Some(&[("b", 9.0)]), 75);
    let snap = round(&mut parts, Some(&[("a", 5.0), ("b", 8.0)]), 90);
    let series: Vec<(&str, &[f64])> = snap.sessions.as_ref().and_then(|s| s.items.as_deref()).unwrap().iter()
        .map(|i| (i.name.as_str(), i.cpu_series.as_slice())).collect();
    assert_eq!(series, [("a", &[5.0][..]), ("b", &[9.0, 8.0][..])], "a sessão que sumiu volta sem a série velha");
}

fn host_with(cpu_pct: Option<f64>) -> HostBlock {
    HostBlock { mem_total: 100, mem_available: 50, swap_total: 0, swap_used: 0, load: None, cpus: 1,
        disk_home: hangar_api::status::DiskUse { used: 1, total: 100 }, disk_tmp: None,
        dir_hangar: hangar_api::status::DirSize { bytes: None, computing: false },
        dir_build_cache: hangar_api::status::DirSize { bytes: None, computing: false }, cpu_pct }
}

#[test]
fn status_session_series_do_not_need_the_host_and_a_band_point_needs_the_three_cpus() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
    // Sem máquina: sem faixas, mas a série da sessão anda.
    for (i, v) in [1.0, 2.0].into_iter().enumerate() {
        parts.absorb(&hub, Reading { sessions: Some(Ok(Some(sessions_with(&[("a", v)])))), ..Reading::default() }, &quiet());
        let snap = parts.snapshot(base + chrono::Duration::seconds(i as i64 * 15)).clone();
        assert!(snap.pc.is_none(), "sem máquina, sem faixas");
        assert_eq!(snap.sessions.unwrap().items.unwrap()[0].cpu_series, (1..=i + 1).map(|n| n as f64).collect::<Vec<_>>());
    }
    // Máquina sem CPU lida: o resto fica sem CPU e o ponto das faixas não entra.
    let mut server = server_block();
    server.cpu_pct = Some(1.0);
    parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(None)))), server: Some(Ok(Some(server))),
        sessions: Some(Ok(Some(sessions_with(&[("a", 3.0)])))), ..Reading::default() }, &quiet());
    let snap = parts.snapshot(base + chrono::Duration::seconds(30)).clone();
    let pc = snap.pc.expect("faixas com máquina e sessões");
    assert_eq!(pc.rest.cpu_pct, None);
    assert!(pc.cpu_history.is_empty(), "ponto de faixas só com as três CPUs");
    assert_eq!(pc.hangar_parts[0].cpu_series, [1.0], "a série da parte não depende das faixas");
    assert_eq!(snap.sessions.unwrap().items.unwrap()[0].cpu_series, [1.0, 2.0, 3.0]);
}

#[test]
fn status_machine_cpu_survives_a_round_without_it_and_falls_back_to_the_host() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let mut server = server_block();
    server.cpu_pct = Some(1.0);
    let at = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
    let mut rest = |sessions: Block<SessionsBlock>, machine_cpu: Option<f64>| {
        parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(10.0))))), server: Some(Ok(Some(server.clone()))),
            sessions: Some(sessions), machine_cpu, ..Reading::default() }, &quiet());
        parts.snapshot(at).pc.as_ref().and_then(|pc| pc.rest.cpu_pct)
    };
    let ok = || Ok(Some(sessions_with(&[("a", 0.0)])));
    assert_eq!(rest(ok(), None), Some(9.0), "sem leitura de processos, a CPU do host");
    assert_eq!(rest(Err("status_test_failed"), Some(30.0)), None, "lista fora: sem faixas, mas a CPU da máquina fica");
    assert_eq!(rest(ok(), None), Some(29.0), "rodada sem a CPU da máquina não apaga a última");
    assert_eq!(rest(ok(), Some(20.0)), Some(19.0));
}

#[test]
fn status_failed_sessions_reading_keeps_rest_top_and_helpers() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let helpers = || Some(Part { key: "helpers".into(), count: 2, rss_bytes: Some(5), cpu_pct: None, cpu_series: vec![] });
    parts.absorb(&hub, Reading { sessions: Some(Ok(Some(sessions_with(&[("a", 1.0)])))),
        rest_top: vec![NamedUse { name: "chrome".into(), rss_bytes: 9 }], helpers: helpers(), ..Reading::default() }, &quiet());
    parts.absorb(&hub, Reading { sessions: Some(Err("status_test_failed")), ..Reading::default() }, &quiet());
    assert_eq!(parts.rest_top.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["chrome"], "falha não apaga os programas de fora");
    assert_eq!(parts.helpers.as_ref().map(|p| p.key.as_str()), Some("helpers"), "falha não apaga os auxiliares");
    assert!(!parts.sessions_fresh, "falha não dá ponto às séries");
    parts.absorb(&hub, Reading { sessions: Some(Ok(Some(sessions_with(&[("a", 1.0)])))), ..Reading::default() }, &quiet());
    assert!(parts.rest_top.is_empty() && parts.helpers.is_none(), "leitura boa seguinte manda");
}

#[test]
fn status_new_cpu_values_keep_one_decimal() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let mut server = server_block();
    server.cpu_pct = Some(1.04);
    parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(10.06))))), server: Some(Ok(Some(server))), machine_cpu: Some(10.06),
        sessions: Some(Ok(Some(sessions_with(&[("a", 2.349)])))), ..Reading::default() }, &quiet());
    let snap = parts.snapshot(DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc)).clone();
    assert_eq!(snap.host.unwrap().cpu_pct, Some(10.1));
    let item = &snap.sessions.unwrap().items.unwrap()[0];
    assert_eq!((item.cpu_pct, item.cpu_series.as_slice()), (Some(2.3), &[2.3][..]));
    let pc = snap.pc.unwrap();
    assert_eq!((pc.hangar.cpu_pct, pc.rest.cpu_pct, pc.hangar_parts[0].cpu_pct), (Some(1.0), Some(9.0), Some(1.0)), "10,06 - 1,04");
    assert_eq!((pc.cpu_history[0].hangar, pc.cpu_history[0].rest), (1.0, 9.0));
}

#[test]
fn status_bands_take_the_machine_cpu_from_the_process_reading() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let mut server = server_block();
    server.cpu_pct = Some(1.0);
    let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
    parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(80.0))))), server: Some(Ok(Some(server.clone()))), machine_cpu: Some(10.0),
        sessions: Some(Ok(Some(sessions_with(&[("a", 2.0)])))), ..Reading::default() }, &quiet());
    let snap = parts.snapshot(base).clone();
    assert_eq!(snap.host.as_ref().and_then(|h| h.cpu_pct), Some(80.0), "o total da máquina mostrado segue a leitura rápida");
    assert_eq!(snap.pc.as_ref().and_then(|pc| pc.rest.cpu_pct), Some(9.0), "o resto desconta sobre a CPU da janela dos processos");
    // Rodada sem processos: a CPU da máquina dos processos fica, e nenhum ponto novo entra.
    parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(0.0))))), server: Some(Ok(Some(server))), ..Reading::default() }, &quiet());
    let pc = parts.snapshot(base + chrono::Duration::seconds(5)).pc.clone().expect("faixas");
    assert_eq!((pc.rest.cpu_pct, pc.cpu_history.len()), (Some(9.0), 1));
}

#[test]
fn status_memory_alert_names_only_a_program_read_while_memory_was_high() {
    let hub = Hub::default();
    let mut parts = Parts::default();
    let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
    let host = |available: u64| HostBlock { mem_available: available, ..host_with(Some(10.0)) };
    let top = |name: &str| vec![NamedUse { name: name.into(), rss_bytes: 7 }];
    let mut round = |n: i64, available: u64, programs: Option<Vec<NamedUse>>| {
        let processes = programs.is_some();
        parts.absorb(&hub, Reading { host: Some(Ok(Some(host(available)))), machine_cpu: Some(10.0), rest_top: programs.unwrap_or_default(),
            sessions: processes.then(|| Ok(Some(sessions_with(&[("a", 1.0)])))), ..Reading::default() }, &quiet());
        let snap = parts.snapshot(base + chrono::Duration::seconds(n * 5)).clone();
        let alert = snap.attention.iter().find(|a| a.code == "host_memory_full").map(|a| a.args.clone());
        (alert, snap.pc.map(|pc| pc.rest_top))
    };
    assert_eq!(round(0, 50, Some(top("chrome"))).0, None, "memória em 50 %: sem aviso");
    let (alert, shown) = round(1, 5, None);
    assert_eq!(alert, Some(vec!["95".to_owned(), String::new(), String::new()]), "o chrome foi lido antes da memória subir: sem nome");
    assert_eq!(shown, Some(top("chrome")), "o bloco continua mostrando a última leitura");
    assert_eq!(round(2, 5, Some(top("firefox"))).0, Some(vec!["95".to_owned(), "firefox".to_owned(), "7".to_owned()]));
    assert_eq!(round(3, 5, None).0.map(|args| args[1].clone()), Some("firefox".to_owned()), "lido com a memória alta, o nome fica");
}

#[test]
fn status_light_snapshot_leaves_out_the_long_series_and_keeps_the_sessions() {
    let mut snapshot: StatusSnapshot = serde_json::from_str(&std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-api/tests/fixtures/status.json")).unwrap()).unwrap();
    let frames = Frames::of(serde_json::to_string(&snapshot).unwrap(), &snapshot).unwrap();
    let full: StatusSnapshot = serde_json::from_str(&frames.pick(false)).unwrap();
    assert_eq!(full, snapshot, "o inteiro é o retrato como está");
    let light: StatusSnapshot = serde_json::from_str(&frames.pick(true)).unwrap();
    let pc = light.pc.as_ref().unwrap();
    assert!(pc.cpu_history.is_empty() && pc.hangar_parts.iter().all(|p| p.cpu_series.is_empty()));
    assert_eq!(pc.hangar_parts.len(), snapshot.pc.as_ref().unwrap().hangar_parts.len(), "as partes ficam, sem a série");
    assert_eq!(light.sessions, snapshot.sessions, "a série de 5 min das sessões fica: o popover usa");
    snapshot.pc = None;
    let frames = Frames::of(serde_json::to_string(&snapshot).unwrap(), &snapshot).unwrap();
    assert_eq!(frames.pick(true), frames.pick(false), "sem faixas, as duas versões são a mesma");

    let ask = |uri: &str| wants_light(&Request::builder().uri(uri).body(Body::empty()).unwrap());
    assert!(ask("/api/status?light=1") && ask("/api/status/events?token=x&light=1") && ask("/api/status?light=true"));
    assert!(!ask("/api/status") && !ask("/api/status?light=0") && !ask("/api/status?nolight=1"));
}

#[test]
fn status_created_at_is_the_newest_spec_of_the_name_and_an_unreadable_spec_is_flagged() {
    let dir = tempfile::tempdir().unwrap();
    let write = |file: &str, body: &str| std::fs::write(dir.path().join(file), body).unwrap();
    write("a1.json", r#"{"name": "a", "created_at": 1796385600.0}"#);
    write("a2.json", r#"{"name": "a", "created_at": 1796389200.5}"#);
    write("b.json", r#"{"name": "b"}"#);
    write("c.json.tmp", "{");
    assert_eq!(created_by_name(dir.path()), (HashMap::from([("a".to_owned(), "2026-12-04T13:00:00Z".to_owned())]), false));
    write("ruim.json", "{");
    assert!(created_by_name(dir.path()).1, "ilegível avisa e não derruba os outros");
    assert_eq!(created_by_name(&dir.path().join("nao-existe")), (HashMap::new(), false), "sem pasta, sem specs");
    assert_eq!(created_by_name(&dir.path().join("a1.json")), (HashMap::new(), true), "caminho que não abre como pasta é ilegível");
}

#[test]
fn status_peer_answered_by_this_machine_is_caught() {
    let body = json!({"machines": [{"id": "pc", "this_machine": true}, {"id": "notebook", "this_machine": false}]});
    assert!(answered_by(&body, "pc"), "o retrato desta máquina voltando pelo nome de outra");
    assert!(!answered_by(&body, "notebook"), "a outra máquina falando de si");
    assert!(!answered_by(&json!({}), "pc"), "servidor sem o bloco: sem como conferir, passa");
}

#[test]
fn status_peer_failure_says_unknown_machine_apart_from_unreachable() {
    use crate::groups::peers::PeerError;
    assert_eq!(peer_failed(Some(&PeerError::Unknown)).status(), StatusCode::NOT_FOUND);
    for error in [PeerError::Transport("prazo".into()), PeerError::Refused { status: 404, detail: json!({}) }] {
        assert_eq!(peer_failed(Some(&error)).status(), StatusCode::BAD_GATEWAY, "{error:?}");
    }
    assert_eq!(peer_failed(None).status(), StatusCode::BAD_GATEWAY, "corpo vazio não é retrato");
}

#[test]
fn lan_comes_from_the_probed_address() {
    for url in ["http://192.168.1.20:8765", "http://10.0.0.5:8765", "http://172.20.1.1", "http://169.254.3.4:8765",
        "http://[fd12::1]:8765", "http://notebook.local:8765"] {
        assert!(lan_address(url), "{url}");
    }
    for url in ["http://100.64.0.2:8765", "https://maquina.exemplo.ts.net", "https://casa.exemplo.hangar.dev.br",
        "http://127.0.0.1:8765", "http://8.8.8.8", "não é url"] {
        assert!(!lan_address(url), "{url}");
    }
}

#[test]
fn status_update_block_comes_from_the_update_screen_body() {
    let body = json!({"modo": "pacote", "canal": "latest", "versoes": {"repo": "0.1.0.10824", "backend": "0.1.0.10824"},
        "versao_legivel": {"repo": "0.1.0.10824", "backend": "0.1.0.10824", "remoto": "0.1.0.10833"},
        "atualizacao_disponivel": true,
        "estado": {"fase": "pronto", "ok": false, "etapa": "baixar", "ts": "2026-11-17T09:40:00-03:00"}});
    let checked = DateTime::parse_from_rfc3339("2026-11-17T14:11:05Z").unwrap().with_timezone(&Utc);
    assert_eq!(update_block(&body, Some(checked)), Some(UpdateBlock { channel: "latest".into(), installed: "0.1.0.10824".into(),
        available: Some("0.1.0.10833".into()), last_check: Some("2026-11-17T14:11:05Z".into()),
        last_result: Some(UpdateResult { ts: "2026-11-17T12:40:00Z".into(), ok: false, step: Some("baixar".into()) }) }));

    let running = json!({"canal": "latest", "versao_legivel": {"repo": "0.1.0.10824", "remoto": "0.1.0.10824"},
        "atualizacao_disponivel": false, "estado": {"fase": "rodando", "ok": null}});
    let block = update_block(&running, None).unwrap();
    assert_eq!((block.available, block.last_check, block.last_result), (None, None, None));

    // Sem saber se há versão nova, ou sem canal, o bloco falta em vez de dizer "nada novo" ou canal vazio.
    let mut unknown = running.clone();
    unknown.as_object_mut().unwrap().remove("atualizacao_disponivel");
    assert_eq!(update_block(&unknown, None), None);
    let mut no_channel = running.clone();
    no_channel.as_object_mut().unwrap().remove("canal");
    assert_eq!(update_block(&no_channel, None), None);
    // Índice fora do ar (pacote) ou checkout ilegível (desenvolvedor): nunca "versão mais recente".
    let mut index_down = running.clone();
    index_down["pre_voo"] = json!({"erro": "indice_indisponivel"});
    index_down["atualizacao_disponivel"] = true.into();
    index_down["versao_legivel"]["remoto"] = Value::Null;
    assert_eq!(update_block(&index_down, None), None);
    let mut not_repo = running.clone();
    not_repo["pre_voo"] = json!({"erro": "nao_e_repo"});
    assert_eq!(update_block(&not_repo, None), None);
    let mut no_number = running;
    no_number["atualizacao_disponivel"] = true.into();
    no_number["versao_legivel"]["remoto"] = Value::Null;
    assert_eq!(update_block(&no_number, None), None, "versão nova sem número");
}

#[test]
fn status_peers_without_an_address_are_left_out_and_disabled_ones_are_not_probed() {
    let book = json!({
        "vps": {"base_url": "https://vps.example/", "token": "t", "enabled": false},
        "casa": {"base_url": "http://100.64.0.2:8765", "token": "t", "label": "Casa"},
        "app-only": {"app": {}},
    });
    let peers = peer_entries(book.as_object().unwrap());
    let seen: Vec<(&str, &str, &str, bool)> = peers.iter().map(|p| (p.id.as_str(), p.label.as_str(), p.base_url.as_str(), p.enabled)).collect();
    assert_eq!(seen, vec![("casa", "Casa", "http://100.64.0.2:8765", true), ("vps", "vps", "https://vps.example", false)]);
}

fn pane(session: &str, pid: u32) -> crate::list::mux::Pane {
    crate::list::mux::Pane { session: session.into(), pid: Some(pid), ..Default::default() }
}

#[test]
fn status_sessions_fail_instead_of_undercounting() {
    let agent = |name: &str, read: Result<Option<u32>, ()>| (name.to_owned(), "claude".to_owned(), read);
    assert_eq!(terminal_roots(None, &[agent("a", Ok(Some(11)))]), Err("status_mux_unavailable"),
        "sem panes, nenhuma sessão com terminal entra");
    assert_eq!(terminal_roots(None, &[]), Ok(HashMap::new()), "só sessões sem terminal: os sidecars bastam");
    assert_eq!(terminal_roots(Some(&[pane("a", 10)]), &[agent("a", Ok(Some(11))), agent("b", Err(()))]),
        Err("status_agent_unread"), "um agente sem leitura derruba o bloco");

    let roots = terminal_roots(Some(&[pane("a", 10)]), &[agent("a", Ok(Some(11))), agent("b", Ok(None))]).unwrap();
    assert_eq!(roots["a"], vec![Root { pid: 10, group: None }, Root { pid: 11, group: Some(ProcessGroup::Claude) }],
        "o agente vem depois do pane");
    assert!(!roots.contains_key("b"), "sessão sem agente achado não inventa raiz");
}

#[test]
fn status_queue_age_only_counts_for_a_stopped_session() {
    let wait = QueueWait { waiting: 1, oldest_ts: Some(1_000.0) };
    let working = HashSet::from(["ocupada".to_owned()]);
    let queues = without_working_age(vec![("ocupada".into(), wait), ("parada".into(), wait)], &working);
    assert_eq!(queues, vec![QueueWait { waiting: 1, oldest_ts: None }, wait], "a mensagem conta, a idade não");

    let rows: Vec<SessionRow> = ["ocupada", "parada"].iter().map(|name| serde_json::from_value(json!({
        "name": name, "provider": "claude", "state": if *name == "ocupada" { "working" } else { "idle" }})).unwrap()).collect();
    struct Nothing;
    impl hangar_status::sessions::ProcessReading for Nothing {
        fn read(&self, _pid: u32) -> Option<hangar_status::sessions::ProcStat> { None }
    }
    let facts = hangar_status::sessions::Facts { rows: &rows, created: &HashMap::new(), pids: &HashMap::new(), tmux_server: None,
        children: &HashMap::new(), pools: &[], queues: &queues[..1], now: 1_000.0 + 3_600.0 };
    let (block, _) = hangar_status::sessions::sessions_block(&facts, &Nothing);
    assert_eq!((block.queued, block.oldest_queued_secs), (1, None), "rodada longa não acende fila parada");
}

#[tokio::test(start_paused = true)]
async fn status_events_send_the_snapshot_only_when_it_changes() {
    let hub = Arc::new(Hub::default());
    let frames = |json: &str| Some(Frames { full: Arc::from(json), light: Arc::from(json) });
    hub.tx.send_replace(frames("{\"a\":1}"));
    let subscription = Subscription { hub: hub.clone(), rx: hub.tx.subscribe(), light: false };
    let (tx, mut rx) = mpsc::channel::<Bytes>(64);
    let task = tokio::spawn(client_loop(subscription, tx));
    let statuses = |rx: &mut mpsc::Receiver<Bytes>| {
        let mut n = 0;
        while let Ok(frame) = rx.try_recv() { n += usize::from(String::from_utf8_lossy(&frame).contains("event: status")); }
        n
    };
    // Três pings e dois comentários depois, o mesmo retrato saiu uma vez só.
    tokio::time::sleep(Duration::from_secs(35)).await;
    assert_eq!(statuses(&mut rx), 1);
    hub.tx.send_replace(frames("{\"a\":2}"));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(statuses(&mut rx), 1, "a mudança sai");
    task.abort();
}

#[tokio::test]
async fn status_stuck_blocking_read_times_out_and_does_not_pile_up() {
    let busy = Arc::new(AtomicBool::new(false));
    let (unblock, wait) = std::sync::mpsc::channel::<()>();
    let stuck = bounded_blocking(&busy, Duration::from_millis(50), move || wait.recv().is_ok()).await;
    assert_eq!(stuck, Some(Err("status_read_timeout")), "presa, a rodada sai sem ela");
    assert_eq!(bounded_blocking(&busy, Duration::from_secs(5), || true).await, None, "não empilha outra");
    unblock.send(()).unwrap();
    // A leitura solta roda numa thread de bloqueio: cede a vez até ela baixar a marca, sem relógio.
    while busy.load(Ordering::Acquire) { tokio::task::yield_now().await; }
    assert_eq!(bounded_blocking(&busy, Duration::from_secs(5), || 7).await, Some(Ok(7)), "solta, volta a ler");
}

#[tokio::test]
async fn status_peer_version_ignores_an_oversized_health_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let big = format!("{{\"package_version\":\"0.1.0.1\",\"pad\":\"{}\"}}", "x".repeat(PEER_HEALTH_MAX));
    tokio::spawn(async move {
        for body in [big, "{\"package_version\":\"0.1.0.2\"}".to_owned()] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request).await;
            let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(body.as_bytes()).await;
        }
    });
    let base = format!("http://{address}");
    assert_eq!(peer_version(&base, "").await, None, "corpo acima do teto");
    assert_eq!(peer_version(&base, "").await.as_deref(), Some("0.1.0.2"));
}

#[test]
fn status_tmux_leftover_needs_two_rounds() {
    let s = |name: &str, created: &str| (name.to_owned(), created.to_owned());
    assert_eq!(confirmed_orphans(None, &[s("x", "100")]), None, "primeira rodada ainda não sabe");
    let previous = HashSet::from([s("x", "100"), s("y", "100"), s("w", "100"), s("n", "")]);
    assert_eq!(confirmed_orphans(Some(&previous), &[s("x", "100"), s("z", "100"), s("w", "200"), s("n", "")]),
        Some(vec!["x".to_owned()]), "outra sessão com o mesmo nome, ou sem hora, não confirma");
}

#[test]
fn status_diary_unreadable_is_a_failure_and_off_is_not() {
    let base = tempfile::tempdir().unwrap();
    assert_eq!(diary_readable(None, None), Err("status_diary_dir_unknown"));
    assert_eq!(diary_readable(None, Some(base.path())), Ok(()), "desligado");
    assert_eq!(diary_readable(Some(&base.path().join("ainda-nao-existe")), Some(base.path())), Ok(()));
    let file = base.path().join("arquivo");
    std::fs::write(&file, b"").unwrap();
    assert_eq!(diary_readable(Some(&file), Some(base.path())), Err("status_diary_unreadable"), "pasta que não abre");
}

fn route_state(script: Arc<Script>) -> Arc<AppState> {
    let mut state = AppState::new(crate::config::Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        internal_secret: "fixture-internal".into(),
        auth_token: "fixture-owner".into(),
        log_path: None,
        trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
    });
    state.status = Arc::new(Status::with_collector(Arc::new(move |_: Arc<AppState>| script.clone() as Arc<dyn Collect>)));
    Arc::new(state)
}

fn get(path: &str, token: Option<&str>) -> Request {
    let mut builder = Request::builder().uri(path);
    if let Some(token) = token { builder = builder.header("authorization", format!("Bearer {token}")); }
    builder.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn status_route_owner_gets_c1_guest_is_refused_and_failure_is_reported_once() {
    let st = route_state(Script::new(vec![true, true, true]));
    let peer: SocketAddr = "127.0.0.1:0".parse().unwrap();

    let response = snapshot(State(st.clone()), ConnectInfo(peer), get("/api/status", Some("fixture-owner"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let raw = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let parsed: StatusSnapshot = serde_json::from_slice(&raw).expect("o corpo é o contrato C1");
    assert!(parsed.server.is_some(), "bloco lido sai");
    assert!(parsed.host.is_none(), "bloco que falha sai ausente");
    assert_eq!(st.status.hub.reported.load(Ordering::Relaxed), 1);

    let again = snapshot(State(st.clone()), ConnectInfo(peer), get("/api/status", Some("fixture-owner"))).await;
    assert_eq!(again.status(), StatusCode::OK);
    assert_eq!(st.status.hub.reported.load(Ordering::Relaxed), 1, "a mesma falha não vai ao diário de novo");

    let mut guest = get("/api/status", Some("guest-token"));
    guest.extensions_mut().insert(crate::share::caller::Caller::Guest(Arc::new(crate::share::caller::GuestGrant {
        token: "guest-token".into(), token_hash: String::new(), sessions: HashMap::new(), pair_roots: vec![], invite: true })));
    let refused = snapshot(State(st.clone()), ConnectInfo(peer), guest).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let raw = axum::body::to_bytes(refused.into_body(), usize::MAX).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap()["detail"]["code"], "status_owner_only");

    let mut guest_events = get("/api/status/events", Some("guest-token"));
    guest_events.extensions_mut().insert(crate::share::caller::Caller::Guest(Arc::new(crate::share::caller::GuestGrant {
        token: "guest-token".into(), token_hash: String::new(), sessions: HashMap::new(), pair_roots: vec![], invite: false })));
    assert_eq!(events(State(st.clone()), ConnectInfo(peer), guest_events).await.status(), StatusCode::FORBIDDEN);

    let anonymous = snapshot(State(st), ConnectInfo(peer), get("/api/status", None)).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn status_sidecar_roots_give_a_shared_codex_pool_to_no_single_session() {
    let hangar = tempfile::tempdir().unwrap();
    let (codex, claude) = (hangar.path().join("codex-sessions"), hangar.path().join("claude-headless"));
    std::fs::create_dir_all(&codex).unwrap();
    std::fs::create_dir_all(&claude).unwrap();
    let pooled = |name: &str, key: &str| json!({"name": name, "key": key, "headless": true, "app_pid": null,
        "cano": {"pid": 500, "shared_pool": "pool-a"}}).to_string();
    std::fs::write(codex.join("a.json"), pooled("a", "ka")).unwrap();
    std::fs::write(codex.join("b.json"), pooled("b", "kb")).unwrap();
    std::fs::write(claude.join("c.json"), json!({"name": "c", "key": "kc", "headless": true, "cano": {"pid": 600}, "agent_pid": 601}).to_string()).unwrap();
    let (mut roots, mut bound, mut pools) = (HashMap::new(), HashSet::new(), HashMap::new());
    sidecar_roots(hangar.path(), &mut roots, &mut bound, &mut pools);

    assert!(["a", "b"].iter().all(|name| roots.get(*name).is_none_or(Vec::is_empty)), "o cano do pool não é raiz de sessão: {roots:?}");
    let sessions = HashMap::from([("ka".to_owned(), "a".to_owned()), ("kb".to_owned(), "b".to_owned())]);
    assert_eq!(pools.into_values().collect::<Vec<_>>(), [SharedPool { cano: 500, sessions }]);
    assert_eq!(roots["c"], [Root { pid: 600, group: Some(ProcessGroup::Cano) }, Root { pid: 601, group: Some(ProcessGroup::Claude) }],
        "o cano próprio do Claude segue raiz da sessão");
    assert_eq!(bound, HashSet::from([500, 600]), "os dois canos têm dono");
}

#[cfg(target_os = "linux")]
#[test]
fn the_process_reading_lists_processes_without_their_threads() {
    let (stop, wait) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        let _ = wait.recv();
    });
    let mut system = sysinfo::System::new();
    refresh(&mut system);
    let threads: Vec<u32> = std::fs::read_dir("/proc/self/task").unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().parse().unwrap())
        .filter(|tid| *tid != std::process::id()).collect();
    stop.send(()).unwrap();
    worker.join().unwrap();
    assert!(!threads.is_empty());
    assert!(system.process(sysinfo::Pid::from_u32(std::process::id())).is_some());
    assert!(threads.iter().all(|tid| system.process(sysinfo::Pid::from_u32(*tid)).is_none()));
}
