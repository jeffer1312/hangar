//! Transporte do OpenCode: o hub de eventos e a API HTTP do serviço local, vistos pelo ator como o cano dos outros.
//! O leitor mantém o espelho da conversa em dia e entrega eventos e retratos como linhas; o escritor executa os
//! pedidos na ordem e devolve sempre uma resposta. O serviço parado não encerra o transporte: a sessão espera por ele.
mod children;
mod limits;
use children::Note;
use super::cano::{IoEvent,IoTasks,UI_CAPACITY,WireFrame};
use super::protocol::*;
use crate::provider_models::opencode_list::settled as opencode_settled;
use hangar_opencode::client::{CallError,Client,segment,valid_id};
use hangar_opencode::events::{Hub,SPENT,Signal,child_wrote};
use hangar_opencode::mirror::{Mirror,model_id};
use serde_json::{Value,json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool,Ordering};
use std::sync::{Arc,Mutex,PoisonError};
use std::time::Duration;
use tokio::sync::{Notify,mpsc,watch};
use tokio::time::Instant;

/// Rajada de eventos vira uma leitura só da conversa.
const SYNC_EVERY:Duration = Duration::from_millis(100);
const RETRY_FIRST:Duration = Duration::from_secs(2);
const RETRY_LAST:Duration = Duration::from_secs(60);
/// Teto da parada: a sessão que fecha não espera sem fim por um subagente que não sai.
const STOP_LIMIT:Duration = Duration::from_secs(10);
const STOP_POLL:Duration = Duration::from_millis(100);
/// Conferências seguidas sem ninguém rodando: o aviso da filha parada chega à de cima um pouco depois.
const STOP_QUIET:u32 = 3;

pub struct Setup {
    pub conversation:String,
    pub cwd:PathBuf,
    pub mirror:PathBuf,
    /// Corpo que cria a conversa quando ela ainda não existe.
    pub create:Value,
    /// Ambiente das ferramentas desta sessão; o serviço é de todas.
    pub environment:BTreeMap<String,String>,
    /// Sobe o serviço já na abertura. Sem isso, a sessão parada espera a próxima mensagem.
    pub start:bool,
}

pub struct OpenCodeConnection { hub:Arc<Hub>, setup:Setup }

struct Link { hub:Arc<Hub>, setup:Setup, client:Mutex<Option<Client>>, asked:AtomicBool, again:AtomicBool, retry:Notify,
    /// Janela do último modelo medido e se ele é grátis: o catálogo só é relido quando o modelo muda.
    facts:Mutex<Option<(String,Facts)>>,
    /// Uma leitura de cota por vez: a resposta velha não chega depois da nova.
    limits:tokio::sync::Mutex<()> }

#[derive(Clone,Copy)]
struct Facts { size:u64, free:bool }

enum Trouble { Gone, Mirror(String), Call(CallError) }

impl From<CallError> for Trouble { fn from(error:CallError) -> Self { Self::Call(error) } }
impl From<std::io::Error> for Trouble { fn from(error:std::io::Error) -> Self { Self::Mirror(error.to_string()) } }

impl Trouble {
    fn code(&self) -> &'static str { match self { Self::Gone=>"opencode_conversation_gone",Self::Mirror(_) | Self::Call(_)=>"opencode_conversation_failed" } }
    fn detail(&self) -> String {
        match self {
            Self::Gone=>"a conversa não existe mais no OpenCode".into(),
            Self::Mirror(detail)=>format!("a cópia local da conversa não abriu: {detail}"),
            Self::Call(error)=>error.to_string(),
        }
    }
    /// Para o registro: o texto da recusa é do OpenCode e pode repetir a conversa.
    fn cause(&self) -> String { match self { Self::Call(error)=>error.cause(),other=>other.detail() } }
    /// Conversa apagada só volta por escolha da pessoa.
    fn passes(&self) -> bool { !matches!(self,Self::Gone) }
}

impl OpenCodeConnection {
    pub fn new(hub:Arc<Hub>,setup:Setup) -> Self { Self { hub,setup } }

    pub fn start(self,capacity:usize) -> IoTasks {
        let (writer,commands) = mpsc::channel(capacity);
        let (ui_writer,ui_commands) = mpsc::channel(UI_CAPACITY);
        let (lines,events) = mpsc::channel(capacity);
        let (stop,stopped) = watch::channel(false);
        let link = Arc::new(Link::new(self.hub,self.setup));
        let reader_task = {
            let (link,lines,mut stopped) = (link.clone(),lines.clone(),stopped.clone());
            let (notes,heard) = mpsc::unbounded_channel();
            let children = children::follow(link.clone(),heard,lines.clone());
            tokio::spawn(async move { tokio::select! { _ = read(link,lines,notes) => {}, _ = children => {}, _ = stopped.changed() => {} } })
        };
        let writer_task = {
            let mut stopped = stopped;
            tokio::spawn(async move { tokio::select! { () = write(link,commands,ui_commands,lines) => {}, _ = stopped.changed() => {} } })
        };
        IoTasks { writer,ui_writer,events,stop,preserve_threads:None,stop_outcome:None,reader_task,writer_task }
    }
}

