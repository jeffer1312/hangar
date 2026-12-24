//! Subagentes da conversa. Uma tarefa por sessão segue as filhas, em qualquer profundidade: guarda a conversa de cada
//! uma onde o leitor do Claude a procura e diz ao motor quem está rodando.
use super::*;
use crate::groups::link_state::blocking;
use futures_util::{StreamExt,TryStreamExt};
use hangar_opencode::events::MAX_DEPTH;
use std::path::Path;

/// Filha rodando é relida no máximo uma vez neste intervalo, e uma por vez na sessão.
const READ_EVERY:Duration = Duration::from_secs(2);
const PAGE:usize = 200;
/// Consultas ao mesmo tempo ao refazer a lista das filhas.
const PARALLEL:usize = 8;

pub(super) enum Note {
    /// A conversa ficou pronta: o que as filhas fizeram sem a ligação sai do próprio OpenCode.
    Up(Client),
    Down,
    /// O serviço não voltou.
    Lost,
    /// `cost`: em US$, o total da conversa dela até aqui.
    Event { child:String, kind:String, at:i64, cost:Option<f64> },
}

#[derive(Default)]
struct Child {
    state:&'static str,
    start:Option<i64>,
    end:Option<i64>,
    mirror:Option<Mirror>,
    due:Option<Instant>,
    read:Option<Instant>,
    /// Espera da última leitura que falhou.
    wait:Option<Duration>,
    cost:f64,
    /// Fim ainda não dito ao motor: antes vai a última leitura, para quem para de olhar já ter a resposta.
    ending:bool,
}

impl Child {
    fn running(&self) -> bool { self.state == "running" }

    fn shown(&self) -> Value { json!({"state":self.state,"start_time":self.start,"end_time":self.end,"behind":self.wait.is_some()}) }

    fn soon(&mut self,now:Instant) {
        if self.due.is_none() { self.due = Some(self.read.map_or(now,|at|(at + READ_EVERY).max(now))); }
    }
}

struct Family {
    link:Arc<Link>,
    lines:mpsc::Sender<IoEvent>,
    client:Option<Client>,
    children:BTreeMap<String,Child>,
    /// Quando reler do OpenCode quem são as filhas e como estão.
    restore:Option<Instant>,
    /// Espera da última vez que a lista falhou.
    wait:Option<Duration>,
    /// Custo das filhas que o motor já tem.
    spent:f64,
}

/// Termina junto com o leitor da conversa, que é quem manda os avisos.
pub(super) async fn follow(link:Arc<Link>,mut notes:mpsc::UnboundedReceiver<Note>,lines:mpsc::Sender<IoEvent>) -> Option<()> {
    let mut family = Family { link,lines,client:None,children:BTreeMap::new(),restore:None,wait:None,spent:0.0 };
    loop {
        let next = family.next();
        tokio::select! {
            biased;
            note = notes.recv() => family.take(note?).await?,
            () = sleep_until(next) => family.work().await?,
        }
    }
}

impl Family {
    fn next(&self) -> Option<Instant> {
        self.client.as_ref()?;
        self.children.values().filter_map(|child|child.due).chain(self.restore).min()
    }

    async fn take(&mut self,note:Note) -> Option<()> {
        match note {
            Note::Up(client)=>{ self.client = Some(client); (self.restore,self.wait) = (Some(Instant::now()),None); }
            Note::Down=>{
                self.client = None;
                // Sem a última leitura, o fim sai assim mesmo.
                if self.children.values().any(|child|child.ending) { self.tell().await?; }
                // Filha rodando não fica sem fim: o serviço volta, e a releitura diz o que sobrou dela.
                if self.children.values().any(Child::running) { self.link.wake(); }
            }
            Note::Lost=>{ self.client = None; self.forget().await?; }
            Note::Event { child,kind,cost,.. } if kind == SPENT=>{
                if let Some((child,cost)) = self.children.get_mut(&child).zip(cost) { child.cost = cost; self.tell_spent().await?; }
            }
            Note::Event { child,kind,at,.. }=>self.event(child,&kind,at).await?,
        }
        Some(())
    }

