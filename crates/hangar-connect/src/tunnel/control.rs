//! Sessão de controle com o `frps`: login, batimento e proxies, refeita a cada queda como no `frpc`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, sleep_until, timeout, Instant, MissedTickBehavior};

use super::codec::{self, CloseProxy, Decoder, Login, Msg, NewProxy, Ping};
use super::crypto::{self, CryptoReader, CryptoWriter, KEY_LEN};
use super::transport::{Mux, MuxStream, Opener};
use super::{Site, TunnelConfig, TunnelState};

pub const FRP_VERSION: &str = "0.71.0";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(10);
/// Sem nenhum byte por este tempo a rede caiu calada.
const SILENCE_DEADLINE: Duration = Duration::from_secs(30);
/// Com bytes chegando, o Pong pode só estar preso atrás de uma transferência grande: prazo folgado.
const PONG_DEADLINE: Duration = Duration::from_secs(90);
const PROXY_ANSWER: Duration = Duration::from_secs(20);
const PROXY_RETRY: Duration = Duration::from_secs(30);
const BACKOFF_FIRST: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(20);
/// Teto da espera com a rede ou a VPS fora: ninguém recusou nada, só falta voltar.
const REDIAL_MAX: Duration = Duration::from_secs(5);

/// Pedido de conexão de trabalho, com a sessão em que ele chegou.
pub struct WorkRequest {
    pub opener: Opener,
    pub run_id: String,
}

type ControlReader = Decoder<CryptoReader<ReadHalf<MuxStream>>>;
type ControlWriter = CryptoWriter<WriteHalf<MuxStream>>;

enum Ended {
    Stopped,
    Refused(String),
    /// Ninguém respondeu do outro lado (`TransportError::is_outage`).
    Unreachable(String),
    /// `healthy`: a sessão chegou a receber um Pong sem erro.
    Down { cause: String, healthy: bool },
}

impl Ended {
    fn down(cause: impl Into<String>) -> Self {
        Self::Down { cause: cause.into(), healthy: false }
    }
}

pub(super) async fn run(
    config: TunnelConfig,
    state: watch::Sender<TunnelState>,
    mut sites: watch::Receiver<Vec<Site>>,
    mut stop: watch::Receiver<bool>,
    work: mpsc::UnboundedSender<WorkRequest>,
) {
    let key = crypto::channel_key(&config.token);
    let mut run_id = String::new();
    let mut backoff = BACKOFF_FIRST;
    // Conta à parte: o tempo sem rede não alonga a espera de quem depois é recusado, nem a zera.
    let mut redial = BACKOFF_FIRST;
    loop {
        // A cópia vê o pedido de parada durante a sessão; a original, também na conexão e no login.
        let mut session_stop = stop.clone();
        let ended = tokio::select! {
            ended = session(&config, &key, &mut run_id, &state, &mut sites, &mut session_stop, &work) => ended,
            () = stopped(&mut stop) => Ended::Stopped,
        };
        let unreachable = matches!(ended, Ended::Unreachable(_));
        let next = match ended {
            Ended::Stopped => return,
            Ended::Refused(reason) => TunnelState::LoginRefused { reason },
            Ended::Unreachable(cause) => TunnelState::Down { cause },
            Ended::Down { cause, healthy } => {
                if healthy {
                    backoff = BACKOFF_FIRST;
                }
                TunnelState::Down { cause }
            }
        };
        let wait = if unreachable {
            // Faixa larga: depois de uma queda da VPS todas as máquinas estão neste ponto.
            let wait = jitter(redial, 0.5, 1.0);
            redial = (redial * 2).min(REDIAL_MAX);
            wait
        } else {
            let wait = jitter(backoff, 0.9, 1.1);
            backoff = (backoff * 2).min(BACKOFF_MAX);
            redial = BACKOFF_FIRST;
            wait
        };
        // Só a mudança vira aviso: um computador horas sem rede repetiria a linha a cada tentativa.
        if *state.borrow() == next {
            tracing::debug!(state = ?next, "túnel do Connect segue fora; nova tentativa");
        } else {
            tracing::warn!(state = ?next, "túnel do Connect fora; nova tentativa");
        }
        state.send_replace(next);
        tokio::select! {
            () = sleep(wait) => {}
            () = stopped(&mut stop) => return,
        }
    }
}