impl Link {
    fn new(hub:Arc<Hub>,setup:Setup) -> Self {
        let asked = AtomicBool::new(setup.start);
        Self { hub,setup,client:Mutex::default(),asked,again:AtomicBool::new(false),retry:Notify::new(),facts:Mutex::default(),limits:tokio::sync::Mutex::default() }
    }

    fn client(&self) -> Option<Client> { self.client.lock().unwrap_or_else(PoisonError::into_inner).clone() }
    fn set_client(&self,client:Option<Client>) { *self.client.lock().unwrap_or_else(PoisonError::into_inner) = client; }
    fn path(&self,rest:&str) -> String { format!("/api/session/{}{rest}",self.setup.conversation) }

    fn wake(&self) {
        self.asked.store(true,Ordering::Release);
        self.hub.wake();
        self.retry.notify_one();
    }

    /// A conversa pode ter ficado diferente do que o motor sabe: relê o retrato inteiro.
    fn resync(&self) {
        self.again.store(true,Ordering::SeqCst);
        // Sem serviço no ar não há o que reler: quem pediu espera ele voltar.
        if self.client().is_none() { return self.wake(); }
        self.retry.notify_one();
    }

    /// Conversa pronta para uso: criada se é nova, com o ambiente da sessão, o espelho em dia e o que espera resposta.
    async fn prepare(&self,client:&Client,mirror:&mut Mirror) -> Result<Value,Trouble> {
        let session = match client.call("GET",&self.path(""),None).await {
            Ok(found)=>found,
            Err(error) if error.status() == Some(404) => {
                if !mirror.is_empty() { return Err(Trouble::Gone); }
                // A nova já chega criada; aqui cai a que sumiu do OpenCode antes da primeira mensagem.
                client.call("POST","/api/session",Some(&self.setup.create)).await?
            }
            Err(error)=>return Err(error.into()),
        };
        if let Err(error) = client.call("PUT",&self.path("/environment"),Some(&json!({"variables":self.setup.environment}))).await {
            if error.status().is_none() { return Err(error.into()); }
            tracing::warn!(conversation=%self.setup.conversation,cause=error.cause(),"o OpenCode não aceitou o ambiente da sessão; as ferramentas rodam no ambiente do serviço");
        }
        self.sync(client,&self.setup.conversation,mirror).await?;
        let place = hangar_opencode::client::directory_query(&self.setup.cwd.to_string_lossy());
        let (permissions,forms) = (format!("/api/permission/request?{place}"),format!("/api/form?{place}"));
        let (permissions,forms,active) = tokio::try_join!(client.call("GET",&permissions,None),client.call("GET",&forms,None),client.call("GET","/api/session/active",None))?;
        Ok(json!({"type":"opencode_link","up":true,"session":session["data"],"busy":active["data"].get(&self.setup.conversation).is_some(),
            "permissions":self.own(client,&permissions["data"]).await?,"forms":self.own(client,&forms["data"]).await?}))
    }

    /// Dos pedidos abertos na pasta, os desta conversa e dos subagentes dela.
    async fn own(&self,client:&Client,found:&Value) -> Result<Vec<Value>,CallError> {
        let mut out = Vec::new();
        for request in found.as_array().into_iter().flatten() {
            if self.hub.belongs(client,request["sessionID"].as_str().unwrap_or_default(),&self.setup.conversation).await? { out.push(request.clone()); }
        }
        Ok(out)
    }

    /// Contexto em uso e janela do modelo, com a conta da tela do próprio OpenCode. A rota de contexto dele é experimental e
    /// falta nas versões mais antigas que o Hangar aceita. `Null`: nenhuma resposta ainda.
    async fn usage(&self,client:&Client) -> Result<Value,CallError> {
        let found = client.call("GET",&self.path("/message?order=desc&limit=20"),None).await?;
        Ok(match last_use(&found["data"]) {
            None=>Value::Null,
            Some(Use::Compacted)=>json!({"used":0,"size":0}),
            Some(Use::Answer { model,used })=>json!({"used":used,"size":self.facts(client,&model).await?.size}),
        })
    }