    async fn event(&mut self,id:String,kind:&str,at:i64) -> Option<()> {
        let now = Instant::now();
        let state = match kind {
            "session.execution.started" => "running",
            "session.execution.succeeded" => "completed",
            "session.execution.failed" => "failed",
            "session.execution.interrupted" => "stopped",
            kind if child_wrote(kind) => {
                if let Some(child) = self.children.get_mut(&id).filter(|child|child.running()) { child.soon(now); }
                return Some(());
            }
            _ => return Some(()),
        };
        if !valid_id("ses_",&id) { return Some(()); }
        let child = self.children.entry(id.clone()).or_default();
        child.state = state;
        if !child.running() {
            (child.end,child.ending,child.due,child.wait) = (Some(at),true,Some(now),None);
            return Some(());
        }
        (child.start,child.end,child.ending) = (Some(at),None,false);
        child.soon(now);
        let line = told(&id,child);
        emit(&self.lines,line).await
    }

    /// Uma tarefa por vez: refazer a lista das filhas, ou ler a conversa de quem espera há mais tempo.
    async fn work(&mut self) -> Option<()> {
        let Some(client) = self.client.clone() else { return Some(()) };
        let now = Instant::now();
        if self.restore.is_some_and(|at|at <= now) { self.restore = None; return self.recover(&client).await; }
        let due = self.children.iter_mut().filter(|(_,child)|child.due.is_some_and(|at|at <= now));
        let Some((id,child)) = due.min_by_key(|(_,child)|child.due) else { return Some(()) };
        child.due = None;
        let (ended,behind) = (!child.running(),child.wait.is_some());
        match self.link.refresh(&client,id,&mut child.mirror,ended).await {
            Ok(())=>child.wait = None,
            Err(trouble)=>{
                stale(&self.link,Some(id.as_str()),&trouble);
                if trouble.passes() {
                    let wait = next_wait(child.wait);
                    (child.wait,child.due) = (Some(wait),Some(Instant::now() + wait));
                } else { (child.wait,child.mirror) = (None,None); }
            }
        }
        child.read = Some(Instant::now());
        if !std::mem::take(&mut child.ending) && behind == child.wait.is_some() { return Some(()); }
        let line = told(id,child);
        emit(&self.lines,line).await
    }

    async fn recover(&mut self,client:&Client) -> Option<()> {
        let found = match self.link.family(client).await {
            Ok(found)=>found,
            Err(trouble)=>{
                tracing::warn!(conversation=%self.link.setup.conversation,code=trouble.code(),cause=trouble.cause(),"lista de subagentes do OpenCode não lida");
                let wait = next_wait(self.wait);
                (self.restore,self.wait) = (Some(Instant::now() + wait),Some(wait));
                // Sem nenhuma conhecida, "não sei" não pode virar "nenhuma".
                return if self.children.is_empty() { Some(()) } else { self.forget().await };
            }
        };
        self.wait = None;
        let now = Instant::now();
        let mut known = std::mem::take(&mut self.children);
        for Found { id,state,start,end,cost,behind } in found {
            let mut child = known.remove(&id).unwrap_or_default();
            (child.state,child.start,child.end,child.cost) = (state,start,end,cost);
            if child.running() { child.soon(now); }
            else if behind { child.due = Some(now); }
            else { (child.due,child.wait,child.mirror) = (None,None,None); }
            self.children.insert(id,child);
        }
        self.tell().await?;
        self.tell_spent().await
    }

    /// O OpenCode guarda o custo de cada conversa separado: o da principal não traz o das filhas.
    async fn tell_spent(&mut self) -> Option<()> {
        let spent = self.children.values().map(|child|child.cost).sum::<f64>();
        if std::mem::replace(&mut self.spent,spent) == spent { return Some(()); }
        emit(&self.lines,json!({"type":"opencode_spent","cost":spent})).await
    }

    /// Sem resposta do OpenCode, ninguém fica rodando por palpite. Quem ainda roda volta na próxima releitura.
    async fn forget(&mut self) -> Option<()> {
        for child in self.children.values_mut().filter(|child|child.running()) {
            (child.state,child.end,child.due) = ("stopped",Some(chrono::Utc::now().timestamp_millis()),None);
        }
        self.tell().await
    }

