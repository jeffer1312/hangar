//! `frps` falso em memória: o lado do servidor do canal de controle, para os testes do túnel.
//! Cada `dial` abre um par duplex novo, como uma conexão de rede nova.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::codec::{self, Decoder, LoginResp, Msg, NewProxyResp, Pong, ReqWorkConn};
use super::control::{wait_until, FRP_VERSION};
use super::crypto::{self, CryptoReader, CryptoWriter};
use super::transport::{Mux, MuxStream};
use super::work::send;
use super::Dialer;

/// O que o `frps` falso recebeu, na ordem. Ping fica de fora: chega o tempo todo e só atrapalharia.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    Login(codec::Login),
    Msg(Msg),
    /// A conexão acabou, por qualquer lado.
    Closed,
}

pub struct FakeFrps {
    shared: Arc<Shared>,
    seen: mpsc::UnboundedReceiver<Seen>,
}

struct Shared {
    token: String,
    behavior: Mutex<Behavior>,
    seen: mpsc::UnboundedSender<Seen>,
    logins: AtomicU64,
    current: Mutex<Option<mpsc::UnboundedSender<Command>>>,
}

struct Behavior {
    refuse_login: Option<String>,
    answer_proxies: bool,
    answer_pings: bool,
    traffic_instead_of_pong: bool,
    refuse_proxies: BTreeMap<String, String>,
    pong_error: Option<String>,
    reply_delay: Duration,
}

enum Command {
    Send(Msg),
    Disconnect,
}

impl FakeFrps {
    pub fn new(token: &str) -> Self {
        let (seen_tx, seen) = mpsc::unbounded_channel();
        let behavior = Behavior { refuse_login: None, answer_proxies: true, answer_pings: true, traffic_instead_of_pong: false, refuse_proxies: BTreeMap::new(), pong_error: None, reply_delay: Duration::ZERO };
        let shared = Arc::new(Shared {
            token: token.to_owned(),
            behavior: Mutex::new(behavior),
            seen: seen_tx,
            logins: AtomicU64::new(0),
            current: Mutex::new(None),
        });
        Self { shared, seen }
    }

    pub fn dialer(&self) -> Dialer {
        let shared = self.shared.clone();
        Dialer::custom(move || {
            let shared = shared.clone();
            async move {
                let (client, server) = tokio::io::duplex(64 * 1024);
                tokio::spawn(serve(shared, server));
                Ok(Mux::client(client))
            }
        })
    }

    /// Próximo evento; espera para sempre se nada chegar (o teste põe o teto).
    pub async fn next(&mut self) -> Seen {
        self.seen.recv().await.expect("o frps falso guarda o próprio emissor")
    }

    /// Recusa os próximos logins com este motivo, como o plugin do `frps` faz.
    pub fn refuse_login(&self, reason: Option<&str>) {
        self.behavior().refuse_login = reason.map(str::to_owned);
    }

    /// Sem resposta, o NewProxy fica pendurado como num `frps` lento.
    pub fn answer_proxies(&self, answer: bool) {
        self.behavior().answer_proxies = answer;
    }

    /// Sem Pong, como um `frps` travado com o TCP ainda de pé.
    pub fn answer_pings(&self, answer: bool) {
        self.behavior().answer_pings = answer;
    }

    /// Outra mensagem no lugar de cada Pong, como quando ele fica preso atrás de uma transferência.
    pub fn traffic_instead_of_pong(&self, on: bool) {
        self.behavior().traffic_instead_of_pong = on;
    }

    pub fn refuse_proxy(&self, host: &str, reason: Option<&str>) {
        let mut behavior = self.behavior();
        match reason {
            Some(reason) => behavior.refuse_proxies.insert(host.to_owned(), reason.to_owned()),
            None => behavior.refuse_proxies.remove(host),
        };
    }

    /// Erro nos próximos Pongs, como o plugin quando a conta vence.
    pub fn pong_error(&self, error: Option<&str>) {
        self.behavior().pong_error = error.map(str::to_owned);
    }

    /// Tudo o que sai depois do LoginResp (respostas e `send`) leva este atraso, na ordem em que entrou.
    pub fn delay_replies(&self, delay: Duration) {
        self.behavior().reply_delay = delay;
    }

    /// Manda uma mensagem pela conexão atual, já cifrada; `false` sem conexão.
    pub fn send(&self, msg: Msg) -> bool {
        self.command(Command::Send(msg))
    }

    /// Derruba a conexão atual, como uma queda de rede.
    pub fn disconnect(&self) -> bool {
        self.command(Command::Disconnect)
    }