    /// A janela (0 quando o catálogo não a diz) e se a entrada é de graça, como a tela do OpenCode decide. O item do catálogo
    /// traz a chave do provedor: só isto sai daqui.
    async fn facts(&self,client:&Client,model:&str) -> Result<Facts,CallError> {
        let known = self.facts.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((_,facts)) = known.filter(|(id,_)|id == model) { return Ok(facts); }
        let path = format!("/api/model?{}",hangar_opencode::client::directory_query(&self.setup.cwd.to_string_lossy()));
        fn item<'a>(found:&'a Value,model:&str) -> Option<&'a Value> { found["data"].as_array()?.iter().find(|one|model_id(one) == model) }
        let found = opencode_settled(client,&path,|found|item(found,model).is_some()).await?;
        let item = item(&found,model).unwrap_or(&Value::Null);
        let facts = Facts { size:item["limit"]["context"].as_u64().unwrap_or(0),
            free:item["cost"].as_array().is_some_and(|costs|!costs.is_empty() && costs.iter().all(|cost|cost["input"].as_f64() == Some(0.0))) };
        // Sem a janela, a próxima medição pergunta de novo: o serviço recém-aberto lista os provedores aos poucos.
        if facts.size > 0 { *self.facts.lock().unwrap_or_else(PoisonError::into_inner) = Some((model.to_owned(),facts)); }
        Ok(facts)
    }

    /// Lê da mais nova até a última mensagem que já não muda e acrescenta o que faltar ao espelho.
    async fn sync(&self,client:&Client,session:&str,mirror:&mut Mirror) -> Result<(),Trouble> {
        let anchor = mirror.anchor().map(str::to_owned);
        let mut found = Vec::new();
        let mut path = format!("/api/session/{session}/message?order=desc&limit=4");
        'pages: loop {
            let mut page = client.call("GET",&path,None).await.map_err(missing)?;
            let Some(Value::Array(list)) = page.get_mut("data").map(Value::take) else { break };
            if list.is_empty() { break; }
            for message in list {
                // Da âncora para trás tudo já está gravado.
                if anchor.is_some() && message["id"].as_str() == anchor.as_deref() { break 'pages; }
                found.push(message);
            }
            let Some(next) = page["cursor"]["next"].as_str() else { break };
            path = format!("/api/session/{session}/message?limit=50&cursor={}",segment(next));
        }
        found.reverse();
        mirror.append(&found,client.service())?;
        Ok(())
    }

    /// Executa os pedidos do quadro em ordem, parando no primeiro que falhar.
    async fn execute(&self,frame:&Value) -> (WriteOutcome,Value) {
        let line = |rest:Value| { let mut line = json!({"type":"opencode_reply","id":frame["id"]}); for (key,value) in rest.as_object().into_iter().flatten() { line[key] = value.clone(); } line };
        // A resposta vai mesmo sem envio: pedido do próprio motor não tem quem mais o encerre.
        let not_sent = || (WriteOutcome::NotWritten,line(json!({"ok":false,"not_sent":true})));
        let Some(client) = self.client() else { return not_sent() };
        for (at,call) in frame["calls"].as_array().into_iter().flatten().enumerate() {
            let (method,path) = (call["method"].as_str().unwrap_or_default(),call["path"].as_str().unwrap_or_default());
            let result = if frame["repeatable"] == true { call_again(&client,method,path,call.get("body")).await } else { client.call(method,path,call.get("body")).await };
            match result {
                Ok(_)=>{}
                Err(CallError::NotSent(_)) if at == 0 => return not_sent(),
                Err(error @ CallError::Refused { .. }) => return (WriteOutcome::Written,line(json!({"ok":false,"status":error.status(),"error":error.to_string()}))),
                Err(error)=>return (WriteOutcome::Unknown,line(json!({"ok":false,"unknown":true,"error":error.to_string()}))),
            }
        }
        (WriteOutcome::Written,line(json!({"ok":true})))
    }
}

/// Com id próprio, repetir devolve a mesma mensagem: a resposta perdida não deixa o envio em dúvida.
async fn call_again(client:&Client,method:&str,path:&str,body:Option<&Value>) -> Result<Value,CallError> {
    match client.call(method,path,body).await {
        Err(CallError::Unknown(_))=>match client.call(method,path,body).await { Err(CallError::NotSent(detail))=>Err(CallError::Unknown(detail)),other=>other },
        other=>other,
    }
}

fn missing(error:CallError) -> Trouble { if error.status() == Some(404) { Trouble::Gone } else { error.into() } }

#[derive(Debug,PartialEq)]
enum Use { Answer { model:String, used:u64 }, Compacted }

/// O que a conversa ocupa, da mensagem mais nova para trás: a última resposta com consumo. Compactada depois dela, só a
/// próxima resposta diz o tamanho novo.
fn last_use(messages:&Value) -> Option<Use> {
    messages.as_array()?.iter().find_map(|message|match message["type"].as_str() {
        Some("compaction") if message["status"] == "completed" => Some(Use::Compacted),
        Some("assistant") => {
            let tokens = &message["tokens"];
            let used = [&tokens["input"],&tokens["output"],&tokens["reasoning"],&tokens["cache"]["read"],&tokens["cache"]["write"]]
                .into_iter().filter_map(Value::as_f64).sum::<f64>() as u64;
            (used > 0).then(||Use::Answer { model:model_id(&message["model"]),used })
        }
        _ => None,
    })
}

/// Eventos que não trazem linha nova ao espelho: o texto entra quando o bloco seguinte começa ou a mensagem fecha.
fn writes_nothing(kind:&str) -> bool {
    kind.ends_with(".delta") || matches!(kind,"session.usage.updated" | "session.usage.recorded" | "session.text.ended" | "session.reasoning.ended"
        | "session.tool.input.ended" | "session.tool.progress" | "session.step.first-token" | "session.step.streamed" | "session.execution.started"
        | "session.inbox.enqueued" | "session.retry.scheduled" | "session.model.selected" | "session.agent.selected"
        | "session.deleted")
}

fn ends_turn(kind:&str) -> bool { matches!(kind,"session.execution.succeeded" | "session.execution.failed" | "session.execution.interrupted") }

fn next_wait(last:Option<Duration>) -> Duration { last.map_or(RETRY_FIRST,|wait|(wait * 2).min(RETRY_LAST)) }