    async fn tell(&mut self) -> Option<()> {
        for child in self.children.values_mut() { child.ending = false; }
        let all:serde_json::Map<String,Value> = self.children.iter().map(|(id,child)|(id.clone(),child.shown())).collect();
        emit(&self.lines,json!({"type":"opencode_children","children":all})).await
    }
}

fn told(id:&str,child:&Child) -> Value { json!({"type":"opencode_child","id":id,"child":child.shown()}) }

struct Found { id:String, state:&'static str, start:Option<i64>, end:Option<i64>, cost:f64, behind:bool }

/// Estado, começo e fim da última execução, em ms. As versões antigas não dizem quando ela começou.
fn judged(info:&Value,active:bool) -> (&'static str,Option<i64>,Option<i64>) {
    let ms = |name:&str|info["time"][name].as_i64();
    let (busy,idle) = (ms("busy"),ms("idle"));
    if active { return ("running",busy.or_else(||idle.map(|at|at + 1)).or_else(||ms("created")),None); }
    // Começou depois do último fim e não roda mais: a queda levou a execução, e o desfecho gravado é o da anterior.
    let cut = busy.zip(idle).is_some_and(|(busy,idle)|busy > idle);
    let state = match info["outcome"].as_str() { Some("succeeded") if !cut => "completed", Some("failed") if !cut => "failed", _ => "stopped" };
    (state,busy,idle.filter(|_|!cut).or_else(||ms("updated")))
}

/// O `.meta.json` é gravado depois da última leitura: mais velho que o fim, a cópia parou antes dele ou ainda deve um aviso.
fn copied(meta:&Path,end:Option<i64>) -> bool {
    let at = std::fs::metadata(meta).and_then(|meta|meta.modified()).ok().and_then(|at|at.duration_since(std::time::UNIX_EPOCH).ok());
    at.is_some_and(|at|end.is_none_or(|end|at.as_millis() as i64 >= end))
}

async fn children_of(client:&Client,parent:&str) -> Result<Vec<Value>,CallError> {
    let (mut out,mut path) = (Vec::new(),format!("/api/session?parentID={parent}&limit={PAGE}"));
    loop {
        let mut page = client.call("GET",&path,None).await?;
        let Some(Value::Array(list)) = page.get_mut("data").map(Value::take) else { return Ok(out) };
        let whole = list.len() == PAGE;
        out.extend(list);
        let Some(next) = page["cursor"]["next"].as_str().filter(|_|whole) else { return Ok(out) };
        path = format!("/api/session?limit={PAGE}&cursor={}",segment(next));
    }
}

impl Link {
    fn child_file(&self,id:&str) -> PathBuf { crate::subagents::claude_agent_file(&self.setup.mirror,id) }

    /// Todas as filhas da conversa. O OpenCode lista só as diretas, uma página por vez.
    async fn family(&self,client:&Client) -> Result<Vec<Found>,Trouble> {
        let active = client.call("GET","/api/session/active",None).await?;
        let (mut found,mut level) = (Vec::new(),vec![self.setup.conversation.clone()]);
        for _ in 1..MAX_DEPTH {
            // Os futuros montados antes: um closure dentro do stream tira o `Send` da tarefa.
            let pending:Vec<_> = level.iter().map(|parent|children_of(client,parent)).collect();
            let infos:Vec<Vec<Value>> = futures_util::stream::iter(pending).buffered(PARALLEL).try_collect().await?;
            let mut below = Vec::new();
            for info in infos.into_iter().flatten() {
                let Some(id) = info["id"].as_str().filter(|id|valid_id("ses_",id)) else { continue };
                let (state,start,end) = judged(&info,active["data"].get(id).is_some());
                found.push(Found { id:id.to_owned(),state,start,end,cost:info["cost"].as_f64().unwrap_or(0.0),behind:false });
                below.push(id.to_owned());
            }
            if below.is_empty() { break; }
            level = below;
        }
        let metas:Vec<_> = found.iter().map(|one|self.child_file(&one.id).with_extension("meta.json")).collect();
        Ok(blocking(move||{
            for (one,meta) in found.iter_mut().zip(metas) { one.behind = !copied(&meta,one.end); }
            Ok(found)
        }).await?)
    }