    fn behavior(&self) -> std::sync::MutexGuard<'_, Behavior> {
        self.shared.behavior.lock().unwrap()
    }

    fn command(&self, command: Command) -> bool {
        self.shared.current.lock().unwrap().as_ref().is_some_and(|tx| tx.send(command).is_ok())
    }
}

async fn serve(shared: Arc<Shared>, io: DuplexStream) {
    let (mux, mut inbound) = Mux::server(io);
    // Os streams depois do primeiro são conexões de trabalho, que este falso ainda não atende.
    if let Some(control) = inbound.recv().await {
        serve_control(&shared, control).await;
    }
    drop(mux);
    let _ = shared.seen.send(Seen::Closed);
}

async fn serve_control(shared: &Shared, control: MuxStream) {
    let (read, mut write) = tokio::io::split(control);
    let mut decoder = Decoder::new(read);
    let Ok(Some(Msg::Login(login))) = decoder.next().await else { return };
    let _ = shared.seen.send(Seen::Login(login.clone()));
    let mut error = shared.behavior.lock().unwrap().refuse_login.clone().unwrap_or_default();
    if login.privilege_key != crypto::privilege_key(&shared.token, login.timestamp) {
        // Texto do `frps` da `FRP_VERSION`.
        error = "token in login doesn't match token from configuration".to_owned();
    }
    let run_id = if login.run_id.is_empty() {
        format!("run-{}", shared.logins.fetch_add(1, Ordering::Relaxed) + 1)
    } else {
        login.run_id.clone()
    };
    let resp = LoginResp { version: FRP_VERSION.to_owned(), run_id, error: error.clone() };
    if send(&mut write, &Msg::LoginResp(resp)).await.is_err() {
        return;
    }
    if !error.is_empty() {
        // Abortar a sessão já perderia o LoginResp ainda na fila do yamux: fecha a escrita e espera o
        // cliente soltar a conexão, como ele faz ao ler a recusa.
        let _ = write.shutdown().await;
        let _ = decoder.next().await;
        return;
    }

    let (commands_tx, mut commands) = mpsc::unbounded_channel();
    *shared.current.lock().unwrap() = Some(commands_tx);
    let key = crypto::channel_key(&shared.token);
    let mut decoder = Decoder::new(CryptoReader::new(decoder.into_inner(), &key));
    let Ok(mut writer) = CryptoWriter::new(write, &key) else { return };
    // Como no `frps`, os proxies são da sessão de controle e somem com ela.
    let mut proxies = BTreeSet::new();
    let mut outbox: VecDeque<(Instant, Msg)> = VecDeque::new();
    loop {
        let due = outbox.front().map(|(at, _)| *at);
        let out = tokio::select! {
            msg = decoder.next() => match msg {
                Ok(Some(msg)) => answer(shared, &mut proxies, msg),
                _ => return,
            },
            command = commands.recv() => match command {
                Some(Command::Send(msg)) => Some(msg),
                Some(Command::Disconnect) | None => return,
            },
            () = wait_until(due) => None,
        };
        if let Some(out) = out {
            let delay = shared.behavior.lock().unwrap().reply_delay;
            outbox.push_back((Instant::now() + delay, out));
        }
        while outbox.front().is_some_and(|(at, _)| *at <= Instant::now()) {
            let (_, out) = outbox.pop_front().expect("conferido acima");
            if send(&mut writer, &out).await.is_err() {
                return;
            }
        }
    }
}

fn answer(shared: &Shared, proxies: &mut BTreeSet<String>, msg: Msg) -> Option<Msg> {
    let behavior = shared.behavior.lock().unwrap();
    if let Msg::Ping(_) = msg {
        if behavior.traffic_instead_of_pong {
            return Some(Msg::ReqWorkConn(ReqWorkConn {}));
        }
        return behavior.answer_pings.then(|| Msg::Pong(Pong { error: behavior.pong_error.clone().unwrap_or_default() }));
    }
    let _ = shared.seen.send(Seen::Msg(msg.clone()));
    match msg {
        Msg::NewProxy(proxy) if behavior.answer_proxies => {
            let error = match behavior.refuse_proxies.get(&proxy.proxy_name) {
                Some(reason) => reason.clone(),
                // Texto do `frps` da `FRP_VERSION` para o nome já registrado nesta sessão.
                None if proxies.contains(&proxy.proxy_name) => format!("proxy [{}] already exists", proxy.proxy_name),
                None => {
                    proxies.insert(proxy.proxy_name.clone());
                    String::new()
                }
            };
            Some(Msg::NewProxyResp(NewProxyResp { error, proxy_name: proxy.proxy_name, remote_addr: String::new() }))
        }
        Msg::CloseProxy(close) => {
            proxies.remove(&close.proxy_name);
            None
        }
        _ => None,
    }
}