/// Põe o espelho em dia; na falha que passa, devolve quando tentar de novo. `behind` é a espera da última falha: a primeira
/// e a volta vão ao motor, porque sem o espelho o chat para sem dizer por quê.
async fn catch_up(link:&Link,client:&Client,mirror:&mut Mirror,behind:&mut Option<Duration>,lines:&mpsc::Sender<IoEvent>) -> Option<Instant> {
    let Err(trouble) = link.sync(client,&link.setup.conversation,mirror).await else {
        if behind.take().is_some() { emit(lines,json!({"type":"opencode_behind"})).await; }
        return None;
    };
    stale(link,None,&trouble);
    if !trouble.passes() { return None; }
    let wait = next_wait(*behind);
    if behind.replace(wait).is_none() { emit(lines,json!({"type":"opencode_behind","detail":trouble.cause()})).await; }
    Some(Instant::now() + wait)
}

/// O medidor de contexto chega depois: não segura a conversa.
fn measure(link:&Arc<Link>,client:Client,lines:&mpsc::Sender<IoEvent>) {
    let (link,lines) = (link.clone(),lines.downgrade());
    tokio::spawn(async move {
        let usage = match link.usage(&client).await {
            Ok(usage)=>usage,
            Err(error)=>{ tracing::warn!(conversation=%link.setup.conversation,cause=error.cause(),"o contexto da conversa do OpenCode não foi lido"); return; }
        };
        if usage.is_null() { return; }
        if let Some(lines) = lines.upgrade() { emit(&lines,json!({"type":"opencode_usage","usage":usage})).await; }
    });
}

/// A cota que vale para o modelo em uso. Leitura que falha deixa a anterior na tela.
fn measure_limits(link:&Arc<Link>,client:Client,lines:&mpsc::Sender<IoEvent>) {
    let (link,lines) = (link.clone(),lines.downgrade());
    tokio::spawn(async move {
        let _turn = link.limits.lock().await;
        match limits::read(&link,&client).await {
            Ok((model,windows))=>if let Some(lines) = lines.upgrade() { emit(&lines,json!({"type":"opencode_limits","model":model,"windows":windows})).await; },
            Err(error)=>tracing::warn!(conversation=%link.setup.conversation,cause=error.cause(),"a cota do OpenCode não foi lida"),
        }
    });
}

async fn emit(lines:&mpsc::Sender<IoEvent>,line:Value) -> Option<()> { lines.send(IoEvent::Line(line)).await.ok() }

async fn sleep_until(at:Option<Instant>) { match at { Some(at)=>tokio::time::sleep_until(at).await,None=>std::future::pending().await } }