    /// Põe em dia a conversa de uma filha. Encerrada, solta a memória da cópia.
    async fn refresh(&self,client:&Client,id:&str,slot:&mut Option<Mirror>,ended:bool) -> Result<(),Trouble> {
        let path = self.child_file(id);
        if slot.is_none() {
            let (file,session,cwd) = (path.clone(),id.to_owned(),self.setup.cwd.clone());
            let opened = blocking(move||{ let mirror = Mirror::open(&file,&session,&cwd)?; mirror.create()?; Ok(mirror) }).await?;
            // Encerrada, a ficha espera a leitura: a hora dela diz até onde a cópia foi.
            if !ended { self.describe(client,id,&path,false).await?; }
            *slot = Some(opened);
        }
        let Some(mirror) = slot else { return Ok(()) };
        self.sync(client,id,mirror).await?;
        if ended { self.describe(client,id,&path,mirror.waits()).await?; *slot = None; }
        Ok(())
    }

    /// `waits`: um subagente dela espera trabalho de fundo, que pode se perder com o serviço. Cada volta confere de novo.
    async fn describe(&self,client:&Client,id:&str,path:&Path,waits:bool) -> Result<(),Trouble> {
        let found = client.call("GET",&format!("/api/session/{id}"),None).await.map_err(missing)?;
        let meta = json!({"agentType":found["data"]["agent"],"description":found["data"]["title"]}).to_string();
        let path = path.with_extension("meta.json");
        Ok(blocking(move||{
            super::super::queue::atomic_write(&path,meta.as_bytes())?;
            if waits { std::fs::File::options().write(true).open(&path)?.set_modified(std::time::UNIX_EPOCH)?; }
            Ok(())
        }).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT:&str = "ses_root";

    /// Serviço de mentira: a resposta de cada caminho agora, e os pedidos que chegaram.
    #[derive(Clone,Default)]
    struct Service { answers:Arc<Mutex<BTreeMap<String,Result<Value,CallError>>>>, calls:Arc<Mutex<Vec<String>>> }

    impl Service {
        fn set(&self,path:&str,answer:Result<Value,CallError>) { self.answers.lock().unwrap().insert(path.to_owned(),answer); }
        fn data(&self,path:&str,data:Value) { self.set(path,Ok(json!({"data":data}))); }

        fn client(&self) -> Client {
            let service = self.clone();
            Client::fake(move|_,path,_|{
                service.calls.lock().unwrap().push(path.to_owned());
                service.answers.lock().unwrap().get(path).cloned().unwrap_or_else(||Ok(json!({"data":[]})))
            })
        }

        /// A conversa da filha, da mais nova para a mais antiga.
        fn messages(&self,id:&str,messages:Value) { self.data(&messages_of(id),messages); }
        fn reads(&self,id:&str) -> usize { self.calls.lock().unwrap().iter().filter(|path|**path == messages_of(id)).count() }
    }

    fn messages_of(id:&str) -> String { format!("/api/session/{id}/message?order=desc&limit=4") }
    fn children_path(parent:&str) -> String { format!("/api/session?parentID={parent}&limit={PAGE}") }
    fn offline() -> Result<Value,CallError> { Err(CallError::Unknown("sem resposta".into())) }

    fn asked() -> Value { json!({"id":"msg_u","type":"user","time":{"created":1_000},"text":"leia"}) }
    fn answered(text:&str) -> Value {
        json!({"id":"msg_a","type":"assistant","time":{"created":2_000,"completed":3_000},"finish":"stop","content":[{"type":"text","text":text}]})
    }

    struct Bench { _dir:tempfile::TempDir, service:Service, family:Family, lines:mpsc::Receiver<IoEvent> }

    impl Bench {
        fn new() -> Self {
            let (dir,service) = (tempfile::tempdir().unwrap(),Service::default());
            let setup = Setup { conversation:ROOT.into(),cwd:"/w".into(),mirror:dir.path().join("ses_root.jsonl"),create:Value::Null,environment:BTreeMap::new(),start:false };
            let link = Arc::new(Link { hub:Arc::new(Hub::connected(service.client())),setup,client:Mutex::default(),asked:AtomicBool::new(false),
                again:AtomicBool::new(false),retry:Notify::new(),window:Mutex::default(),limits:tokio::sync::Mutex::default() });
            let (tx,lines) = mpsc::channel(64);
            Self { _dir:dir,service,family:Family { link,lines:tx,client:None,children:BTreeMap::new(),restore:None,wait:None,spent:0.0 },lines }
        }

        async fn up(&mut self) { let client = self.service.client(); self.family.take(Note::Up(client)).await.unwrap(); self.family.work().await.unwrap(); }
        async fn event(&mut self,child:&str,kind:&str,at:i64) { self.family.take(Note::Event { child:child.into(),kind:format!("session.{kind}"),at,cost:None }).await.unwrap(); }
        async fn spends(&mut self,child:&str,cost:f64) { self.family.take(Note::Event { child:child.into(),kind:SPENT.into(),at:1,cost:Some(cost) }).await.unwrap(); }
        async fn work(&mut self) { self.family.work().await.unwrap(); }
        fn line(&mut self) -> Option<Value> { match self.lines.try_recv() { Ok(IoEvent::Line(line)) => Some(line), _ => None } }
        fn file(&self,id:&str) -> String { std::fs::read_to_string(self.family.link.child_file(id)).unwrap_or_default() }
    }

    fn states(line:&Value) -> BTreeMap<String,String> {
        line["children"].as_object().unwrap().iter().map(|(id,child)|(id.clone(),child["state"].as_str().unwrap().to_owned())).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_running_child_is_read_in_rhythm_and_once_more_at_its_end() {
        let mut bench = Bench::new();
        bench.up().await;
        assert_eq!(bench.line(),Some(json!({"type":"opencode_children","children":{}})));
        bench.service.messages("ses_c",json!([asked()]));
        bench.service.data("/api/session/ses_c",json!({"agent":"explore","title":"Ler"}));
        bench.event("ses_c","execution.started",1_000).await;
        assert_eq!(bench.line().unwrap()["child"],json!({"state":"running","start_time":1_000,"end_time":null,"behind":false}));
        bench.work().await;
        assert_eq!(bench.service.reads("ses_c"),1);
        // Rajada de ferramentas: uma leitura só, no próximo intervalo.
        for _ in 0..5 { bench.event("ses_c","tool.success",1_500).await; bench.work().await; }
        assert_eq!((bench.service.reads("ses_c"),bench.family.next()),(1,Some(Instant::now() + READ_EVERY)));
        tokio::time::advance(READ_EVERY).await;
        bench.work().await;
        assert_eq!((bench.service.reads("ses_c"),bench.family.next()),(2,None),"sem evento novo, nada a reler");
        // O fim não espera o intervalo, e só é dito depois da última leitura.
        bench.service.messages("ses_c",json!([answered("achei"),asked()]));
        bench.event("ses_c","execution.succeeded",9_000).await;
        assert!(bench.line().is_none());
        bench.work().await;
        assert_eq!(bench.line().unwrap(),json!({"type":"opencode_child","id":"ses_c","child":{"state":"completed","start_time":1_000,"end_time":9_000,"behind":false}}));
        assert_eq!((bench.service.reads("ses_c"),bench.family.next()),(3,None));
        assert!(bench.file("ses_c").contains("achei"));
        assert!(bench.family.children["ses_c"].mirror.is_none(),"a cópia encerrada sai da memória");
        let meta = std::fs::read_to_string(bench.family.link.child_file("ses_c").with_extension("meta.json")).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&meta).unwrap(),json!({"agentType":"explore","description":"Ler"}));
        bench.event("ses_c","tool.success",9_500).await;
        assert_eq!(bench.family.next(),None,"ferramenta atrasada não reabre a leitura");
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_is_told_even_when_the_last_read_fails_and_the_read_is_tried_again() {
        let mut bench = Bench::new();
        bench.up().await;
        bench.line();
        bench.service.set(&messages_of("ses_c"),offline());
        bench.event("ses_c","execution.started",1_000).await;
        bench.line();
        bench.event("ses_c","execution.failed",2_000).await;
        bench.work().await;
        assert_eq!(bench.line().unwrap()["child"],json!({"state":"failed","start_time":1_000,"end_time":2_000,"behind":true}));
        bench.service.messages("ses_c",json!([answered("tarde"),asked()]));
        tokio::time::advance(RETRY_FIRST).await;
        bench.work().await;
        assert_eq!(bench.line().unwrap()["child"]["behind"],false);
        assert!(bench.file("ses_c").contains("tarde"));
        assert_eq!(bench.family.next(),None);
    }

    #[tokio::test(start_paused = true)]
    async fn coming_back_reads_every_level_and_page_and_what_ended_meanwhile() {
        let mut bench = Bench::new();
        let done = |id:String|json!({"id":id,"outcome":"succeeded","time":{"created":1,"idle":5}});
        let first:Vec<Value> = (0..PAGE).map(|at|done(format!("ses_{at}"))).collect();
        bench.service.set(&children_path(ROOT),Ok(json!({"data":first,"cursor":{"next":"a/1"}})));
        bench.service.set(&format!("/api/session?limit={PAGE}&cursor=a%2F1"),Ok(json!({"data":[{"id":"ses_mid","outcome":"interrupted","time":{"created":1,"idle":7}}],"cursor":{"next":"a/2"}})));
        bench.service.data(&children_path("ses_mid"),json!([{"id":"ses_deep","time":{"created":3}}]));
        bench.service.data("/api/session/active",json!({"ses_deep":{"type":"running"}}));
        bench.service.messages("ses_deep",json!([asked()]));
        bench.service.messages("ses_mid",json!([answered("perdida"),asked()]));
        // Já copiadas depois do fim: não são relidas.
        for at in 0..PAGE {
            let meta = bench.family.link.child_file(&format!("ses_{at}")).with_extension("meta.json");
            std::fs::create_dir_all(meta.parent().unwrap()).unwrap();
            std::fs::write(&meta,"{}").unwrap();
        }
        bench.up().await;
        let all = states(&bench.line().unwrap());
        assert_eq!(all.len(),PAGE + 2);
        assert_eq!((all["ses_deep"].as_str(),all["ses_mid"].as_str(),all["ses_7"].as_str()),("running","stopped","completed"));
        assert_eq!(bench.family.children["ses_deep"].start,Some(3));
        while bench.family.next().is_some_and(|at|at <= Instant::now()) { bench.work().await; }
        assert_eq!((bench.service.reads("ses_deep"),bench.service.reads("ses_mid"),bench.service.reads("ses_0")),(1,1,0));
        assert!(bench.file("ses_mid").contains("perdida"));
        assert!(bench.line().is_none(),"reler não repete o estado que já foi dito");
    }

    #[tokio::test(start_paused = true)]
    async fn a_first_list_that_fails_does_not_say_there_is_nobody() {
        let mut bench = Bench::new();
        bench.service.set("/api/session/active",offline());
        bench.up().await;
        assert!(bench.line().is_none());
        bench.service.data("/api/session/active",json!({}));
        tokio::time::advance(RETRY_FIRST).await;
        bench.work().await;
        assert_eq!(bench.line(),Some(json!({"type":"opencode_children","children":{}})));
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_stays_running_when_the_service_does_not_answer() {
        let mut bench = Bench::new();
        bench.up().await;
        bench.line();
        bench.event("ses_c","execution.started",1_000).await;
        bench.line();
        // Queda: o serviço é chamado de volta, porque a filha rodando precisa de um fim.
        bench.family.take(Note::Down).await.unwrap();
        assert!(bench.family.link.asked.load(Ordering::Acquire));
        assert!(bench.line().is_none());
        // Voltou sem dizer quem roda.
        bench.service.set("/api/session/active",offline());
        bench.up().await;
        assert_eq!(states(&bench.line().unwrap())["ses_c"],"stopped");
        assert_eq!(bench.family.next(),Some(Instant::now() + RETRY_FIRST));
        // A releitura seguinte acerta quem ainda rodava.
        bench.service.data("/api/session/active",json!({"ses_c":{"type":"running"}}));
        bench.service.data(&children_path(ROOT),json!([{"id":"ses_c","time":{"created":1,"busy":4}}]));
        tokio::time::advance(RETRY_FIRST).await;
        bench.work().await;
        assert_eq!(states(&bench.line().unwrap())["ses_c"],"running");
        bench.family.take(Note::Lost).await.unwrap();
        assert_eq!(states(&bench.line().unwrap())["ses_c"],"stopped");
    }

    /// A neta esperava trabalho de fundo quando a filha acabou: só a volta do serviço diz se ele se perdeu.
    #[tokio::test(start_paused = true)]
    async fn an_ended_child_with_a_waiting_one_is_checked_again_when_the_service_comes_back() {
        let mut bench = Bench::new();
        let waiting = json!({"id":"msg_s","time":{"created":5_000},"type":"synthetic","text":"<background-result kind=\"subagent\" sessionID=\"ses_d\" state=\"running\" description=\"Ler\">\nesperando\n</background-result>",
            "metadata":{"source":"subagent","childID":"ses_d","agent":"explore","state":"completed"}});
        bench.service.data(&children_path(ROOT),json!([{"id":"ses_c","outcome":"succeeded","time":{"created":1,"idle":9}},{"id":"ses_e","outcome":"succeeded","time":{"created":1,"idle":9}}]));
        bench.service.messages("ses_c",json!([waiting,asked()]));
        bench.service.messages("ses_e",json!([asked()]));
        for _ in 0..2 {
            bench.up().await;
            while bench.family.next().is_some_and(|at|at <= Instant::now()) { bench.work().await; }
        }
        assert_eq!((bench.service.reads("ses_c"),bench.service.reads("ses_e")),(2,1));
    }

    #[tokio::test(start_paused = true)]
    async fn the_cost_of_every_child_is_added_up() {
        let mut bench = Bench::new();
        bench.service.data(&children_path(ROOT),json!([{"id":"ses_old","outcome":"succeeded","cost":0.5,"time":{"created":1,"idle":5}}]));
        bench.up().await;
        bench.line();
        assert_eq!(bench.line(),Some(json!({"type":"opencode_spent","cost":0.5})));
        bench.event("ses_new","execution.started",1_000).await;
        bench.line();
        bench.spends("ses_new",0.25).await;
        assert_eq!(bench.line(),Some(json!({"type":"opencode_spent","cost":0.75})));
        // O valor é o total da conversa dela, não uma parcela.
        bench.spends("ses_new",0.25).await;
        assert!(bench.line().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_fall_before_the_last_read_still_tells_the_end() {
        let mut bench = Bench::new();
        bench.up().await;
        bench.line();
        bench.event("ses_c","execution.interrupted",2_000).await;
        bench.family.take(Note::Down).await.unwrap();
        assert_eq!(states(&bench.line().unwrap())["ses_c"],"stopped");
        assert!(!bench.family.link.asked.load(Ordering::Acquire),"sem filha rodando, o serviço parado fica parado");
    }

    #[test]
    fn the_last_execution_is_judged_with_and_without_its_start() {
        let judge = |info:Value,active|judged(&info,active);
        assert_eq!(judge(json!({"outcome":"succeeded","time":{"created":1,"busy":4,"idle":9}}),false),("completed",Some(4),Some(9)));
        assert_eq!(judge(json!({"outcome":"failed","time":{"created":1,"idle":9}}),false),("failed",None,Some(9)));
        assert_eq!(judge(json!({"outcome":"succeeded","time":{"created":1,"updated":13,"busy":12,"idle":9}}),false),("stopped",Some(12),Some(13)));
        assert_eq!(judge(json!({"time":{"created":1,"updated":2}}),false),("stopped",None,Some(2)));
        assert_eq!(judge(json!({"outcome":"succeeded","time":{"created":1,"idle":9}}),true),("running",Some(10),None));
        assert_eq!(judge(json!({"time":{"created":1}}),true),("running",Some(1),None));
    }

    /// Só depois de a conversa ficar pronta: muitas filhas não seguram o primeiro envio.
    #[tokio::test(start_paused = true)]
    async fn the_children_wait_for_the_conversation() {
        let bench = Bench::new();
        let (link,(tx,mut lines),(notes,mut heard)) = (bench.family.link.clone(),mpsc::channel(64),mpsc::unbounded_channel());
        let reader = tokio::spawn(read(link,tx,notes));
        let ready = loop {
            let Some(IoEvent::Line(line)) = lines.recv().await else { panic!("o leitor parou") };
            if line["type"] == "opencode_link" { break line; }
        };
        assert_eq!(ready["up"],true);
        assert!(matches!(heard.recv().await,Some(Note::Up(_))));
        assert!(!bench.service.calls.lock().unwrap().iter().any(|path|path.contains("parentID")));
        reader.abort();
    }
}
