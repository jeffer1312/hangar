//! Transporte do OpenCode: o hub de eventos e a API HTTP do serviço local, vistos pelo ator como o cano dos outros.
//! O leitor mantém o espelho da conversa em dia e entrega eventos e retratos como linhas; o escritor executa os
//! pedidos na ordem e devolve sempre uma resposta. O serviço parado não encerra o transporte: a sessão espera por ele.
use super::cano::{IoEvent,IoTasks,UI_CAPACITY,WireFrame};
use super::protocol::*;
use hangar_opencode::client::{CallError,Client};
use hangar_opencode::events::{Hub,Signal};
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
    /// Janela do último modelo medido: o catálogo só é relido quando ele muda.
    window:Mutex<Option<(String,u64)>> }

enum Trouble { Gone, Mirror(String), Call(CallError) }

impl From<CallError> for Trouble { fn from(error:CallError) -> Self { Self::Call(error) } }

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
        let asked = AtomicBool::new(self.setup.start);
        let link = Arc::new(Link { hub:self.hub,setup:self.setup,client:Mutex::default(),asked,again:AtomicBool::new(false),retry:Notify::new(),window:Mutex::default() });
        let reader_task = {
            let (link,lines,mut stopped) = (link.clone(),lines.clone(),stopped.clone());
            tokio::spawn(async move { tokio::select! { _ = read(link,lines) => {}, _ = stopped.changed() => {} } })
        };
        let writer_task = {
            let mut stopped = stopped;
            tokio::spawn(async move { tokio::select! { () = write(link,commands,ui_commands,lines) => {}, _ = stopped.changed() => {} } })
        };
        IoTasks { writer,ui_writer,events,stop,preserve_threads:None,stop_outcome:None,reader_task,writer_task }
    }
}

impl Link {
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
                client.call("POST","/api/session",Some(&self.setup.create)).await?
            }
            Err(error)=>return Err(error.into()),
        };
        if let Err(error) = client.call("PUT",&self.path("/environment"),Some(&json!({"variables":self.setup.environment}))).await {
            if error.status().is_none() { return Err(error.into()); }
            tracing::warn!(conversation=%self.setup.conversation,cause=error.cause(),"o OpenCode não aceitou o ambiente da sessão; as ferramentas rodam no ambiente do serviço");
        }
        self.sync(client,mirror).await?;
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
            Some(Use::Answer { model,used })=>json!({"used":used,"size":self.window(client,&model).await?}),
        })
    }

    /// Janela do modelo; 0 quando o catálogo não a diz. O item do catálogo traz a chave do provedor: só o limite sai daqui.
    async fn window(&self,client:&Client,model:&str) -> Result<u64,CallError> {
        let known = self.window.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((_,size)) = known.filter(|(id,_)|id == model) { return Ok(size); }
        let path = format!("/api/model?{}",hangar_opencode::client::directory_query(&self.setup.cwd.to_string_lossy()));
        let found = client.call("GET",&path,None).await?;
        let models = found["data"].as_array().map(Vec::as_slice).unwrap_or_default();
        let size = models.iter().find(|one|model_id(one) == model).and_then(|one|one["limit"]["context"].as_u64()).unwrap_or(0);
        // Lista vazia é a pasta que o serviço ainda está lendo: essa não fica guardada.
        if !models.is_empty() { *self.window.lock().unwrap_or_else(PoisonError::into_inner) = Some((model.to_owned(),size)); }
        Ok(size)
    }

    /// Lê da mais nova até a última mensagem que já não muda e acrescenta o que faltar ao espelho.
    async fn sync(&self,client:&Client,mirror:&mut Mirror) -> Result<(),Trouble> {
        let anchor = mirror.anchor().map(str::to_owned);
        let mut found = Vec::new();
        let mut path = self.path("/message?order=desc&limit=4");
        'pages: loop {
            let mut page = client.call("GET",&path,None).await.map_err(|error|if error.status() == Some(404) { Trouble::Gone } else { error.into() })?;
            let Some(Value::Array(list)) = page.get_mut("data").map(Value::take) else { break };
            if list.is_empty() { break; }
            for message in list {
                // Da âncora para trás tudo já está gravado.
                if anchor.is_some() && message["id"].as_str() == anchor.as_deref() { break 'pages; }
                found.push(message);
            }
            let Some(next) = page["cursor"]["next"].as_str() else { break };
            path = self.path(&format!("/message?limit=50&cursor={}",percent_encoding::utf8_percent_encode(next,percent_encoding::NON_ALPHANUMERIC)));
        }
        found.reverse();
        mirror.append(&found).map(|_|()).map_err(|error|Trouble::Mirror(error.to_string()))
    }

    /// Executa os pedidos do quadro em ordem, parando no primeiro que falhar.
    async fn execute(&self,frame:&Value) -> (WriteOutcome,Value) {
        let line = |rest:Value| { let mut line = json!({"type":"opencode_reply","id":frame["id"]}); for (key,value) in rest.as_object().into_iter().flatten() { line[key] = value.clone(); } line };
        // A resposta vai mesmo sem envio: pedido do próprio motor não tem quem mais o encerre.
        let not_sent = || (WriteOutcome::NotWritten,line(json!({"ok":false,"not_sent":true})));
        let Some(client) = self.client() else { return not_sent() };
        for (at,call) in frame["calls"].as_array().into_iter().flatten().enumerate() {
            let (method,path) = (call["method"].as_str().unwrap_or_default(),call["path"].as_str().unwrap_or_default());
            let mut result = client.call(method,path,call.get("body")).await;
            // Com id próprio, repetir devolve a mesma mensagem: a resposta perdida não deixa o envio em dúvida.
            if frame["repeatable"] == true && matches!(result,Err(CallError::Unknown(_))) {
                result = match client.call(method,path,call.get("body")).await { Err(CallError::NotSent(detail))=>Err(CallError::Unknown(detail)),other=>other };
            }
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

/// Põe o espelho em dia; na falha que passa, devolve quando tentar de novo. `behind` é a espera da última falha: a primeira
/// e a volta vão ao motor, porque sem o espelho o chat para sem dizer por quê.
async fn catch_up(link:&Link,client:&Client,mirror:&mut Mirror,behind:&mut Option<Duration>,lines:&mpsc::Sender<IoEvent>) -> Option<Instant> {
    let Err(trouble) = link.sync(client,mirror).await else {
        if behind.take().is_some() { emit(lines,json!({"type":"opencode_behind"})).await; }
        return None;
    };
    stale(link,&trouble);
    if !trouble.passes() { return None; }
    let wait = behind.map_or(RETRY_FIRST,|wait|(wait * 2).min(RETRY_LAST));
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

async fn emit(lines:&mpsc::Sender<IoEvent>,line:Value) -> Option<()> { lines.send(IoEvent::Line(line)).await.ok() }

async fn read(link:Arc<Link>,lines:mpsc::Sender<IoEvent>) -> Option<()> {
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
        let sleep_until = |at:Option<Instant>| async move { match at { Some(at)=>tokio::time::sleep_until(at).await,None=>std::future::pending().await } };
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
                }
                Signal::Failed(failure)=>if link.asked.load(Ordering::Acquire) {
                    emit(&lines,json!({"type":"opencode_link","up":false,"code":failure.code,"detail":failure.detail})).await?;
                },
                Signal::Event(event)=>{
                    let Some(client) = link.client() else { continue };
                    let kind = event["type"].as_str().unwrap_or_default();
                    let own = event["data"]["sessionID"] == link.setup.conversation.as_str();
                    if own && kind == "session.execution.started" { busy = true; }
                    let (ended,gone) = (own && ends_turn(kind),own && kind == "session.deleted");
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
                    if ended { measure(&link,client,&lines); }
                    // Só outro pedido da pessoa volta a procurá-la.
                    else if gone { link.set_client(None); (waiting,dirty) = (Some(client),None); }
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
                measure(&link,client,&lines);
            }
            Err(trouble)=>{
                link.set_client(None);
                emit(&lines,down(&link,&trouble)).await?;
                if trouble.passes() { retry_at = Some(Instant::now() + retry_wait); retry_wait = (retry_wait * 2).min(RETRY_LAST); }
                else { owed = false; }
            }
        }
    }
}