async fn read(link:Arc<Link>,lines:mpsc::Sender<IoEvent>,notes:mpsc::UnboundedSender<Note>) -> Option<()> {
    let opening = json!({"type":"opencode_link","up":false,"opening":true});
    let (path,session,cwd) = (link.setup.mirror.clone(),link.setup.conversation.clone(),link.setup.cwd.clone());
    let mut wait = RETRY_FIRST;
    let mut mirror = loop {
        let (path,session,cwd) = (path.clone(),session.clone(),cwd.clone());
        let opened = tokio::task::spawn_blocking(move||Mirror::open(&path,&session,&cwd)).await.map_err(std::io::Error::other).and_then(|found|found);
        let trouble = match opened { Ok(mirror)=>break mirror, Err(error)=>Trouble::Mirror(error.to_string()) };
        emit(&lines,down(&link,&trouble)).await?;
        // Com mensagem na fila, a seguinte não chega ao motor para acordar a ligação.
        tokio::select! { () = link.retry.notified() => {}, () = tokio::time::sleep(wait) => {} }
        wait = (wait * 2).min(RETRY_LAST);
    };
    let mut subscription = link.hub.subscribe(&link.setup.conversation);
    if link.asked.load(Ordering::Acquire) { link.hub.wake(); emit(&lines,opening.clone()).await?; }
    // Ligação do hub ainda sem a conversa pronta: `retry_at` a tenta de novo.
    let mut waiting:Option<Client> = None;
    let (mut retry_at,mut retry_wait) = (None::<Instant>,RETRY_FIRST);
    let (mut dirty,mut synced) = (None::<Instant>,Instant::now());
    let mut busy = false;
    // Releitura pedida e ainda não feita: a queda no meio não a esquece.
    let mut owed = false;
    let mut behind = None::<Duration>;
    let mut resynced = None::<Instant>;
    loop {
        let mut attempt = false;
        tokio::select! {
            signal = subscription.signals.recv() => match signal? {
                Signal::Up(client)=>{ waiting = Some(client); retry_wait = RETRY_FIRST; attempt = true; }
                Signal::Down=>{
                    link.set_client(None);
                    (waiting,retry_at,dirty) = (None,None,None);
                    owed |= link.again.swap(false,Ordering::SeqCst);
                    // Turno em andamento não fica sem fim: o serviço volta e o retrato diz o que sobrou dele.
                    if busy || owed { link.wake(); }
                    emit(&lines,json!({"type":"opencode_link","up":false,"opening":link.asked.load(Ordering::Acquire)})).await?;
                    notes.send(Note::Down).ok()?;
                }
                Signal::Failed(failure)=>{
                    notes.send(Note::Lost).ok()?;
                    if link.asked.load(Ordering::Acquire) {
                        emit(&lines,json!({"type":"opencode_link","up":false,"code":failure.code,"detail":failure.detail})).await?;
                    }
                }
                Signal::Event(event)=>{
                    let Some(client) = link.client() else { continue };
                    let kind = event["type"].as_str().unwrap_or_default();
                    let own = event["data"]["sessionID"] == link.setup.conversation.as_str();
                    if !own && let Some(child) = event["data"]["sessionID"].as_str() {
                        let at = event["created"].as_i64().unwrap_or_else(||chrono::Utc::now().timestamp_millis());
                        notes.send(Note::Event { child:child.to_owned(),kind:kind.to_owned(),at,cost:event["data"]["cost"].as_f64() }).ok()?;
                        // Da filha, o motor só usa pedido aberto e fim de execução.
                        if child_wrote(kind) || kind == SPENT { continue; }
                    }
                    if own && kind == "session.execution.started" { busy = true; }
                    let (ended,gone) = (own && ends_turn(kind),own && kind == "session.deleted");
                    // Só o esforço mudou: a cota é a mesma.
                    let picked = own && kind == "session.model.selected" && model_id(&event["data"]["model"]) != model_id(&event["data"]["previous"]);
                    if ended { busy = false; }
                    if own && !writes_nothing(kind) {
                        // O fim do bloco limpa a prévia: o texto definitivo tem de estar no espelho antes.
                        if ended || (behind.is_none() && synced.elapsed() >= SYNC_EVERY) {
                            dirty = ended.then(||Instant::now() + SYNC_EVERY);
                            if let Some(again) = catch_up(&link,&client,&mut mirror,&mut behind,&lines).await { dirty = Some(again); }
                            synced = Instant::now();
                        } else if dirty.is_none() { dirty = Some(synced + SYNC_EVERY); }
                    }
                    let mut line = json!({"type":"opencode_event"});
                    line["event"] = Arc::unwrap_or_clone(event);
                    emit(&lines,line).await?;
                    if ended || picked { measure_limits(&link,client.clone(),&lines); }
                    if ended { measure(&link,client,&lines); }
                    // Só outro pedido da pessoa volta a procurá-la.
                    else if gone { link.set_client(None); (waiting,dirty) = (Some(client),None); notes.send(Note::Lost).ok()?; }
                }
            },
            () = sleep_until(dirty) => {
                dirty = None;
                if let Some(client) = link.client() {
                    dirty = catch_up(&link,&client,&mut mirror,&mut behind,&lines).await;
                    synced = Instant::now();
                }
            }
            () = link.retry.notified() => {
                owed |= link.again.swap(false,Ordering::SeqCst);
                if owed && waiting.is_none() && let Some(client) = link.client() {
                    if resynced.replace(Instant::now()).is_none_or(|last|last.elapsed() > 2 * RETRY_LAST) { retry_wait = RETRY_FIRST; }
                    (waiting,retry_at) = (Some(client),Some(Instant::now() + retry_wait));
                    retry_wait = (retry_wait * 2).min(RETRY_LAST);
                } else {
                    if waiting.is_none() && link.client().is_none() && link.asked.load(Ordering::Acquire) { emit(&lines,opening.clone()).await?; }
                    attempt = waiting.is_some();
                }
            }
            () = sleep_until(retry_at) => attempt = true,
        }
        if !attempt { continue; }
        retry_at = None;
        let Some(client) = waiting.clone() else { continue };
        match link.prepare(&client,&mut mirror).await {
            Ok(line)=>{
                (waiting,dirty,synced,behind) = (None,None,Instant::now(),None);
                (busy,owed) = (line["busy"] == true,false);
                link.asked.store(false,Ordering::Release);
                link.set_client(Some(client.clone()));
                emit(&lines,line).await?;
                notes.send(Note::Up(client.clone())).ok()?;
                measure_limits(&link,client.clone(),&lines);
                measure(&link,client,&lines);
            }
            Err(trouble)=>{
                link.set_client(None);
                emit(&lines,down(&link,&trouble)).await?;
                notes.send(Note::Lost).ok()?;
                if trouble.passes() { retry_at = Some(Instant::now() + retry_wait); retry_wait = (retry_wait * 2).min(RETRY_LAST); }
                else { owed = false; }
            }
        }
    }
}

/// `subagent`: a conversa atrasada é a dele.
fn stale(link:&Link,subagent:Option<&str>,trouble:&Trouble) {
    tracing::warn!(conversation=%link.setup.conversation,subagent,code=trouble.code(),cause=trouble.cause(),"conversa do OpenCode fora de dia");
}

/// A conversa que não ficou pronta. Sem pedido da pessoa à espera, a falha que passa fica só no registro.
fn down(link:&Link,trouble:&Trouble) -> Value {
    stale(link,None,trouble);
    if trouble.passes() && !link.asked.load(Ordering::Acquire) { return json!({"type":"opencode_link","up":false}); }
    json!({"type":"opencode_link","up":false,"code":trouble.code(),"detail":trouble.detail()})
}