async fn session(
    config: &TunnelConfig,
    key: &[u8; KEY_LEN],
    run_id: &mut String,
    state: &watch::Sender<TunnelState>,
    sites: &mut watch::Receiver<Vec<Site>>,
    stop: &mut watch::Receiver<bool>,
    work: &mpsc::UnboundedSender<WorkRequest>,
) -> Ended {
    let mux = match config.dialer.dial().await {
        Ok(mux) => mux,
        Err(e) if e.is_outage() => return Ended::Unreachable(e.to_string()),
        Err(e) => return Ended::down(e.to_string()),
    };
    // Soltar o `Mux` fecha a conexão; esperar o GoAway não adianta, o `frps` não responde a ele.
    let (reader, writer) = match login(config, key, run_id, &mux).await {
        Ok(channel) => channel,
        Err(ended) => return ended,
    };
    let mut control = Control {
        mux: &mux,
        writer,
        run_id: run_id.as_str(),
        proxies: BTreeMap::new(),
        owed: BTreeMap::new(),
        stale: BTreeMap::new(),
        state,
        ponged: false,
    };
    // Só o Pong sem erro prova a sessão: com o plugin recusando o batimento o login ainda passa, e
    // zerar a espera aí refaria o login a cada segundo.
    let ended = tokio::select! {
        ended = control.serve(reader, sites, stop, work) => ended,
        // Fora do `serve`: um envio preso não pode segurar este prazo.
        () = mux.silent_for(SILENCE_DEADLINE) => Ended::down("nada chegou do servidor do túnel em 30 s"),
    };
    match ended {
        Ended::Down { cause, .. } => Ended::Down { cause, healthy: control.ponged },
        other => other,
    }
}

/// Login em claro no primeiro stream; a cifra começa logo depois do LoginResp.
async fn login(
    config: &TunnelConfig,
    key: &[u8; KEY_LEN],
    run_id: &mut String,
    mux: &Mux,
) -> Result<(ControlReader, ControlWriter), Ended> {
    let stream = match timeout(LOGIN_TIMEOUT, mux.open_stream()).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => return Err(Ended::down(e.to_string())),
        Err(_) => return Err(Ended::down("o servidor do túnel não abriu o canal de controle a tempo")),
    };
    let (read, mut write) = tokio::io::split(stream);
    let timestamp = hangar_core::clock::wall_now() as i64;
    // Nomes do Go, que o `frps` e o plugin esperam.
    let (go_os, go_arch) = crate::binaries::go_platform();
    let login = Login {
        version: FRP_VERSION.to_owned(),
        hostname: config.hostname.clone(),
        os: go_os.to_owned(),
        arch: go_arch.to_owned(),
        privilege_key: crypto::privilege_key(&config.token, timestamp),
        timestamp,
        run_id: run_id.clone(),
        metas: BTreeMap::from([("key".to_owned(), config.machine_key.clone())]),
        pool_count: 1,
        ..Login::default()
    };
    send(&mut write, &Msg::Login(login)).await.map_err(Ended::down)?;
    let mut decoder = Decoder::new(read);
    let resp = match timeout(LOGIN_TIMEOUT, decoder.next()).await {
        Ok(Ok(Some(Msg::LoginResp(resp)))) => resp,
        Ok(Ok(Some(_))) => return Err(Ended::down("o servidor do túnel respondeu o login com outra mensagem")),
        Ok(Ok(None)) => return Err(Ended::down("o servidor do túnel fechou a conexão sem responder ao login")),
        Ok(Err(e)) => return Err(Ended::down(e.to_string())),
        Err(_) => return Err(Ended::down("o servidor do túnel não respondeu ao login em 10 s")),
    };
    if !resp.error.is_empty() {
        return Err(Ended::Refused(resp.error));
    }
    *run_id = resp.run_id;
    let reader = Decoder::new(CryptoReader::new(decoder.into_inner(), key));
    let writer = CryptoWriter::new(write, key).map_err(|e| Ended::down(e.to_string()))?;
    Ok((reader, writer))
}

enum Proxy {
    /// Mandado; sem resposta até `resend`, vai de novo. `refused` guarda a recusa anterior para o
    /// estado não piscar de volta a logado.
    Waiting { resend: Instant, refused: Option<String> },
    Up,
    Refused { retry: Instant, reason: String },
}

impl Proxy {
    fn due(&self) -> Option<Instant> {
        match self {
            Self::Waiting { resend: at, .. } | Self::Refused { retry: at, .. } => Some(*at),
            Self::Up => None,
        }
    }
}

struct Control<'a> {
    mux: &'a Mux,
    writer: ControlWriter,
    run_id: &'a str,
    proxies: BTreeMap<String, Proxy>,
    /// NewProxy ainda sem resposta, por nome: o `frps` responde a cada um, na ordem em que chegaram.
    owed: BTreeMap<String, u32>,
    /// Das respostas devidas, as de um registro já removido: chegam antes das do registro novo de
    /// mesmo nome e não valem para ele.
    stale: BTreeMap<String, u32>,
    state: &'a watch::Sender<TunnelState>,
    ponged: bool,
}