fn stale(link:&Link,trouble:&Trouble) {
    tracing::warn!(conversation=%link.setup.conversation,code=trouble.code(),cause=trouble.cause(),"conversa do OpenCode fora de dia");
}

/// A conversa que não ficou pronta. Sem pedido da pessoa à espera, a falha que passa fica só no registro.
fn down(link:&Link,trouble:&Trouble) -> Value {
    stale(link,trouble);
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

async fn interrupt(client:&Client,session:&str) -> Result<(),CallError> {
    match client.call("POST",&format!("/api/session/{session}/interrupt"),Some(&json!({}))).await {
        Err(error) if error.status() != Some(404)=>Err(error),
        _=>Ok(()),
    }
}

/// Para a conversa e os subagentes dela antes de a sessão ser fechada. Serviço parado não tem o que parar.
pub async fn interrupt_all(hub:&Hub,conversation:&str) -> Result<(),RuntimeError> {
    let failed = |detail:String|RuntimeError::new("opencode_stop_failed",&format!("o OpenCode não confirmou a parada da conversa: {detail}"));
    let client = match hub.client(false).await {
        Ok(Some(client))=>client,
        Ok(None)=>return Ok(()),
        // O Hangar não usa esse serviço, então nenhum turno daqui roda nele.
        Err(failure) if matches!(failure.code,"opencode_service_in_session" | "opencode_service_old" | "opencode_service_refused")=>{
            tracing::warn!(conversation,code=failure.code,"sessão do OpenCode fechada sem falar com o serviço no ar");
            return Ok(());
        }
        Err(failure)=>return Err(failed(failure.detail)),
    };
    match interrupt(&client,conversation).await {
        Err(CallError::NotSent(_))=>return Ok(()),
        other=>other.map_err(|error|failed(error.to_string()))?,
    }
    // Só depois de parar a conversa: até ali ela ainda podia abrir um subagente.
    let active = client.call("GET","/api/session/active",None).await.map_err(|error|failed(error.to_string()))?;
    for id in active["data"].as_object().into_iter().flat_map(|found|found.keys()).filter(|id|*id != conversation) {
        if hub.belongs(&client,id,conversation).await.map_err(|error|failed(error.to_string()))? {
            interrupt(&client,id).await.map_err(|error|failed(error.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