async fn write(link:Arc<Link>,mut commands:mpsc::Receiver<WireFrame>,mut ui_commands:mpsc::Receiver<WireFrame>,lines:mpsc::Sender<IoEvent>) {
    loop {
        let command = tokio::select! { biased; Some(command) = commands.recv() => command, Some(command) = ui_commands.recv() => command, else => return };
        if command.ephemeral { continue; }
        let WireFrame { operation_id,frame,guard,.. } = command;
        if let Some(Err(code)) = guard.map(|guard|guard(std::task::Waker::noop())) {
            let error = RuntimeError::new(&code,"interação mudou antes da escrita");
            if lines.send(IoEvent::WriteGuardAck { operation_id,outcome:WriteOutcome::NotWritten,error }).await.is_err() { return; }
            continue;
        }
        let (outcome,line) = match frame["type"].as_str() {
            Some("wake")=>{ link.wake(); (WriteOutcome::Written,Value::Null) }
            Some("resync")=>{ link.resync(); (WriteOutcome::Written,Value::Null) }
            _=>link.execute(&frame).await,
        };
        if lines.send(IoEvent::WriteAck { operation_id,outcome }).await.is_err() { return; }
        if !line.is_null() && lines.send(IoEvent::Line(line)).await.is_err() { return; }
    }
}

/// Se havia uma execução para interromper. O OpenCode aceita a parada antes de ela terminar.
async fn interrupt(client:&Client,session:&str) -> Result<bool,CallError> {
    match client.call("POST",&format!("/api/session/{session}/interrupt"),Some(&json!({}))).await {
        Err(error) if error.status() != Some(404)=>Err(error),
        found=>Ok(found.is_ok_and(|found|found["interrupted"] == true)),
    }
}

/// Quem roda em `root` e abaixo, com a distância até ela.
async fn running_in(hub:&Hub,client:&Client,root:&str) -> Result<Vec<(usize,String)>,CallError> {
    let active = client.call("GET","/api/session/active",None).await?;
    let mut out = Vec::new();
    for id in active["data"].as_object().into_iter().flat_map(|found|found.keys()) {
        if let Some(depth) = hub.depth(client,id,root).await? { out.push((depth,id.clone())); }
    }
    Ok(out)
}

/// Para `root` e o que ela abriu; devolve se havia algo rodando. Subagente parado avisa a sessão de cima, e o aviso a
/// acorda: a parada vem da mais funda para a raiz, cada nível depois de o de baixo sair, e a raiz é parada de novo no fim.
async fn stop_tree(hub:&Hub,client:&Client,root:&str) -> Result<bool,CallError> {
    let mut found = interrupt(client,root).await?;
    // Só depois de parar a raiz: até ali ela ainda podia abrir um subagente.
    let (mut below,mut quiet) = (false,0);
    loop {
        let running = running_in(hub,client,root).await?;
        let deepest = running.iter().map(|(depth,_)|*depth).max();
        found |= deepest.is_some();
        below |= deepest > Some(0);
        if !below { return Ok(found); }
        match deepest {
            Some(deepest)=>{
                quiet = 0;
                futures_util::future::try_join_all(running.iter().filter(|(depth,_)|*depth == deepest).map(|(_,id)|interrupt(client,id))).await?;
            }
            None if quiet == STOP_QUIET=>return Ok(true),
            // Parada também cala: o aviso que chegou agora não a acorda.
            None=>{ quiet += 1; interrupt(client,root).await?; }
        }
        tokio::time::sleep(STOP_POLL).await;
    }
}

fn stop_failed(detail:impl std::fmt::Display) -> RuntimeError {
    RuntimeError::new("opencode_stop_failed",&format!("o OpenCode não confirmou a parada da conversa: {detail}"))
}

/// Com teto. Serviço que não atende não tem nada rodando.
async fn stop(hub:&Hub,client:&Client,root:&str) -> Result<bool,RuntimeError> {
    match tokio::time::timeout(STOP_LIMIT,stop_tree(hub,client,root)).await {
        Ok(Ok(found))=>Ok(found),
        Ok(Err(CallError::NotSent(_)))=>Ok(false),
        Ok(Err(error))=>{
            tracing::warn!(session=root,cause=error.cause(),"o OpenCode não confirmou a parada");
            Err(stop_failed(error))
        }
        Err(_)=>{
            tracing::warn!(session=root,"os subagentes do OpenCode não pararam a tempo");
            Err(stop_failed("os subagentes não pararam a tempo"))
        }
    }
}

/// Para a conversa e os subagentes dela antes de a sessão ser fechada. Serviço parado não tem o que parar.
pub async fn interrupt_all(hub:&Hub,conversation:&str) -> Result<(),RuntimeError> {
    match serving(hub,conversation).await? {
        Some(client)=>stop(hub,&client,conversation).await.map(drop),
        None=>Ok(()),
    }
}

/// O serviço em que os turnos desta conversa rodam; `None`: nenhum roda, porque ele está parado ou não é o que o Hangar usa.
pub async fn serving(hub:&Hub,conversation:&str) -> Result<Option<Client>,RuntimeError> {
    match hub.client(false).await {
        Ok(client)=>Ok(client),
        Err(failure) if matches!(failure.code,"opencode_service_in_session" | "opencode_service_old" | "opencode_service_refused")=>{
            tracing::warn!(conversation,code=failure.code,"o Hangar não usa o serviço do OpenCode que está no ar");
            Ok(None)
        }
        Err(failure)=>Err(stop_failed(failure.detail)),
    }
}