impl Control<'_> {
    async fn serve(
        &mut self,
        mut reader: ControlReader,
        sites: &mut watch::Receiver<Vec<Site>>,
        stop: &mut watch::Receiver<bool>,
        work: &mpsc::UnboundedSender<WorkRequest>,
    ) -> Ended {
        // Logado antes de qualquer proxy: o Caddy pode subir enquanto o `frps` responde.
        self.publish_state();
        let wanted = sites.borrow_and_update().clone();
        if let Err(cause) = self.apply_sites(&wanted).await {
            return Ended::down(cause);
        }
        let mut ping = tokio::time::interval(PING_EVERY);
        ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut last_pong = Instant::now();
        loop {
            let due = self.proxies.values().filter_map(Proxy::due).min();
            let step = tokio::select! {
                msg = reader.next() => match msg {
                    Ok(Some(msg)) => self.on_message(msg, &mut last_pong, work).await,
                    Ok(None) => Err("o servidor do túnel fechou o canal de controle".to_owned()),
                    Err(e) => Err(e.to_string()),
                },
                _ = ping.tick() => self.send(&Msg::Ping(Ping::default())).await,
                () = sleep_until(last_pong + PONG_DEADLINE) => {
                    Err("o servidor do túnel parou de responder ao batimento".to_owned())
                }
                () = wait_until(due) => self.resend_due().await,
                changed = sites.changed() => match changed {
                    Ok(()) => {
                        let wanted = sites.borrow_and_update().clone();
                        self.apply_sites(&wanted).await
                    }
                    // Só some junto com o `TunnelHandle`, que também aborta esta tarefa.
                    Err(_) => return Ended::Stopped,
                },
                cause = self.mux.closed() => Err(cause),
                () = stopped(stop) => return Ended::Stopped,
            };
            if let Err(cause) = step {
                return Ended::down(cause);
            }
        }
    }

    async fn on_message(
        &mut self,
        msg: Msg,
        last_pong: &mut Instant,
        work: &mpsc::UnboundedSender<WorkRequest>,
    ) -> Result<(), String> {
        match msg {
            Msg::ReqWorkConn(_) => {
                let _ = work.send(WorkRequest { opener: self.mux.opener(), run_id: self.run_id.to_owned() });
            }
            Msg::NewProxyResp(resp) => {
                take_one(&mut self.owed, &resp.proxy_name);
                if take_one(&mut self.stale, &resp.proxy_name) {
                    return Ok(());
                }
                // Só vale com resposta pendente, como no `frpc`: a do reenvio, chegando com o proxy
                // já no ar, é "already exists". O sucesso atrasado vale também sobre a recusa de um
                // envio anterior: o proxy está registrado no `frps`.
                let pending = |p: &&mut Proxy| match p {
                    Proxy::Waiting { .. } => true,
                    Proxy::Refused { .. } => resp.error.is_empty(),
                    Proxy::Up => false,
                };
                let Some(proxy) = self.proxies.get_mut(&resp.proxy_name).filter(pending) else {
                    return Ok(());
                };
                *proxy = if resp.error.is_empty() {
                    Proxy::Up
                } else {
                    tracing::warn!(host = %resp.proxy_name, reason = %resp.error, "frps recusou o proxy");
                    Proxy::Refused { retry: Instant::now() + PROXY_RETRY, reason: resp.error }
                };
                self.publish_state();
            }
            // Recusa do plugin (conta vencida, máquina removida): o `frpc` também fecha e refaz o login.
            Msg::Pong(pong) if !pong.error.is_empty() => return Err(pong.error),
            Msg::Pong(_) => {
                *last_pong = Instant::now();
                self.ponged = true;
            }
            _ => {}
        }
        Ok(())
    }

    async fn apply_sites(&mut self, sites: &[Site]) -> Result<(), String> {
        let wanted = hosts(sites);
        let gone: Vec<String> = self.proxies.keys().filter(|host| !wanted.contains(*host)).cloned().collect();
        for host in gone {
            self.proxies.remove(&host);
            if let Some(owed) = self.owed.get(&host) {
                self.stale.insert(host.clone(), *owed);
            }
            self.send(&Msg::CloseProxy(CloseProxy { proxy_name: host })).await?;
        }
        for host in wanted {
            if !self.proxies.contains_key(&host) {
                self.open_proxy(host).await?;
            }
        }
        self.publish_state();
        Ok(())
    }

    async fn resend_due(&mut self) -> Result<(), String> {
        let now = Instant::now();
        let due: Vec<String> =
            self.proxies.iter().filter(|(_, proxy)| proxy.due().is_some_and(|at| at <= now)).map(|(host, _)| host.clone()).collect();
        for host in due {
            self.open_proxy(host).await?;
        }
        Ok(())
    }

    async fn open_proxy(&mut self, host: String) -> Result<(), String> {
        let msg = Msg::NewProxy(NewProxy {
            proxy_name: host.clone(),
            proxy_type: "https".to_owned(),
            custom_domains: vec![host.clone()],
            ..NewProxy::default()
        });
        self.send(&msg).await?;
        *self.owed.entry(host.clone()).or_default() += 1;
        let refused = match self.proxies.remove(&host) {
            Some(Proxy::Refused { reason, .. }) => Some(reason),
            Some(Proxy::Waiting { refused, .. }) => refused,
            Some(Proxy::Up) | None => None,
        };
        self.proxies.insert(host, Proxy::Waiting { resend: Instant::now() + PROXY_ANSWER, refused });
        Ok(())
    }

    /// Logado, ou todas as recusas de proxy ainda de pé: cada site publicado precisa ver a sua. Os proxies aceitos vão
    /// junto: o supervisor só dá o site do dono por pronto com o dele aceito.
    fn publish_state(&self) {
        let refused: BTreeMap<String, String> = self
            .proxies
            .iter()
            .filter_map(|(host, proxy)| match proxy {
                Proxy::Refused { reason, .. } | Proxy::Waiting { refused: Some(reason), .. } => Some((host.clone(), reason.clone())),
                _ => None,
            })
            .collect();
        let up = self.proxies.iter().filter(|(_, proxy)| matches!(proxy, Proxy::Up)).map(|(host, _)| host.clone()).collect();
        let next = if refused.is_empty() { TunnelState::LoggedIn { up } } else { TunnelState::ProxyRefused { refused, up } };
        self.state.send_if_modified(|state| {
            let changed = *state != next;
            *state = next;
            changed
        });
    }

    async fn send(&mut self, msg: &Msg) -> Result<(), String> {
        send(&mut self.writer, msg).await
    }
}

/// Cada mensagem sai inteira: o `CryptoWriter` só entrega o que recebeu no `flush`.
async fn send<W: AsyncWrite + Unpin>(writer: &mut W, msg: &Msg) -> Result<(), String> {
    let bytes = codec::encode(msg);
    let written = timeout(SEND_TIMEOUT, async {
        writer.write_all(&bytes).await?;
        writer.flush().await
    });
    match written.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("envio ao servidor do túnel falhou: {e}")),
        Err(_) => Err("o servidor do túnel não aceitou a mensagem a tempo".to_owned()),
    }
}

/// Sem o `Ref` do `watch`, que não é `Send`, no resultado do `select!`.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

pub(super) async fn wait_until(due: Option<Instant>) {
    match due {
        Some(at) => sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Desconta um do nome; `false` se não havia nenhum.
fn take_one(counts: &mut BTreeMap<String, u32>, name: &str) -> bool {
    let Some(count) = counts.get_mut(name) else { return false };
    *count -= 1;
    if *count == 0 {
        counts.remove(name);
    }
    true
}

fn hosts(sites: &[Site]) -> BTreeSet<String> {
    sites.iter().map(|site| site.host.clone()).collect()
}

/// Sorteia a espera entre `from` e `to` vezes `delay`, para as máquinas que caíram juntas não voltarem
/// todas no mesmo instante.
fn jitter(delay: Duration, from: f64, to: f64) -> Duration {
    let mut bytes = [0u8; 2];
    let _ = SystemRandom::new().fill(&mut bytes);
    let unit = f64::from(u16::from_le_bytes(bytes)) / f64::from(u16::MAX);
    delay.mul_f64(from + (to - from) * unit)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use tokio::time::{timeout, Instant};

    use super::super::codec::{CloseProxy, Login, NewProxy, ReqWorkConn};
    use super::super::fake_frps::{FakeFrps, Seen};
    use super::super::transport::TransportError;
    use super::super::{Dialer, Site, Tunnel, TunnelConfig, TunnelHandle, TunnelState};
    use super::*;

    const TOKEN: &str = "token-de-teste-123456";
    const KEY: &str = "chave-da-maquina-123456";
    /// Teto no relógio parado: bem acima de qualquer espera do controle, só estoura se travar.
    const CEILING: Duration = Duration::from_secs(300);

    fn site(host: &str) -> Site {
        Site { host: host.to_owned() }
    }

    fn start(fake: &FakeFrps, sites: &[&str]) -> TunnelHandle {
        Tunnel::start(TunnelConfig {
            dialer: fake.dialer(),
            token: TOKEN.to_owned(),
            machine_key: KEY.to_owned(),
            hostname: "pc-de-teste".to_owned(),
            sites: sites.iter().map(|host| site(host)).collect(),
        })
    }

    async fn wait_state(handle: &TunnelHandle, want: impl Fn(&TunnelState) -> bool) -> TunnelState {
        let mut events = handle.events();
        let got = timeout(CEILING, events.wait_for(|state| want(state))).await;
        got.expect("o estado esperado não chegou").unwrap().clone()
    }

    async fn next(fake: &mut FakeFrps) -> Seen {
        timeout(CEILING, fake.next()).await.expect("o frps falso não recebeu nada")
    }

    async fn next_login(fake: &mut FakeFrps) -> Login {
        loop {
            if let Seen::Login(login) = next(fake).await {
                return login;
            }
        }
    }

    fn new_proxy(host: &str) -> Seen {
        Seen::Msg(Msg::NewProxy(NewProxy {
            proxy_name: host.to_owned(),
            proxy_type: "https".to_owned(),
            custom_domains: vec![host.to_owned()],
            ..Default::default()
        }))
    }

    #[tokio::test(start_paused = true)]
    async fn accepted_login_becomes_logged_in() {
        let mut fake = FakeFrps::new(TOKEN);
        let handle = start(&fake, &[]);
        let login = next_login(&mut fake).await;
        assert_eq!(wait_state(&handle, |s| *s != TunnelState::Connecting).await, logged_in(&[]));
        assert_eq!(login.version, "0.71.0");
        assert_eq!(login.hostname, "pc-de-teste");
        assert!(["linux", "windows", "darwin"].contains(&login.os.as_str()), "{}", login.os);
        assert!(["amd64", "arm64"].contains(&login.arch.as_str()), "{}", login.arch);
        assert_eq!(login.run_id, "");
        assert_eq!(login.metas, BTreeMap::from([("key".to_owned(), KEY.to_owned())]));
        assert_eq!(login.pool_count, 1);
        assert!(login.timestamp > 0);
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn refused_login_becomes_login_refused_with_the_reason() {
        let fake = FakeFrps::new(TOKEN);
        fake.refuse_login(Some("conta vencida"));
        let handle = start(&fake, &[]);
        let state = wait_state(&handle, |s| *s != TunnelState::Connecting).await;
        assert_eq!(state, TunnelState::LoginRefused { reason: "conta vencida".to_owned() });
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn wrong_token_is_refused_by_frps() {
        let fake = FakeFrps::new("outro-token-do-servidor");
        let handle = start(&fake, &[]);
        let state = wait_state(&handle, |s| *s != TunnelState::Connecting).await;
        assert!(matches!(&state, TunnelState::LoginRefused { reason } if reason.contains("token")), "{state:?}");
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn second_login_sends_the_first_run_id() {
        let mut fake = FakeFrps::new(TOKEN);
        let handle = start(&fake, &[]);
        assert_eq!(next_login(&mut fake).await.run_id, "");
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;
        assert!(fake.disconnect());
        assert!(matches!(wait_state(&handle, |s| matches!(s, TunnelState::Down { .. })).await, TunnelState::Down { .. }));
        assert_eq!(next_login(&mut fake).await.run_id, "run-1");
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn unanswered_new_proxy_is_resent_after_20_s() {
        let mut fake = FakeFrps::new(TOKEN);
        fake.answer_proxies(false);
        let handle = start(&fake, &["pc.conta.hangar.dev.br"]);
        next_login(&mut fake).await;
        assert_eq!(next(&mut fake).await, new_proxy("pc.conta.hangar.dev.br"));
        let sent = Instant::now();
        assert_eq!(next(&mut fake).await, new_proxy("pc.conta.hangar.dev.br"));
        let waited = sent.elapsed();
        assert!(waited >= Duration::from_secs(20) && waited < Duration::from_secs(30), "{waited:?}");
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn refused_proxy_becomes_proxy_refused_and_retries_after_30_s() {
        let mut fake = FakeFrps::new(TOKEN);
        fake.refuse_proxy("pc.conta.hangar.dev.br", Some("proxy already exists"));
        let handle = start(&fake, &["pc.conta.hangar.dev.br"]);
        next_login(&mut fake).await;
        assert_eq!(next(&mut fake).await, new_proxy("pc.conta.hangar.dev.br"));
        let state = wait_state(&handle, |s| matches!(s, TunnelState::ProxyRefused { .. })).await;
        assert_eq!(state, refused_state(&[("pc.conta.hangar.dev.br", "proxy already exists")]));
        let refused = Instant::now();
        fake.refuse_proxy("pc.conta.hangar.dev.br", None);
        assert_eq!(next(&mut fake).await, new_proxy("pc.conta.hangar.dev.br"));
        let waited = refused.elapsed();
        assert!(waited >= Duration::from_secs(30) && waited < Duration::from_secs(40), "{waited:?}");
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;
        handle.stop().await;
    }

    fn logged_in(up: &[&str]) -> TunnelState {
        TunnelState::LoggedIn { up: up.iter().map(|host| (*host).to_owned()).collect() }
    }

    /// Só a resposta do `frps` põe o proxy no ar, e a sessão nova recomeça sem nenhum.
    #[tokio::test(start_paused = true)]
    async fn a_proxy_is_up_only_once_the_frps_accepts_it_in_this_session() {
        let mut fake = FakeFrps::new(TOKEN);
        let owner = "pc.conta.hangar.dev.br";
        fake.answer_proxies(false);
        let handle = start(&fake, &[owner]);
        next_login(&mut fake).await;
        assert_eq!(next(&mut fake).await, new_proxy(owner));
        assert_eq!(wait_state(&handle, |s| *s != TunnelState::Connecting).await, logged_in(&[]), "no ar sem a resposta do frps");
        fake.answer_proxies(true);
        wait_state(&handle, |s| *s == logged_in(&[owner])).await;
        fake.answer_proxies(false);
        assert!(fake.disconnect());
        wait_state(&handle, |s| matches!(s, TunnelState::Down { .. })).await;
        next_login(&mut fake).await;
        assert_eq!(wait_state(&handle, |s| !matches!(s, TunnelState::Down { .. })).await, logged_in(&[]), "o aceite da sessão anterior valeu na nova");
        handle.stop().await;
    }

    fn refused_state(refused: &[(&str, &str)]) -> TunnelState {
        TunnelState::ProxyRefused { refused: refused.iter().map(|(host, reason)| ((*host).to_owned(), (*reason).to_owned())).collect(), up: BTreeSet::new() }
    }

    /// Cada site recusado leva a própria recusa: uma só esconderia a dos outros de quem os publicou.
    #[tokio::test(start_paused = true)]
    async fn every_refused_proxy_reaches_the_state() {
        let mut fake = FakeFrps::new(TOKEN);
        let (owner, guest, preview) = ("pc.conta.hangar.dev.br", "pc--guest.conta.hangar.dev.br", "pc--preview.conta.hangar.dev.br");
        fake.refuse_proxy(guest, Some("convite recusado"));
        fake.refuse_proxy(owner, Some("dono recusado"));
        fake.refuse_proxy(preview, Some("prévia recusada"));
        let handle = start(&fake, &[owner, guest, preview]);
        next_login(&mut fake).await;
        let want = refused_state(&[(owner, "dono recusado"), (guest, "convite recusado"), (preview, "prévia recusada")]);
        assert_eq!(wait_state(&handle, |s| matches!(s, TunnelState::ProxyRefused { refused, .. } if refused.len() == 3)).await, want);
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn set_sites_without_a_site_sends_close_proxy() {
        let mut fake = FakeFrps::new(TOKEN);
        let handle = start(&fake, &["a.conta.hangar.dev.br", "b.conta.hangar.dev.br"]);
        next_login(&mut fake).await;
        let mut opened = vec![next(&mut fake).await, next(&mut fake).await];
        opened.sort_by_key(|seen| format!("{seen:?}"));
        assert_eq!(opened, vec![new_proxy("a.conta.hangar.dev.br"), new_proxy("b.conta.hangar.dev.br")]);
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;

        handle.set_sites(vec![site("a.conta.hangar.dev.br"), site("c.conta.hangar.dev.br")]);
        let mut changed = vec![next(&mut fake).await, next(&mut fake).await];
        changed.sort_by_key(|seen| format!("{seen:?}"));
        let close = Seen::Msg(Msg::CloseProxy(CloseProxy { proxy_name: "b.conta.hangar.dev.br".to_owned() }));
        assert_eq!(changed, vec![close, new_proxy("c.conta.hangar.dev.br")]);
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn pong_with_error_closes_the_session_and_logs_in_again() {
        let mut fake = FakeFrps::new(TOKEN);
        let handle = start(&fake, &[]);
        next_login(&mut fake).await;
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;
        fake.pong_error(Some("conta vencida"));
        let state = wait_state(&handle, |s| matches!(s, TunnelState::Down { .. })).await;
        assert!(matches!(&state, TunnelState::Down { cause } if cause.contains("conta vencida")), "{state:?}");
        fake.pong_error(None);
        assert_eq!(next_login(&mut fake).await.run_id, "run-1");
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;
        handle.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn silence_for_30_s_drops_and_logs_in_again() {
        let mut fake = FakeFrps::new(TOKEN);
        let handle = start(&fake, &[]);
        next_login(&mut fake).await;
        wait_state(&handle, |s| matches!(s, TunnelState::LoggedIn { .. })).await;
        let logged = Instant::now();
        fake.answer_pings(false);
        let state = wait_state(&handle, |s| matches!(s, TunnelState::Down { .. })).await;
        let waited = logged.elapsed();
        assert!(matches!(&state, TunnelState::Down { cause } if cause.contains("nada chegou")), "{state:?}");
        // O último byte veio no login; a folga é só o arredondamento do relógio parado.
        assert!(waited >= Duration::from_secs(29) && waited <= Duration::from_secs(31), "{waited:?}");
        fake.answer_pings(true);
        assert_eq!(next_login(&mut fake).await.run_id, "run-1");
        handle.stop().await;
    }

    /// Transferência grande segura o Pong, mas os bytes dela provam a rede: só o prazo do Pong vale.
    #[tokio::test(start_paused = true)]
    async fn traffic_without_pong_lasts_90_s() {
        let mut fake = FakeFrps::new(TOKEN);
        let mut run = spawn_run(&fake, &[]);
        next_login(&mut fake).await;
        timeout(CEILING, run.state.wait_for(|s| matches!(s, TunnelState::LoggedIn { .. }))).await.unwrap().unwrap();
        let logged = Instant::now();
        fake.answer_pings(false);
        timeout(CEILING, async {
            while timeout(PING_EVERY, run.state.wait_for(|s| matches!(s, TunnelState::Down { .. }))).await.is_err() {
                fake.send(Msg::ReqWorkConn(ReqWorkConn {}));
            }
        })
        .await
        .expect("a sessão sem Pong não caiu");
        let state = run.state.borrow().clone();
        let waited = logged.elapsed();
        assert!(matches!(&state, TunnelState::Down { cause } if cause.contains("batimento")), "{state:?}");
        assert!(waited >= Duration::from_secs(89) && waited <= Duration::from_secs(91), "{waited:?}");
        run.stop.send_replace(true);
        timeout(CEILING, run.task).await.unwrap().unwrap();
    }

    /// Um túnel que liga por `dialer`, sem sites.
    fn start_with(dialer: Dialer) -> TunnelHandle {
        Tunnel::start(TunnelConfig {
            dialer,
            token: TOKEN.to_owned(),
            machine_key: KEY.to_owned(),
            hostname: "pc-de-teste".to_owned(),
            sites: Vec::new(),
        })
    }

    /// Os instantes das `count` primeiras tentativas de um túnel cuja conexão falha sempre com `error`.
    async fn failed_dials(count: usize, error: fn() -> TransportError) -> Vec<Instant> {
        let (tries_tx, mut tries) = mpsc::unbounded_channel();
        let handle = start_with(Dialer::custom(move || {
            let _ = tries_tx.send(Instant::now());
            async move { Err(error()) }
        }));
        let mut at = Vec::new();
        for _ in 0..count {
            at.push(timeout(CEILING, tries.recv()).await.unwrap().unwrap());
        }
        handle.stop().await;
        at
    }

    async fn login_times(fake: &mut FakeFrps, count: usize) -> Vec<Instant> {
        let mut at = Vec::new();
        for _ in 0..count {
            next_login(fake).await;
            at.push(Instant::now());
        }
        at
    }

    /// Cada intervalo entre `from` e `to` vezes a base em segundos, com a folga do arredondamento do relógio parado.
    fn assert_gaps(at: &[Instant], bases: &[u64], from: f64, to: f64) -> Vec<Duration> {
        let gaps: Vec<Duration> = at.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert_eq!(gaps.len(), bases.len());
        for (gap, base) in gaps.iter().zip(bases) {
            let base = Duration::from_secs(*base);
            assert!(*gap >= base.mul_f64(from) && *gap <= base.mul_f64(to) + Duration::from_millis(10), "{gaps:?}");
        }
        gaps
    }

    /// Sem rede a espera para de crescer em 5 s, e cada máquina sorteia a sua entre a metade e o teto.
    #[tokio::test(start_paused = true)]
    async fn unreachable_server_is_retried_within_5_s_at_scattered_times() {
        let at = failed_dials(12, || TransportError::Timeout).await;
        let gaps = assert_gaps(&at, &[1, 2, 4, 5, 5, 5, 5, 5, 5, 5, 5], 0.5, 1.0);
        assert!(gaps[3..].iter().any(|gap| *gap != gaps[3]), "todas as esperas iguais: {gaps:?}");
    }

    /// Senha errada no proxy da empresa: insistir a cada 5 s poderia bloquear a conta da pessoa.
    #[tokio::test(start_paused = true)]
    async fn proxy_failure_still_waits_up_to_20_s() {
        let at = failed_dials(8, || TransportError::Proxy("407".to_owned())).await;
        assert_gaps(&at, &[1, 2, 4, 8, 16, 20, 20], 0.9, 1.1);
    }

    /// Quem recusa está no ar: a espera curta da falta de rede não vale para ele.
    #[tokio::test(start_paused = true)]
    async fn refused_login_still_waits_up_to_20_s() {
        let mut fake = FakeFrps::new(TOKEN);
        fake.refuse_login(Some("conta vencida"));
        let handle = start(&fake, &[]);
        let at = login_times(&mut fake, 8).await;
        assert_gaps(&at, &[1, 2, 4, 8, 16, 20, 20], 0.9, 1.1);
        handle.stop().await;
    }

    /// VPS reiniciada: a rede volta antes do plugin, e a primeira recusa não herda a espera da queda.
    #[tokio::test(start_paused = true)]
    async fn refusal_after_an_outage_starts_from_the_first_wait() {
        let mut fake = FakeFrps::new(TOKEN);
        fake.refuse_login(Some("plugin fora do ar"));
        let net = fake.dialer();
        let outage = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(8));
        let handle = start_with(Dialer::custom(move || {
            let (net, outage) = (net.clone(), outage.clone());
            async move {
                let order = std::sync::atomic::Ordering::Relaxed;
                if outage.try_update(order, order, |left| left.checked_sub(1)).is_ok() {
                    return Err(TransportError::Timeout);
                }
                net.dial().await
            }
        }));
        let at = login_times(&mut fake, 4).await;
        assert_gaps(&at, &[1, 2, 4], 0.9, 1.1);
        handle.stop().await;
    }

    /// O `run` sem o `Tunnel`, para o teste receber os pedidos de conexão de trabalho.
    struct Run {
        state: watch::Receiver<TunnelState>,
        work: mpsc::UnboundedReceiver<WorkRequest>,
        stop: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
        sites: watch::Sender<Vec<Site>>,
    }

    fn spawn_run(fake: &FakeFrps, sites: &[&str]) -> Run {
        let (state_tx, state) = watch::channel(TunnelState::Connecting);
        let (sites_tx, sites_rx) = watch::channel(sites.iter().map(|host| site(host)).collect());
        let (stop, stop_rx) = watch::channel(false);
        let (work_tx, work) = mpsc::unbounded_channel();
        let config = TunnelConfig {
            dialer: fake.dialer(),
            token: TOKEN.to_owned(),
            machine_key: KEY.to_owned(),
            hostname: "pc-de-teste".to_owned(),
            sites: Vec::new(),
        };
        let task = tokio::spawn(run(config, state_tx, sites_rx, stop_rx, work_tx));
        Run { state, work, stop, task, sites: sites_tx }
    }

    #[tokio::test(start_paused = true)]
    async fn req_work_conn_arrives_with_the_session_run_id() {
        let mut fake = FakeFrps::new(TOKEN);
        let mut run = spawn_run(&fake, &[]);
        next_login(&mut fake).await;
        timeout(CEILING, run.state.wait_for(|s| matches!(s, TunnelState::LoggedIn { .. }))).await.unwrap().unwrap();
        assert!(fake.send(Msg::ReqWorkConn(ReqWorkConn {})));
        let request = timeout(CEILING, run.work.recv()).await.unwrap().unwrap();
        assert_eq!(request.run_id, "run-1");
        run.stop.send_replace(true);
        timeout(CEILING, run.task).await.unwrap().unwrap();
        assert_eq!(next(&mut fake).await, Seen::Closed);
    }

    /// `frps` lento: o reenvio do NewProxy recebe "already exists" com o proxy já no ar, e essa
    /// resposta não pode marcar o site como recusado.
    #[tokio::test(start_paused = true)]
    async fn resend_answer_with_the_proxy_up_is_ignored() {
        let mut fake = FakeFrps::new(TOKEN);
        fake.delay_replies(Duration::from_secs(25));
        let mut run = spawn_run(&fake, &["pc.conta.hangar.dev.br"]);
        next_login(&mut fake).await;
        assert_eq!(next(&mut fake).await, new_proxy("pc.conta.hangar.dev.br"));
        assert_eq!(next(&mut fake).await, new_proxy("pc.conta.hangar.dev.br"));
        // Sai depois das duas respostas: quando chega, o controle já tratou as duas.
        assert!(fake.send(Msg::ReqWorkConn(ReqWorkConn {})));
        timeout(CEILING, run.work.recv()).await.unwrap().unwrap();
        assert_eq!(*run.state.borrow(), logged_in(&["pc.conta.hangar.dev.br"]));
        run.stop.send_replace(true);
        timeout(CEILING, run.task).await.unwrap().unwrap();
    }

    /// `frps` lento: a recusa do primeiro NewProxy chega depois do reenvio, que é aceito. O sucesso
    /// atrasado põe o proxy no ar mesmo com ele já marcado como recusado.
    #[tokio::test(start_paused = true)]
    async fn late_success_after_a_refusal_brings_the_proxy_up() {
        let host = "pc.conta.hangar.dev.br";
        let mut fake = FakeFrps::new(TOKEN);
        fake.delay_replies(Duration::from_secs(25));
        fake.refuse_proxy(host, Some("plugin fora do ar"));
        let mut run = spawn_run(&fake, &[host]);
        next_login(&mut fake).await;
        assert_eq!(next(&mut fake).await, new_proxy(host));
        fake.refuse_proxy(host, None);
        assert_eq!(next(&mut fake).await, new_proxy(host));
        // Sai depois das duas respostas: quando chega, o controle já tratou as duas.
        assert!(fake.send(Msg::ReqWorkConn(ReqWorkConn {})));
        timeout(CEILING, run.work.recv()).await.unwrap().unwrap();
        assert_eq!(*run.state.borrow(), logged_in(&[host]));
        run.stop.send_replace(true);
        timeout(CEILING, run.task).await.unwrap().unwrap();
    }

    /// Site tirado e posto de volta antes de o `frps` responder: a resposta do registro removido não
    /// vale para o novo, e a recusa do novo chega ao estado.
    #[tokio::test(start_paused = true)]
    async fn answer_of_a_removed_registration_does_not_apply_to_the_new_one() {
        let host = "pc.conta.hangar.dev.br";
        let mut fake = FakeFrps::new(TOKEN);
        fake.delay_replies(Duration::from_secs(5));
        let mut run = spawn_run(&fake, &[host]);
        next_login(&mut fake).await;
        assert_eq!(next(&mut fake).await, new_proxy(host));
        fake.refuse_proxy(host, Some("recusado"));
        run.sites.send_replace(Vec::new());
        assert_eq!(next(&mut fake).await, Seen::Msg(Msg::CloseProxy(CloseProxy { proxy_name: host.to_owned() })));
        run.sites.send_replace(vec![site(host)]);
        assert_eq!(next(&mut fake).await, new_proxy(host));
        // Sai depois das duas respostas: quando chega, o controle já tratou as duas.
        assert!(fake.send(Msg::ReqWorkConn(ReqWorkConn {})));
        timeout(CEILING, run.work.recv()).await.unwrap().unwrap();
        assert_eq!(*run.state.borrow(), refused_state(&[(host, "recusado")]));
        run.stop.send_replace(true);
        timeout(CEILING, run.task).await.unwrap().unwrap();
    }

    /// Login aceito com o batimento recusado não é sessão boa: a espera entre tentativas segue dobrando.
    #[tokio::test(start_paused = true)]
    async fn always_refused_heartbeat_doubles_the_wait_between_logins() {
        let mut fake = FakeFrps::new(TOKEN);
        fake.pong_error(Some("máquina removida"));
        let handle = start(&fake, &[]);
        let at = login_times(&mut fake, 4).await;
        assert_gaps(&at, &[1, 2, 4], 0.9, 1.1);
        handle.stop().await;
    }
}