/// Só subagente desta conversa: o id vem do cliente.
async fn own_subagent(hub:&Hub,client:&Client,conversation:&str,agent:&str) -> Result<(),RuntimeError> {
    let unread = |error:CallError|RuntimeError::new(if error.status().is_some() { "opencode_service_refused" } else { "opencode_service_failed" },&error.to_string());
    match hub.depth(client,agent,conversation).await.map_err(unread)? {
        Some(1..)=>Ok(()),
        _=>Err(RuntimeError::new("erro_subagente_inexistente","o subagente não é desta conversa")),
    }
}

/// Para um subagente e o que ele abriu; `false` é que nada dele rodava.
pub async fn stop_subagent(hub:&Hub,client:&Client,conversation:&str,agent:&str) -> Result<bool,RuntimeError> {
    own_subagent(hub,client,conversation,agent).await?;
    stop(hub,client,agent).await
}

/// Mensagem da pessoa direto ao subagente, rodando ou não.
pub async fn tell_subagent(hub:&Hub,client:&Client,conversation:&str,agent:&str,message:&str,text:&str) -> Result<(),RuntimeError> {
    own_subagent(hub,client,conversation,agent).await?;
    match call_again(client,"POST",&format!("/api/session/{agent}/prompt"),Some(&json!({"id":message,"text":text}))).await {
        Ok(_)=>Ok(()),
        Err(error @ CallError::Refused { .. })=>Err(RuntimeError::new("erro_subagente_mensagem_recusada",&error.to_string())),
        Err(CallError::NotSent(detail))=>Err(RuntimeError::new("opencode_service_failed",&detail)),
        Err(CallError::Unknown(detail))=>Err(RuntimeError::new("erro_subagente_mensagem_sem_resposta",&detail)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Família de conversas do serviço de mentira. Quem é parado sai na hora e acorda a de cima `delay` consultas depois.
    #[derive(Default)]
    struct Tree { parents:BTreeMap<&'static str,&'static str>, active:BTreeSet<String>, waking:Vec<(u32,String)>, delay:u32, stuck:bool, stopped:Vec<String>, sent:Vec<Value> }

    impl Tree {
        fn client(tree:&Arc<Mutex<Self>>) -> Client {
            let tree = tree.clone();
            Client::fake(move|method,path,body|{
                let mut tree = tree.lock().unwrap();
                if path == "/api/session/active" {
                    let due:Vec<String> = tree.waking.iter().filter(|(left,_)|*left == 0).map(|(_,id)|id.clone()).collect();
                    tree.active.extend(due);
                    tree.waking.retain(|(left,_)|*left > 0);
                    for (left,_) in &mut tree.waking { *left -= 1; }
                    return Ok(json!({"data":tree.active.iter().map(|id|(id.clone(),json!({"type":"running"}))).collect::<serde_json::Map<_,_>>()}));
                }
                let mut parts = path.trim_start_matches("/api/session/").split('/');
                let (id,action) = (parts.next().unwrap().to_owned(),parts.next());
                match action {
                    None => Ok(json!({"data":{"id":id,"parentID":tree.parents.get(id.as_str())}})),
                    Some("interrupt") => {
                        tree.stopped.push(id.clone());
                        let running = if tree.stuck { tree.active.contains(&id) } else { tree.active.remove(&id) };
                        let above = tree.parents.get(id.as_str()).map(|above|(*above).to_owned());
                        let delay = tree.delay;
                        if running && !tree.stuck { tree.waking.extend(above.map(|above|(delay,above))); }
                        Ok(json!({"interrupted":running}))
                    }
                    Some(_) => { assert_eq!(method,"POST"); tree.sent.push(body.unwrap().clone()); Ok(json!({"data":{}})) }
                }
            })
        }

        fn new(active:&[&str],delay:u32) -> Arc<Mutex<Self>> {
            Arc::new(Mutex::new(Self { parents:BTreeMap::from([("ses_a","ses_root"),("ses_b","ses_root"),("ses_deep","ses_a")]),
                active:active.iter().map(|id|(*id).to_owned()).collect(),delay,..Self::default() }))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn closing_leaves_nobody_running_even_when_a_stopped_child_wakes_the_one_above() {
        for delay in [0,1,3] {
            let tree = Tree::new(&["ses_root","ses_a","ses_b","ses_deep","ses_other"],delay);
            let hub = Hub::connected(Tree::client(&tree));
            interrupt_all(&hub,"ses_root").await.unwrap();
            let tree = tree.lock().unwrap();
            assert_eq!(tree.active,BTreeSet::from(["ses_other".to_owned()]),"{delay}");
            assert!(tree.waking.is_empty(),"{delay}");
            let first = |id:&str|tree.stopped.iter().position(|one|one == id).unwrap();
            assert_eq!(first("ses_root"),0);
            assert!(first("ses_deep") < first("ses_a"),"da mais funda para cima");
            assert_eq!(tree.stopped.last().map(String::as_str),Some("ses_root"));
            assert!(!tree.stopped.iter().any(|id|id == "ses_other"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_a_subagent_stops_what_it_opened_and_only_its_parent_wakes() {
        let tree = Tree::new(&["ses_a","ses_b","ses_deep"],0);
        let client = Tree::client(&tree);
        let hub = Hub::connected(client.clone());
        assert!(stop_subagent(&hub,&client,"ses_root","ses_a").await.unwrap());
        // A de cima acorda, como no próprio OpenCode.
        client.call("GET","/api/session/active",None).await.unwrap();
        assert_eq!(tree.lock().unwrap().active,BTreeSet::from(["ses_b".to_owned(),"ses_root".to_owned()]));
        assert!(!stop_subagent(&hub,&client,"ses_root","ses_a").await.unwrap(),"nada dele roda");
    }

    #[tokio::test(start_paused = true)]
    async fn a_subagent_that_does_not_stop_is_a_failure_and_not_a_wait_without_end() {
        let tree = Tree::new(&["ses_a"],0);
        tree.lock().unwrap().stuck = true;
        let hub = Hub::connected(Tree::client(&tree));
        let started = Instant::now();
        assert_eq!(interrupt_all(&hub,"ses_root").await.unwrap_err().code,"opencode_stop_failed");
        assert!(started.elapsed() >= STOP_LIMIT && started.elapsed() < 2 * STOP_LIMIT);
    }

    #[tokio::test(start_paused = true)]
    async fn stop_and_talk_refuse_what_is_not_a_subagent_of_the_conversation() {
        let tree = Tree::new(&["ses_root","ses_other"],0);
        let client = Tree::client(&tree);
        let hub = Hub::connected(client.clone());
        for agent in ["ses_root","ses_other","ses_../x",""] {
            assert_eq!(stop_subagent(&hub,&client,"ses_root",agent).await.unwrap_err().code,"erro_subagente_inexistente","{agent}");
            assert_eq!(tell_subagent(&hub,&client,"ses_root",agent,"msg_1","oi").await.unwrap_err().code,"erro_subagente_inexistente","{agent}");
        }
        { let tree = tree.lock().unwrap(); assert!(tree.stopped.is_empty() && tree.sent.is_empty()); }
        tell_subagent(&hub,&client,"ses_root","ses_deep","msg_1","oi").await.unwrap();
        assert_eq!(tree.lock().unwrap().sent,[json!({"id":"msg_1","text":"oi"})]);
    }

    #[tokio::test]
    async fn a_message_with_a_lost_answer_is_repeated_with_the_same_id_and_a_refusal_keeps_its_reason() {
        let refusal = CallError::Refused { status:400,tag:"Bad".into(),message:"modelo indisponível".into() };
        let lost = || Err(CallError::Unknown("queda".into()));
        for (answers,code,times) in [(vec![lost(),Ok(Value::Null)],None,2),(vec![lost(),lost()],Some("erro_subagente_mensagem_sem_resposta"),2),
            (vec![Err(refusal)],Some("erro_subagente_mensagem_recusada"),1)] {
            let (answers,sent) = (Arc::new(Mutex::new(answers)),Arc::new(Mutex::new(Vec::new())));
            let client = {
                let sent = sent.clone();
                Client::fake(move|_,path,body|{
                    if !path.ends_with("/prompt") { return Ok(json!({"data":{"parentID":"ses_root"}})); }
                    sent.lock().unwrap().push(body.unwrap()["id"].clone());
                    answers.lock().unwrap().remove(0)
                })
            };
            let done = tell_subagent(&Hub::connected(client.clone()),&client,"ses_root","ses_a","msg_1","oi").await;
            assert_eq!(done.as_ref().err().map(|error|error.code.as_str()),code);
            assert_eq!(*sent.lock().unwrap(),vec![json!("msg_1");times]);
            if code == Some("erro_subagente_mensagem_recusada") { assert_eq!(done.unwrap_err().message,"modelo indisponível"); }
        }
    }

    fn answer(input:u64) -> Value {
        json!({"type":"assistant","model":{"providerID":"venice","id":"deepseek"},"tokens":{"input":input,"output":120,"reasoning":35,"cache":{"read":0,"write":0}}})
    }

    #[test]
    fn the_context_is_the_whole_of_the_newest_answer_that_used_tokens() {
        let messages = json!([{"type":"idle"},{"type":"assistant","tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}},{"type":"assistant"},answer(26_327),answer(9)]);
        assert_eq!(last_use(&messages),Some(Use::Answer { model:"venice/deepseek".into(),used:26_482 }));
        assert_eq!(last_use(&json!([{"type":"user"}])),None);
    }

    #[test]
    fn a_finished_compaction_empties_the_context_until_the_next_answer() {
        let compaction = |status:&str|json!({"type":"compaction","status":status,"tokens":{"input":900}});
        assert_eq!(last_use(&json!([compaction("completed"),answer(900)])),Some(Use::Compacted));
        for status in ["running","failed"] { assert!(matches!(last_use(&json!([compaction(status),answer(900)])),Some(Use::Answer { .. })),"{status}"); }
    }
}
