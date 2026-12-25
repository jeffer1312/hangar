//! Reabrir o Claude pelo spec (`reopen_claude_session`): um tmux falso que, no `new-session`, sobe um
//! processo de verdade chamado `claude` e responde como o tmux sobre ele. Nenhuma sessão viva, nenhum
//! `claude` real, nenhum `systemd-run`.
use hangar_server::accounts::environment::AccountEnvironment;
use hangar_server::list::mux::Mux;
use hangar_server::runtime::codex_terminal::{WatchConfig,Watcher};
use hangar_server::runtime::gateway::RuntimeRegistry;
use hangar_server::session_open::{ChangeReason,SessionChange,Surface};
use serde_json::{Value,json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const SID:&str = "11111111-1111-4111-8111-111111111111";
const FOOTER:&str = "\n❯ \n  ⏵⏵ accept edits on (shift+tab to cycle)\n";
const UNREADABLE_FOOTER:&str = "\n❯ \n";

struct Fixture { _dir:tempfile::TempDir, home:PathBuf, queue:PathBuf, state:PathBuf, tmux:PathBuf, cwd:PathBuf }

/// O tmux guarda a sessão em `state` (nome, pid, nascimento) e o ambiente em `state.env`; o `new-session`
/// grava os argumentos em `state.args`, sobe o `claude` e grava o registro nativo dele com a conversa.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let (home,state,tmux,cwd) = (root.join("home"),root.join("state"),root.join("fake-tmux"),root.join("work"));
    let queue = home.join(".claude/.hangar-queue");
    std::fs::create_dir_all(home.join(".claude/sessions")).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::write(state.with_extension("screen"),FOOTER).unwrap();
    let (s,sessions,c) = (state.display(),home.join(".claude/sessions").display().to_string(),cwd.display());
    crate::write_executable(&tmux,format!(r#"#!/bin/bash
S='{s}'
read_state() {{ [ -f "$S" ] && read -r NAME PID BORN < "$S"; }}
case "$1" in
  new-session)
    # `$S.hold`: a subida espera aqui até o teste soltar, e marca `$S.held`.
    while [ -f "$S.hold" ]; do : > "$S.held"; sleep 0.05; done
    printf '%s\n' "$@" > "$S.args"
    echo "$4" >> "$S.spawns"
    [ -f "$S.nospawn" ] && exit 1
    [ -f "$S.nospawn-once" ] && rm -f "$S.nospawn-once" && exit 1
    # `$S.next-screen`: a tela do pane que nasce agora; a do pane antigo fica até aqui.
    [ -f "$S.next-screen" ] && mv "$S.next-screen" "$S.screen"
    : > "$S.env"; prev=""; for a in "$@"; do [ "$prev" = "-e" ] && echo "$a" >> "$S.env"; prev="$a"; done
    # O processo leva o ambiente do `-e` e o que o `hangar-engine` poria; `$S.forge` sobrepõe (outra identidade).
    E=(); while IFS= read -r l; do E+=("$l"); done < "$S.env"
    last="${{@: -1}}"
    x=$(grep -oE -- 'hangar-engine --exec [^ ]+' <<<"$last" | cut -d' ' -f3); [ -n "$x" ] && E+=("CP_ENGINE=$x")
    x=$(grep -oE -- '--account [^ ]+' <<<"$last" | cut -d' ' -f2); [ -n "$x" ] && E+=("CP_ENGINE_ACCOUNT=$x")
    x=$(grep -oE -- '--service-tier [^ ]+' <<<"$last" | cut -d' ' -f2); [ -n "$x" ] && E+=("CP_ENGINE_SERVICE_TIER=$x")
    [ -f "$S.forge" ] && while IFS= read -r l; do E+=("$l"); done < "$S.forge"
    # `$S.stubborn`: este `claude` ignora o SIGTERM (só esta subida).
    pre=''; [ -f "$S.stubborn" ] && pre='trap "" TERM; ' && rm -f "$S.stubborn"
    # `$S.shell`: o `claude` roda este script (um comando no shell dele).
    run='exec -a claude sleep 120'; [ -f "$S.shell" ] && run="exec -a claude /bin/bash $S.shell"
    # `$S.dies`: o `claude` sai sozinho com código 1 pouco depois de subir (login vencido), passada a janela de nascimento.
    [ -f "$S.dies" ] && run="exec -a claude /bin/bash -c 'sleep 1.5; exit 1'"
    env -u CLAUDE_CONFIG_DIR "${{E[@]}}" bash -c "${{pre}}${{run}}" </dev/null >/dev/null 2>&1 &
    pid=$!; for i in $(seq 100); do tr '\0' ' ' < /proc/$pid/cmdline | grep -q '^claude ' && break; sleep 0.01; done
    echo "$4 $pid 1700000100" > "$S"
    sid=$(printf '%s\n' "$@" | grep -oE -- '--(resume|session-id) [0-9a-f-]{{36}}' | head -1 | cut -d' ' -f2); [ -n "$sid" ] || sid='{SID}'
    # O registro nativo vai à pasta da conta em que o processo roda.
    dir='{sessions}'; for l in "${{E[@]}}"; do case "$l" in CLAUDE_CONFIG_DIR=*) dir="${{l#CLAUDE_CONFIG_DIR=}}/sessions";; esac; done
    mkdir -p "$dir"; echo "{{\"pid\":$pid,\"sessionId\":\"$sid\"}}" > "$dir/$pid.json";;
  has-session) read_state && [ "$3" = "=$NAME" ];;
  # O shell escondido `term-<nome>` existe enquanto houver `$S.term`.
  kill-session) case "$3" in *term-*) rm -f "$S.term";; *) read_state && kill "$PID" 2>/dev/null; rm -f "$S";; esac;;
  show-options) [ -f "$S.term" ] && [ "$4" = "=term-s1:" ] && echo 1;;
  # O cliente de controle do Hangar sempre ligado; `$S.attached`: também um terminal de verdade.
  list-clients) read_state || exit 1; echo 'attached,control-mode,UTF-8'; if [ -f "$S.attached" ]; then echo 'attached,focused,UTF-8'; fi;;
  # `$S.keys`: o pane aceita o que se digita nele (a vida nova entrega a fila).
  load-buffer) [ -f "$S.keys" ] && cat >/dev/null && read_state;;
  # `$S.sent`: cada tecla e colagem que chegou ao pane.
  send-keys|paste-buffer) echo "$@" >> "$S.sent"; [ -f "$S.keys" ] && read_state;;
  list-panes) read_state && printf '%s\t1\t%s\t%s\t%%7\t\tclaude\t%s\t0\t0\n' "$NAME" "$PID" '{c}' "$BORN";;
  show-environment) grep "^$4=" "$S.env" || exit 1;;
  set-environment) echo "$4=$5" >> "$S.env";;
  display-message)
    read_state || {{ printf "can't find session: %s\n" "$4" >&2; exit 1; }}
    case "$5" in
      '#{{pane_pid}}') echo "$PID";;
      $'#{{session_name}}\t#{{pane_id}}\t#{{session_created}}') printf '%s\t%%7\t%s\n' "$NAME" "$BORN";;
      # `$S.copy`: alguém rolando o histórico do pane.
      '#{{session_name}}'*) printf '%s\t%%7\t%s\t%s\t0\t%s\t0\n' "$NAME" "$BORN" "$PID" "$(if [ -f "$S.copy" ]; then echo 1; else echo 0; fi)";;
      '#{{pane_pid}}'*) printf '%s\t%s\t%%7\t%s\n' "$PID" "$NAME" "$BORN";;
      # Com `remain-on-exit`, o pane do processo que saiu fica morto, com a tela.
      '#{{pane_dead}}'*) if [ -n "$(tr -d '\0' < /proc/$PID/cmdline 2>/dev/null)" ]; then printf '0\t\n'; else printf '1\t1\n'; fi;;
      # `MODS_FORMATS`: fora do modo de cópia, sem tela alternativa.
      '#{{mouse_sgr_flag}}'*) echo '0|0|0|160|45';;
      *) exit 1;;
    esac;;
  capture-pane) cat "$S.screen";;
  set-option) echo "$@" >> "$S.options";;
  *) exit 1;;
esac
"#));
    Fixture { _dir:dir,home,queue,state,tmux,cwd }
}

impl Fixture {
    async fn registry(&self) -> Arc<RuntimeRegistry> {
        // `hangar-engine` falso à frente: a sessão de motor não depende do que esta máquina tem instalado.
        let bin = self.home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        crate::write_executable(&bin.join("hangar-engine"),"#!/bin/sh\nexit 0\n");
        let path = format!("{}:{}",bin.display(),std::env::var("PATH").unwrap());
        let map = [("HOME",self.home.to_string_lossy().into_owned()),("PATH",path)].into_iter().map(|(k,v)|(k.to_owned(),v)).collect();
        let registry = crate::runtime_open::registry_with(|registry|registry.with_codex_environment(AccountEnvironment::from_map(map))).await;
        registry.bind_watcher(Arc::new(Watcher::new(WatchConfig { home:self.home.clone(),queue_dir:self.queue.clone(),
            mux:Mux::with_program(&self.tmux,Duration::from_secs(5)),mux_program:self.tmux.clone().into_os_string() }).with_scope_probe(Vec::new)));
        registry
    }
    /// O spec gravado de `s1` em terminal e o registro que o reabre.
    async fn reopening_registry(&self,key:&str) -> Arc<RuntimeRegistry> {
        let spec = json!({"version":1,"key":key,"name":"s1","cwd":self.cwd,"provider":"claude","surface":"terminal","account":{"kind":"default"},
            "account_source":"default","model":null,"effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,
            "customizations":null,"jev":false,"read_only":false,"worktree":null,"creator":null,"created_at":1.0});
        std::fs::create_dir_all(self.home.join(".hangar/session-specs")).unwrap();
        std::fs::write(self.home.join(format!(".hangar/session-specs/{key}.json")),spec.to_string()).unwrap();
        let registry = crate::runtime_open::registry_with(|registry|registry
            .with_codex_environment(AccountEnvironment::from_map([("HOME".to_owned(),self.home.to_string_lossy().into_owned()),("PATH".to_owned(),std::env::var("PATH").unwrap())].into()))
            .with_terms(Arc::new(hangar_server::term::Terms::default()))).await;
        registry.bind_watcher(Arc::new(Watcher::new(WatchConfig { home:self.home.clone(),queue_dir:self.queue.clone(),
            mux:Mux::with_program(&self.tmux,Duration::from_secs(5)),mux_program:self.tmux.clone().into_os_string() }).with_scope_probe(Vec::new)));
        registry
    }
    fn sidecar_path(&self,name:&str) -> PathBuf { self.home.join(format!(".hangar/claude-headless/{name}.json")) }
    fn put_sidecar(&self,meta:Value) {
        std::fs::create_dir_all(self.home.join(".hangar/claude-headless")).unwrap();
        std::fs::write(self.sidecar_path(meta["name"].as_str().unwrap()),meta.to_string()).unwrap();
    }
    fn transcript(&self) {
        let dir = self.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&self.cwd.to_string_lossy()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{SID}.jsonl")),"{\"type\":\"user\"}\n").unwrap();
    }
    fn args(&self) -> Vec<String> { std::fs::read_to_string(self.state.with_extension("args")).unwrap_or_default().lines().map(str::to_owned).collect() }
    /// Quantos `new-session` o multiplexador falso recebeu.
    fn spawns(&self) -> usize { std::fs::read_to_string(self.state.with_extension("spawns")).unwrap_or_default().lines().count() }
    fn agent(&self) -> Option<u32> { std::fs::read_to_string(&self.state).ok()?.split_whitespace().nth(1)?.parse().ok() }
    fn finish(&self) { if let Some(pid) = self.agent() { let _ = std::process::Command::new("kill").arg(pid.to_string()).status(); } }
}

fn mode_switch(terminal:bool) -> SessionChange {
    SessionChange { reason:ChangeReason::ModeSwitch,surface:Some(if terminal {Surface::Terminal} else {Surface::Headless}),
        account:None,permission_mode:None,model:None,effort:None,service_tier:None }
}

#[tokio::test]
async fn a_parked_headless_session_goes_to_a_terminal_resuming_the_same_conversation_and_mode() {
    let fx = fixture();
    let key = "ab".repeat(16);
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    let registry = fx.registry().await;
    let reopened = registry.reopen_claude_session("s1",mode_switch(true),None).await.expect("é sessão Claude daqui");
    let reopened = reopened.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    assert!(reopened.changed);
    let args = fx.args();
    let command = args.last().unwrap();
    assert!(command.contains(&format!("claude --resume {SID}")),"a mesma conversa: {command}");
    assert!(command.contains("--permission-mode acceptEdits"),"o modo gravado: {command}");
    assert!(args.windows(2).any(|w|w[0]=="-e" && w[1]==format!("CP_SESSION_KEY={key}")),"a chave do spec: {args:?}");
    assert!(!fx.sidecar_path("s1").exists(),"o sidecar sai: nada sobe o processo sem terminal por cima");
    let (found,_) = registry.terminal_view("s1").await.expect("o terminal novo foi adotado");
    assert_eq!(found,key);
    let state:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
    assert_eq!(state["generation"],2,"a vida nova é a geração seguinte");
    let spec:Value = serde_json::from_slice(&std::fs::read(fx.home.join(format!(".hangar/session-specs/{key}.json"))).unwrap()).unwrap();
    assert_eq!((spec["surface"].as_str(),spec["permission_mode"].as_str()),(Some("terminal"),Some("acceptEdits")),"o spec gravado é o da vida nova");
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// Depois do reboot: a sessão sem terminal fica estacionada (sidecar sem cano), nada sobe na subida, e
/// a primeira escrita a sobe pelo sidecar, sem terminal. A montagem não tem o cano de verdade que cria o
/// `claude` filho: a subida chega até esperar por ele (`relaunch_agent_identity`), o que prova o caminho.
#[tokio::test]
async fn a_headless_session_parked_by_a_reboot_is_launched_by_the_next_write() {
    // O cano desta compilação e um `claude` que não prova a identidade: sem os dois, o teste usava o
    // `~/.hangar/bin` e o `claude` de verdade da máquina, e no CI (sem nenhum) parava antes.
    crate::use_cano_bin();
    let fx = fixture();
    let key = "cd".repeat(16);
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"manual","cano":null}));
    let registry = fx.registry().await;
    crate::write_executable(&fx.home.join("bin/claude"),"#!/bin/sh\nexec sleep 30\n");
    assert!(!registry.has_entry(Some(&key),"s1").await,"nada sobe na subida");
    let opened = registry.adopt_now("s1").await.expect("é sessão Claude sem terminal daqui").map_err(|e|e.code);
    assert_eq!(opened,Err("relaunch_agent_identity".into()),"a escrita subiu o cano e esperou o claude dele");
    assert!(fx.args().is_empty(),"nenhum terminal nasceu");
}

/// A sessão sem terminal estacionada numa conta do Hangar religa pela escrita com a conta reconciliada antes:
/// o plugin desligado no principal chega à cópia do `settings.json` antes de o processo novo subir.
#[tokio::test]
async fn a_parked_headless_session_in_a_hangar_account_reconciles_before_it_launches() {
    crate::use_cano_bin();
    let fx = fixture();
    let key = "c9".repeat(16);
    let b = account_b(&fx);
    std::fs::write(b.join(".hangar-conta"),"").unwrap();
    std::fs::write(b.join("settings.json"),r#"{"enabledPlugins":{"watch@loja":true}}"#).unwrap();
    std::fs::write(fx.home.join(".claude/settings.json"),r#"{"enabledPlugins":{"watch@loja":false}}"#).unwrap();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"manual","cano":null,"config_dir":b}));
    let registry = fx.registry().await;
    // O `claude` falso guarda a cópia que viu ao subir: a conta tem de estar reconciliada antes dele.
    let seen = fx.home.join("seen-settings.json");
    crate::write_executable(&fx.home.join("bin/claude"),
        &format!("#!/bin/sh\ncat \"$CLAUDE_CONFIG_DIR/settings.json\" > '{0}.tmp' && mv '{0}.tmp' '{0}'\nexec sleep 30\n", seen.display()));
    // Ele não prova a identidade: a subida para depois do cano, já com o processo de pé.
    let opened = registry.adopt_now("s1").await.expect("é sessão Claude sem terminal daqui").map_err(|e|e.code);
    assert_eq!(opened,Err("relaunch_agent_identity".into()),"a escrita subiu o cano e esperou o claude dele");
    let settings:Value = serde_json::from_slice(&std::fs::read(&seen).expect("o claude falso subiu")).unwrap();
    assert_eq!(settings["enabledPlugins"]["watch@loja"],false,"o processo já subiu com a cópia seguindo o principal");
}

/// A vida nova só entrega o que chegou depois dela: o recado de continuar vai pelo `/input` depois da
/// reabertura, e não gravado antes dela.
#[tokio::test]
async fn after_a_reopen_the_new_life_delivers_what_arrives_after_it_not_before() {
    use hangar_server::runtime::queue::Action;
    let fx = fixture();
    let key = "ef".repeat(16);
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    let registry = fx.registry().await;
    registry.reopen_claude_session("s1",mode_switch(true),None).await.unwrap().map_err(|f|f.error.code).unwrap();
    let target = registry.terminal_target("s1").await.unwrap().expect("a vida nova com terminal");
    let append = |id:&str,ts:Option<f64>| Action::Append { text:id.into(),delivered:false,ts,pre_transcript:false,entry_id:Some(id.into()) };
    registry.queue_action("s1","antes".into(),append("antes",Some(target.created - 5.0))).await.unwrap();
    registry.queue_action("s1","depois".into(),append("depois",None)).await.unwrap();
    let state = hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap();
    assert_eq!(hangar_server::runtime::queue::waiting_ids(&state,target.created),vec!["depois".to_owned()]);
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

#[tokio::test]
async fn switching_to_the_mode_the_session_is_in_changes_nothing() {
    let fx = fixture();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,"permission_mode":"manual"}));
    let registry = fx.registry().await;
    let same = registry.reopen_claude_session("s1",mode_switch(false),None).await.unwrap().map_err(|f|f.error.code).unwrap();
    assert!(!same.changed);
    assert!(fx.args().is_empty(),"nenhum terminal pedido");
    assert!(fx.sidecar_path("s1").exists());
}

#[tokio::test]
async fn a_terminal_whose_mode_was_never_known_is_refused_before_anything_stops() {
    let fx = fixture();
    // Pane aberto sem o registro do spec e sem `--permission-mode` no comando: ninguém sabe o modo.
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).status().unwrap();
    std::fs::write(fx.state.with_extension("env"),"").unwrap();
    let agent = fx.agent().unwrap();
    let registry = fx.registry().await;
    let refused = registry.reopen_claude_session("s1",mode_switch(false),None).await.expect("é sessão Claude daqui").unwrap_err();
    assert_eq!((refused.error.code.as_str(),refused.stopped),("permission_mode_unknown",false));
    assert!(std::path::Path::new(&format!("/proc/{agent}")).exists(),"o Claude do terminal segue vivo");
    assert!(!fx.sidecar_path("s1").exists());
    fx.finish();
}

/// O segundo pedido de ir ao terminal chega com o pane novo de pé e o Claude dele ainda sem o registro
/// nativo: a sessão já é com terminal, nada a trocar, em vez de recusar pela adoção que ainda não dá.
#[tokio::test]
async fn switching_to_terminal_while_the_new_claude_has_no_native_record_yet_changes_nothing() {
    let fx = fixture();
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).status().unwrap();
    let agent = fx.agent().unwrap();
    std::fs::remove_file(fx.home.join(format!(".claude/sessions/{agent}.json"))).unwrap();
    let registry = fx.registry().await;
    let same = registry.reopen_claude_session("s1",mode_switch(true),None).await.expect("é sessão Claude daqui").map_err(|f|f.error.code).unwrap();
    assert!(!same.changed);
    assert!(same.warnings.iter().any(|w|w.contains("claude_terminal_conversation_unproved")),"o motivo da adoção vai no aviso: {:?}",same.warnings);
    assert!(std::path::Path::new(&format!("/proc/{agent}")).exists(),"o Claude do terminal segue vivo");
    fx.finish();
}

async fn post(server:std::net::SocketAddr,route:&str,body:Value) -> (u16,Value) {
    let response = crate::fake::client().post(format!("http://{server}/api/sessions/s1/{route}"))
        .header("authorization", format!("Bearer {}", crate::fake::OWNER)).header("content-type", "application/json")
        .body(body.to_string()).send().await.unwrap();
    let status = response.status().as_u16();
    (status, serde_json::from_str(&response.text().await.unwrap()).unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_mode_route_answers_like_python_and_never_reaches_it() {
    let fx = fixture();
    let key = "cd".repeat(16);
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"acceptEdits","cano":null}));
    let registry = fx.registry().await;
    let (_, server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    assert_eq!(post(server,"modo-execucao",json!({"terminal":false})).await,(200,json!({"ok":true,"terminal":false})),"o modo em que já está");
    assert_eq!(post(server,"modo-execucao",json!({"terminal":true})).await,(200,json!({"ok":true,"terminal":true})));
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

#[tokio::test]
async fn a_message_waiting_in_the_queue_holds_the_reload_with_the_python_code() {
    let fx = fixture();
    let key = "ef".repeat(16);
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"manual","cano":null}));
    std::fs::create_dir_all(fx.queue.join("runtime")).unwrap();
    std::fs::write(fx.queue.join(format!("runtime/{key}.json")),json!({"key":key,"owner_key":key,"generation":1,"name":"s1",
        "rows":[{"id":"1","text":"oi","delivered":false}]}).to_string()).unwrap();
    let registry = fx.registry().await;
    let (_python, server) = crate::runtime_codex_watch::serve_owner(registry).await;
    let (status,body) = post(server,"recarregar",json!({})).await;
    assert_eq!((status,body["detail"]["code"].as_str()),(409,Some("erro_fila_pendente")));
    assert_eq!(body["detail"]["msg"],"há mensagens na fila esperando entrega");
    assert!(fx.sidecar_path("s1").exists(),"nada mudou");
}

#[tokio::test]
async fn the_queue_held_by_the_usage_limit_goes_along_with_the_reopen() {
    use hangar_server::runtime::{gateway::LimitHit,protocol::UsageLimit};
    let fx = fixture();
    let key = "ef".repeat(16);
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"manual","cano":null}));
    std::fs::create_dir_all(fx.queue.join("runtime")).unwrap();
    std::fs::write(fx.queue.join(format!("runtime/{key}.json")),json!({"key":key,"owner_key":key,"generation":1,"name":"s1",
        "rows":[{"id":"1","text":"oi","delivered":false}]}).to_string()).unwrap();
    let registry = fx.registry().await;
    let (sink,_hits) = tokio::sync::mpsc::unbounded_channel();
    registry.set_limit_sink(sink);
    registry.usage_limit(LimitHit { name:"s1".into(),provider:"claude".into(),account:None,limit:UsageLimit { window:"five_hour".into(),resets_at:None } });
    let (_python, server) = crate::runtime_codex_watch::serve_owner(registry).await;
    let (_,body) = post(server,"recarregar",json!({})).await;
    assert_ne!(body["detail"]["code"].as_str(),Some("erro_fila_pendente"),"{body}");
}

/// O servidor com as contas desta casa de teste (nunca as do HOME de quem roda os testes).
async fn serve_with_accounts(fx:&Fixture,registry:Arc<RuntimeRegistry>) -> std::net::SocketAddr {
    let mut state = hangar_server::routes::AppState::new(crate::fake::config("127.0.0.1"));
    let map = [("HOME",fx.home.to_string_lossy().into_owned())].into_iter().map(|(k,v)|(k.to_owned(),v)).collect();
    state.accounts = hangar_server::accounts::AccountService::new(AccountEnvironment::from_map(map));
    assert!(state.state.runtime.set(registry).is_ok());
    crate::fake::spawn_state(state).await
}

/// Conta B de verdade: login e `projects/`.
fn account_b(fx:&Fixture) -> PathBuf {
    let b = fx.home.join(".claude-b");
    std::fs::create_dir_all(b.join("projects")).unwrap();
    std::fs::write(b.join(".credentials.json"),"{\"claudeAiOauth\":{\"accessToken\":\"b\"}}").unwrap();
    b
}

#[tokio::test]
async fn the_account_route_moves_a_terminal_conversation_to_the_new_account_and_reopens_there() {
    let fx = fixture();
    let b = account_b(&fx);
    std::fs::write(fx.home.join(".claude/.credentials.json"),"{\"claudeAiOauth\":{\"accessToken\":\"a\"}}").unwrap();
    fx.transcript();
    let key = "12".repeat(16);
    // O terminal da sessão na conta padrão, aberto pelo Rust (com a chave e o registro do spec).
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).arg("-e").arg(format!("CP_SESSION_KEY={key}")).status().unwrap();
    let old_agent = fx.agent().unwrap();
    let spec = json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"terminal","account":{"kind":"default"},
        "account_source":"default","model":null,"effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,
        "customizations":null,"jev":false,"read_only":false,"worktree":null,"creator":null,"created_at":1.0});
    std::fs::create_dir_all(fx.home.join(".hangar/session-specs")).unwrap();
    std::fs::write(fx.home.join(format!(".hangar/session-specs/{key}.json")),spec.to_string()).unwrap();
    let registry = crate::runtime_open::registry_with(|registry|registry
        .with_codex_environment(AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned()),("PATH".to_owned(),std::env::var("PATH").unwrap())].into()))
        .with_terms(Arc::new(hangar_server::term::Terms::default()))).await;
    registry.bind_watcher(Arc::new(Watcher::new(WatchConfig { home:fx.home.clone(),queue_dir:fx.queue.clone(),
        mux:Mux::with_program(&fx.tmux,Duration::from_secs(5)),mux_program:fx.tmux.clone().into_os_string() }).with_scope_probe(Vec::new)));
    let server = serve_with_accounts(&fx,registry.clone()).await;
    let (status,body) = post(server,"conta",json!({"config_dir":b})).await;
    assert_eq!((status,&body),(200,&json!({"ok":true,"config_dir":b})),"{body}");
    assert!(!std::path::Path::new(&format!("/proc/{old_agent}/cmdline")).exists() || std::fs::read_to_string(format!("/proc/{old_agent}/cmdline")).unwrap_or_default().is_empty(),"o Claude antigo saiu");
    let project = hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy());
    assert!(b.join(format!("projects/{project}/{SID}.jsonl")).exists(),"a conversa foi para a conta B");
    assert!(!fx.home.join(format!(".claude/projects/{project}/{SID}.jsonl")).exists(),"nada ficou na conta de antes");
    let args = fx.args();
    assert!(args.windows(2).any(|w|w[0]=="-e" && w[1]==format!("CLAUDE_CONFIG_DIR={}",b.display())),"o terminal novo lê a conta B: {args:?}");
    assert!(args.last().unwrap().contains(&format!("--resume {SID}")));
    let written:Value = serde_json::from_slice(&std::fs::read(fx.home.join(format!(".hangar/session-specs/{key}.json"))).unwrap()).unwrap();
    assert_eq!(written["account"],json!({"kind":"claude","config_dir":b}));
    let trusted:Value = serde_json::from_slice(&std::fs::read(b.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(trusted["projects"][fx.cwd.to_string_lossy().as_ref()]["hasTrustDialogAccepted"],true,"a pasta confiada na conta nova");
    let (found,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

/// `/resume` numa sessão aberta sem id (o pane roda `claude` sem o registro nativo, ninguém prova a
/// conversa): pelo caminho das outras reaberturas, a vida nova é montada antes, a antiga sai inteira
/// antes de a nova subir e a nova é conferida na conversa pedida; o spec grava a conversa.
#[tokio::test]
async fn a_session_opened_without_an_id_resumes_the_chosen_conversation() {
    const OTHER:&str = "22222222-2222-4222-8222-222222222222";
    let fx = fixture();
    let project = fx.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy()));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{OTHER}.jsonl")),"{\"type\":\"user\"}\n").unwrap();
    std::fs::write(fx.home.join(".claude/settings.json"),r#"{"permissions":{"defaultMode":"acceptEdits"}}"#).unwrap();
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).status().unwrap();
    let old_agent = fx.agent().unwrap();
    // Sem o registro nativo e sem transcript: a conversa do pane não tem prova.
    std::fs::remove_file(fx.home.join(format!(".claude/sessions/{old_agent}.json"))).unwrap();
    let registry = fx.registry().await;
    let resumed = registry.resume_claude_session("s1",OTHER).await.expect("é sessão Claude daqui");
    let resumed = resumed.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    assert!(resumed.changed);
    assert!(std::fs::read_to_string(format!("/proc/{old_agent}/cmdline")).unwrap_or_default().is_empty(),"o Claude antigo saiu antes");
    let args = fx.args();
    let command = args.last().unwrap();
    assert!(command.contains(&format!("claude --resume {OTHER}")),"a conversa escolhida: {command}");
    assert!(command.contains("--permission-mode acceptEdits"),"o modo da conta, explícito: {command}");
    let (key,_) = registry.terminal_view("s1").await.expect("adotado na conversa nova");
    let spec:Value = serde_json::from_slice(&std::fs::read(fx.home.join(format!(".hangar/session-specs/{key}.json"))).unwrap()).unwrap();
    assert_eq!(spec["conversation"],OTHER,"o spec guarda a conversa retomada");
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// A porta retida pela troca de conversa (a transferência Claude→Codex) recusa a
/// reabertura na hora com o código da transferência, antes de qualquer efeito; nunca espera nem passa por cima.
#[tokio::test]
async fn a_port_held_by_the_transfer_refuses_the_reopen_with_the_transfer_code() {
    let fx = fixture();
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    let registry = fx.registry().await;
    registry.ingress().hold("s1",Duration::from_secs(1)).await.unwrap();
    let refused = tokio::time::timeout(Duration::from_secs(5),registry.reopen_claude_session("s1",mode_switch(true),None)).await
        .expect("recusa na hora, sem esperar a porta").expect("é sessão Claude daqui").unwrap_err();
    assert_eq!((refused.error.code.as_str(),refused.stopped),("session_transfer_busy",false));
    assert!(fx.args().is_empty(),"nenhum terminal pedido");
    assert!(fx.sidecar_path("s1").exists(),"nada mudou");
    registry.ingress().release("s1");
}

/// O registro de uma transferência em curso também recusa a retomada, como o `_transfer_guard`.
#[tokio::test]
async fn an_open_transfer_record_refuses_the_resume() {
    let fx = fixture();
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    let transfers = fx.home.join(".hangar/conversation-transfers");
    std::fs::create_dir_all(transfers.join("indexes")).unwrap();
    let id = "33333333-3333-4333-8333-333333333333";
    std::fs::write(transfers.join(format!("{id}.json")),json!({"name":"s1","phase":"prepared"}).to_string()).unwrap();
    let digest:String = ring::digest::digest(&ring::digest::SHA256,b"s1").as_ref().iter().map(|b|format!("{b:02x}")).collect();
    std::fs::write(transfers.join(format!("indexes/session-{digest}.json")),json!([id]).to_string()).unwrap();
    let registry = fx.registry().await;
    let refused = registry.resume_claude_session("s1",SID).await.expect("é sessão Claude daqui").unwrap_err();
    assert_eq!((refused.error.code.as_str(),refused.stopped),("session_transfer_busy",false));
    assert!(fx.args().is_empty() && fx.sidecar_path("s1").exists(),"nada mudou");
}

/// Sem terminal parada com `extra` no sidecar, levada ao terminal: o resultado e o comando pedido.
async fn to_terminal(fx:&Fixture,extra:Value) -> (Result<(),(String,bool)>,Vec<String>) {
    fx.transcript();
    let mut meta = json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null});
    for (field,value) in extra.as_object().unwrap() { meta[field] = value.clone(); }
    fx.put_sidecar(meta);
    let registry = fx.registry().await;
    let outcome = registry.reopen_claude_session("s1",mode_switch(true),None).await.expect("é sessão Claude daqui")
        .map(|_|()).map_err(|f|(f.error.code,f.stopped));
    if outcome.is_ok() { registry.close(&"ab".repeat(16),2).await.unwrap(); fx.finish(); }
    (outcome,fx.args())
}

fn command(args:&[String]) -> String { args.last().cloned().unwrap_or_default() }

/// O motor que sumiu do `engines.json` volta na conta Anthropic, sem o modelo,
/// o esforço, a janela e o Fast dele: reaplicá-los numa conta Anthropic criaria uma sessão inviável.
#[tokio::test]
async fn an_engine_gone_from_the_catalog_reopens_on_the_anthropic_account_without_its_choices() {
    let fx = fixture();
    let (outcome,args) = to_terminal(&fx,json!({"engine":"gone","model":"gpt-5.4","effort":"high","context_window":400000,"service_tier":"default"})).await;
    assert_eq!(outcome,Ok(()));
    let command = command(&args);
    assert!(!command.contains("hangar-engine") && !command.contains("--model") && !command.contains("--effort"),"conta Anthropic, sem a escolha do motor: {command}");
    let spec:Value = serde_json::from_slice(&std::fs::read(fx.home.join(format!(".hangar/session-specs/{}.json","ab".repeat(16)))).unwrap()).unwrap();
    assert_eq!((spec["account"]["kind"].as_str(),spec["service_tier"].is_null()),(Some("default"),true));
}

/// Com a conta ChatGPT fixa, o motor que sumiu recusa antes de encerrar.
#[tokio::test]
async fn a_fixed_account_engine_gone_from_the_catalog_refuses_before_anything_stops() {
    let fx = fixture();
    let (outcome,args) = to_terminal(&fx,json!({"engine":"gone","engine_account":"acc","model":"gpt-5.4"})).await;
    assert_eq!(outcome,Err(("reopen_engine_missing".into(),false)));
    assert!(args.is_empty() && fx.sidecar_path("s1").exists(),"nada mudou");
}

/// Sem motor, o id de motor herdado de um `/model` não vira `--model` na conta Anthropic.
#[tokio::test]
async fn a_foreign_model_without_an_engine_reopens_on_the_account_default() {
    let fx = fixture();
    let (outcome,args) = to_terminal(&fx,json!({"model":"gpt-5.4"})).await;
    assert_eq!(outcome,Ok(()));
    assert!(!command(&args).contains("--model"),"{}",command(&args));
}

/// O modelo malformado é recusado antes de encerrar, pela mesma regra da criação.
#[tokio::test]
async fn a_malformed_model_refuses_before_anything_stops() {
    let fx = fixture();
    let (outcome,args) = to_terminal(&fx,json!({"model":"claude-x;touch /tmp/y"})).await;
    assert_eq!(outcome,Err(("reopen_model_invalid".into(),false)));
    assert!(args.is_empty() && fx.sidecar_path("s1").exists(),"nada mudou");
}

fn engines(fx:&Fixture,base:&str) {
    std::fs::write(fx.home.join(".claude/engines.json"),json!({"e":{"base_url":base,"model":"gpt-5.4","api_key":"x"}}).to_string()).unwrap();
}

/// O Fast vai ao terminal só onde há suporte: `priority` sem ele recusa antes
/// de encerrar, `default` sem ele some do comando.
#[tokio::test]
async fn the_fast_tier_needs_support_before_the_terminal_reopens() {
    let fx = fixture();
    engines(&fx,"http://example.invalid/v1");
    let (outcome,args) = to_terminal(&fx,json!({"engine":"e","model":"gpt-5.4","service_tier":"priority"})).await;
    assert_eq!(outcome,Err(("launch_service_tier".into(),false)));
    assert!(args.is_empty());
    let fx = fixture();
    engines(&fx,"http://example.invalid/v1");
    let (outcome,args) = to_terminal(&fx,json!({"engine":"e","model":"gpt-5.4","service_tier":"default"})).await;
    assert_eq!(outcome,Ok(()));
    assert!(command(&args).contains("hangar-engine") && !command(&args).contains("--service-tier"),"{}",command(&args));
}

/// Com Fast, o `CLAUDE_CODE_EXTRA_BODY` inválido nas escolhas do projeto recusa antes de
/// encerrar (o pré-voo do `engines.service_tier_settings`); válido, o tier vai ao comando.
#[tokio::test]
async fn an_invalid_engine_body_refuses_the_fast_reopen_before_anything_stops() {
    let proxy = |fx:&Fixture| {
        std::fs::create_dir_all(fx.home.join(".cli-proxy-api")).unwrap();
        std::fs::write(fx.home.join(".cli-proxy-api/config.yaml"),"port: 8317\napi-keys:\n  - k\n").unwrap();
        engines(fx,"http://127.0.0.1:8317/v1");
    };
    let fx = fixture();
    proxy(&fx);
    std::fs::create_dir_all(fx.cwd.join(".claude")).unwrap();
    std::fs::write(fx.cwd.join(".claude/settings.json"),json!({"env":{"CLAUDE_CODE_EXTRA_BODY":"{torto"}}).to_string()).unwrap();
    let (outcome,args) = to_terminal(&fx,json!({"engine":"e","model":"gpt-5.4","service_tier":"priority"})).await;
    assert_eq!(outcome,Err(("reopen_engine_body".into(),false)));
    assert!(args.is_empty() && fx.sidecar_path("s1").exists(),"nada mudou");
    let fx = fixture();
    proxy(&fx);
    let (outcome,args) = to_terminal(&fx,json!({"engine":"e","model":"gpt-5.4","service_tier":"priority"})).await;
    assert_eq!(outcome,Ok(()));
    assert!(command(&args).contains("--service-tier priority"),"{}",command(&args));
}

/// A vida nova que sobe noutra conta (o `wait_for_claude` do Python conferia `CLAUDE_CONFIG_DIR`,
/// motor, conta fixa e Fast) não é dada como reaberta, mesmo na conversa e no modo pedidos.
#[tokio::test]
async fn a_new_life_with_another_identity_is_not_a_reopen() {
    let fx = fixture();
    std::fs::write(fx.state.with_extension("forge"),format!("CLAUDE_CONFIG_DIR={}\n",fx.home.join(".claude-outra").display())).unwrap();
    let (outcome,_) = to_terminal(&fx,json!({})).await;
    assert_eq!(outcome.map_err(|(code,_)|code),Err("reopen_identity".into()));
    fx.finish();
}

/// O Fast da sessão de motor confere o modelo em uso (a linha de status do terminal), não o
/// gravado: o `/model` trocado para um que não aceita Fast recusa.
#[tokio::test]
async fn fast_checks_the_model_in_use_not_the_recorded_one() {
    let fx = fixture();
    std::fs::create_dir_all(fx.home.join(".cli-proxy-api")).unwrap();
    std::fs::write(fx.home.join(".cli-proxy-api/config.yaml"),"port: 8317\napi-keys:\n  - k\n").unwrap();
    engines(&fx,"http://127.0.0.1:8317/v1");
    fx.transcript();
    let key = "34".repeat(16);
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).arg("-e").arg(format!("CP_SESSION_KEY={key}")).status().unwrap();
    let spec = json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"terminal",
        "account":{"kind":"engine","name":"e","account":null,"config_dir":null,"context_window":null},
        "account_source":"explicit","model":"gpt-5.4","effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,
        "customizations":null,"jev":false,"read_only":false,"worktree":null,"creator":null,"created_at":1.0});
    std::fs::create_dir_all(fx.home.join(".hangar/session-specs")).unwrap();
    std::fs::write(fx.home.join(format!(".hangar/session-specs/{key}.json")),spec.to_string()).unwrap();
    std::fs::create_dir_all(fx.home.join(".claude/.hangar-status")).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    std::fs::write(fx.home.join(format!(".claude/.hangar-status/{SID}.json")),json!({"line":"x","model":"claude-opus-4-5","ts":now}).to_string()).unwrap();
    let registry = fx.registry().await;
    let server = serve_with_accounts(&fx,registry.clone()).await;
    let (status,body) = post(server,"service-tier",json!({"service_tier":"priority"})).await;
    assert_eq!((status,body["detail"]["code"].as_str()),(400,Some("erro_fast_indisponivel")),"{body}");
    fx.finish();
}

/// No plano sem a base guardada (memória ou sidecar), a base é a do transcript e, sem ela, a do
/// modo da conta; base bypass leva a licença de voltar ao bypass ao sair do plano.
#[tokio::test]
async fn a_plan_without_a_remembered_base_takes_it_from_the_transcript_then_the_account() {
    for (transcript,settings) in [(Some("bypassPermissions"),Some("acceptEdits")),(None,None)] {
        let fx = fixture();
        let dir = fx.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = transcript.map_or_else(||json!({"type":"user"}),|mode|json!({"type":"user","permissionMode":mode}));
        std::fs::write(dir.join(format!("{SID}.jsonl")),format!("{line}\n{}\n",json!({"type":"user","permissionMode":"plan"}))).unwrap();
        if let Some(mode) = settings { std::fs::write(fx.home.join(".claude/settings.json"),json!({"permissions":{"defaultMode":mode}}).to_string()).unwrap(); }
        fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
            "permission_mode":"plan","cano":null}));
        std::fs::write(fx.state.with_extension("screen"),"\n❯ \n  ⏸ plan mode on (shift+tab to cycle)\n").unwrap();
        let registry = fx.registry().await;
        registry.reopen_claude_session("s1",mode_switch(true),None).await.unwrap().map_err(|f|f.error.code).unwrap();
        let command = command(&fx.args());
        assert!(command.contains("--allow-dangerously-skip-permissions"),"base bypass ({transcript:?}): {command}");
        registry.close(&"ab".repeat(16),2).await.unwrap();
        fx.finish();
    }
}

/// Retomar OUTRA conversa leva as escolhas de plugins e skills guardadas dela, não as do processo
/// que roda agora.
#[tokio::test]
async fn resuming_another_conversation_brings_its_stored_choices() {
    const OTHER:&str = "22222222-2222-4222-8222-222222222222";
    let fx = fixture();
    let project = fx.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy()));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{OTHER}.jsonl")),"{\"type\":\"user\"}\n").unwrap();
    std::fs::write(fx.home.join(".claude/settings.json"),r#"{"permissions":{"defaultMode":"acceptEdits"}}"#).unwrap();
    std::fs::create_dir_all(fx.home.join(".hangar/claude-customizations")).unwrap();
    std::fs::write(fx.home.join(format!(".hangar/claude-customizations/{OTHER}.json")),
        json!({"settings":{"enabledPlugins":{"guardado@loja":false}}}).to_string()).unwrap();
    let own = json!({"enabledPlugins":{"do-processo@loja":false}}).to_string();
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd)
        .arg("-e").arg(format!("HANGAR_CLAUDE_SETTINGS={own}")).status().unwrap();
    let old_agent = fx.agent().unwrap();
    std::fs::remove_file(fx.home.join(format!(".claude/sessions/{old_agent}.json"))).unwrap();
    let registry = fx.registry().await;
    let resumed = registry.resume_claude_session("s1",OTHER).await.expect("é sessão Claude daqui");
    resumed.map_err(|f|(f.error.code,f.error.message)).unwrap();
    let command = command(&fx.args());
    assert!(command.contains("guardado@loja") && !command.contains("do-processo@loja"),"{command}");
    let (key,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// O `claude` antigo que não sai no prazo (ignora o SIGTERM) é morto à força, conferido pela
/// identidade, e a reabertura segue; nunca dois Claude na mesma conversa.
#[tokio::test]
async fn an_old_claude_that_ignores_the_stop_is_killed_and_the_reopen_goes_on() {
    let fx = fixture();
    fx.transcript();
    let key = "56".repeat(16);
    std::fs::write(fx.state.with_extension("stubborn"),"").unwrap();
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).arg("-e").arg(format!("CP_SESSION_KEY={key}")).status().unwrap();
    let old_agent = fx.agent().unwrap();
    let registry = fx.reopening_registry(&key).await;
    let change = SessionChange { reason:ChangeReason::Reload,surface:None,account:None,permission_mode:None,model:None,effort:None,service_tier:None };
    let reopened = registry.reopen_claude_session("s1",change,None).await.expect("é sessão Claude daqui");
    let outcome = reopened.map(|_|()).map_err(|f|(f.error.code,f.stopped));
    let _ = std::process::Command::new("kill").args(["-9",&old_agent.to_string()]).status();
    assert_eq!(outcome,Ok(()));
    assert!(std::fs::read_to_string(format!("/proc/{old_agent}/cmdline")).unwrap_or_default().is_empty(),"o antigo saiu à força");
    let args = fx.args();
    let command = args.last().unwrap();
    assert!(command.contains(&format!("claude --resume {SID}")) && command.contains("--permission-mode acceptEdits"),"a mesma conversa no mesmo modo: {command}");
    let (found,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

/// Recarregar a sessão numa conta do Hangar reconcilia a conta antes da vida nova, como a abertura: o plugin
/// desligado no principal chega à cópia do `settings.json` da conta, com o aviso de que o principal venceu.
#[tokio::test]
async fn a_reload_in_a_hangar_account_reconciles_the_account_first() {
    let fx = fixture();
    let key = "58".repeat(16);
    let b = account_b(&fx);
    std::fs::write(b.join(".hangar-conta"),"").unwrap();
    std::fs::write(b.join("settings.json"),r#"{"enabledPlugins":{"watch@loja":true}}"#).unwrap();
    std::fs::write(fx.home.join(".claude/settings.json"),r#"{"enabledPlugins":{"watch@loja":false}}"#).unwrap();
    let project = b.join("projects").join(hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy()));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{SID}.jsonl")),"{\"type\":\"user\"}\n").unwrap();
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd)
        .arg("-e").arg(format!("CP_SESSION_KEY={key}")).arg("-e").arg(format!("CLAUDE_CONFIG_DIR={}",b.display())).status().unwrap();
    let registry = fx.reopening_registry(&key).await;
    let spec = json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"terminal","account":{"kind":"claude","config_dir":b},
        "account_source":"explicit","model":null,"effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,
        "customizations":null,"jev":false,"read_only":false,"worktree":null,"creator":null,"created_at":1.0});
    std::fs::write(fx.home.join(format!(".hangar/session-specs/{key}.json")),spec.to_string()).unwrap();
    let change = SessionChange { reason:ChangeReason::Reload,surface:None,account:None,permission_mode:None,model:None,effort:None,service_tier:None };
    let reopened = registry.reopen_claude_session("s1",change,None).await.expect("é sessão Claude daqui")
        .map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    let settings:Value = serde_json::from_slice(&std::fs::read(b.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["enabledPlugins"]["watch@loja"],false,"a cópia da conta segue o principal");
    assert!(reopened.warnings.iter().any(|w|w.contains("enabledPlugins")),"o aviso da reconciliação: {:?}",reopened.warnings);
    assert!(fx.args().windows(2).any(|w|w[0]=="-e" && w[1]==format!("CLAUDE_CONFIG_DIR={}",b.display())),"a vida nova na mesma conta");
    let (found,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

/// O `claude` que ignora o `kill-session` sai à força e o fechamento segue normal: o transcript vai junto, e é
/// ele que guarda o nome da sessão no Arquivo.
#[tokio::test]
async fn a_claude_that_ignores_the_close_is_killed_and_keeps_its_transcript() {
    let fx = fixture();
    fx.transcript();
    let key = "57".repeat(16);
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).arg("-e").arg(format!("CP_SESSION_KEY={key}")).status().unwrap();
    let registry = fx.reopening_registry(&key).await;
    // A vida nova ignora o SIGTERM do `kill-session` falso.
    std::fs::write(fx.state.with_extension("stubborn"),"").unwrap();
    let change = SessionChange { reason:ChangeReason::Reload,surface:None,account:None,permission_mode:None,model:None,effort:None,service_tier:None };
    let reopened = registry.reopen_claude_session("s1",change,None).await.expect("é sessão Claude daqui");
    assert_eq!(reopened.map(|_|()).map_err(|f|(f.error.code,f.stopped)),Ok(()));
    let agent = fx.agent().unwrap();
    let closed = registry.kill_claude("s1").await.expect("é sessão Claude daqui").map_err(|error|error.code).unwrap();
    assert!(std::fs::read_to_string(format!("/proc/{agent}/cmdline")).unwrap_or_default().is_empty(),"saiu à força");
    assert_eq!(closed["killed"],json!(true),"{closed}");
    assert!(closed["transcript"].as_str().unwrap().ends_with(&format!("{SID}.jsonl")),"{closed}");
}

/// A sessão só leitura estacionada cuja troca de conta não traz o terminal protegido fica parada
/// (o arquivo dela continua lá), com `erro_troca_conta_parada`; nunca sem nada nem sem terminal.
#[tokio::test]
async fn a_parked_read_only_session_whose_terminal_does_not_come_back_stays_parked() {
    let fx = fixture();
    let b = account_b(&fx);
    std::fs::write(fx.home.join(".claude/.credentials.json"),"{\"claudeAiOauth\":{\"accessToken\":\"a\"}}").unwrap();
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null,"read_only":true}));
    std::fs::write(fx.state.with_extension("nospawn"),"").unwrap();
    // `bwrap` falso que só executa o comando: a recusa a provar é a do terminal que não volta, não a da
    // máquina sem bubblewrap.
    std::fs::create_dir_all(fx.home.join("bin")).unwrap();
    crate::write_executable(&fx.home.join("bin/bwrap"),"#!/bin/sh\nwhile [ $# -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n");
    let registry = fx.registry().await;
    let server = serve_with_accounts(&fx,registry).await;
    let (status,body) = post(server,"conta",json!({"config_dir":b})).await;
    assert_eq!((status,body["detail"]["code"].as_str()),(409,Some("erro_troca_conta_parada")),"{body}");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).expect("segue estacionada")).unwrap();
    assert_eq!((meta["read_only"].as_bool(),meta["session_id"].as_str()),(Some(true),Some(SID)));
}

/// A mensagem entregue ao processo antigo e que nunca chegou ao transcript volta à fila
/// como linha nova (a vida nova a responde) e a antiga é confirmada; a que já está no transcript só é
/// confirmada, nunca reenviada.
#[tokio::test]
async fn an_unanswered_delivery_goes_back_to_the_queue_on_reopen() {
    let fx = fixture();
    let key = "78".repeat(16);
    let dir = fx.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{SID}.jsonl")),format!("{}\n",json!({"type":"user","message":{"role":"user","content":"já está aqui"}}))).unwrap();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    {
        use hangar_server::runtime::{protocol::ClockSample,queue::{Action,State,Store}};
        std::fs::create_dir_all(fx.queue.join("runtime")).unwrap();
        let mut store = Store::open(&fx.queue.join(format!("runtime/{key}.json")),&fx.queue,State::new(&key,1,"s1",vec![])).unwrap();
        for (id,text,ts) in [("perdida","ninguém respondeu",1.0),("chegou","já está aqui",2.0)] {
            store.exec(1,&format!("append:{id}"),ClockSample { monotonic_s:0.0,epoch_s:ts },
                Action::Append { text:text.into(),delivered:true,ts:Some(ts),pre_transcript:false,entry_id:Some(id.into()) }).unwrap();
        }
    }
    let registry = fx.registry().await;
    registry.reopen_claude_session("s1",mode_switch(true),None).await.unwrap().map_err(|f|f.error.code).unwrap();
    let state:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
    let rows = state["rows"].as_array().unwrap();
    let by_id = |id:&str|rows.iter().find(|r|r["id"]==id).cloned().unwrap_or(Value::Null);
    assert_eq!((by_id("perdida")["confirmed"].as_bool(),by_id("chegou")["confirmed"].as_bool()),(Some(true),Some(true)),"{state}");
    let again:Vec<&Value> = rows.iter().filter(|r|r["text"]=="ninguém respondeu" && r["id"]!="perdida").collect();
    assert_eq!(again.len(),1,"volta como linha nova: {state}");
    assert_eq!(rows.iter().filter(|r|r["text"]=="já está aqui").count(),1,"o que chegou não volta: {state}");
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// SF1: o `engines.json` que não se lê (vírgula sobrando, gravação no meio) não é "motor sumiu": recusa antes
/// de encerrar, em vez de reabrir a sessão de motor na conta Anthropic sem o modelo dela.
#[tokio::test]
async fn an_unreadable_engine_catalog_refuses_before_anything_stops() {
    let fx = fixture();
    std::fs::write(fx.home.join(".claude/engines.json"),"{\"e\":{\"base_url\":\"http://x/v1\"},}").unwrap();
    let (outcome,args) = to_terminal(&fx,json!({"engine":"e","model":"gpt-5.4"})).await;
    assert_eq!(outcome,Err(("reopen_engines_unreadable".into(),false)));
    assert!(args.is_empty() && fx.sidecar_path("s1").exists(),"nada mudou");
}

/// Sem terminal parada com `extra`, levada ao terminal: o que a reabertura devolveu.
async fn reopened_to_terminal(fx:&Fixture,extra:Value) -> hangar_server::runtime::claude_reopen::Reopened {
    fx.transcript();
    let mut meta = json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null});
    for (field,value) in extra.as_object().unwrap() { meta[field] = value.clone(); }
    fx.put_sidecar(meta);
    let registry = fx.registry().await;
    let reopened = registry.reopen_claude_session("s1",mode_switch(true),None).await.expect("é sessão Claude daqui").expect("reabriu");
    registry.close(&"ab".repeat(16),2).await.unwrap();
    fx.finish();
    reopened
}

/// SF1: o motor que sumiu de verdade volta na conta Anthropic e a pessoa fica sabendo.
#[tokio::test]
async fn an_engine_gone_from_the_catalog_is_told_to_the_caller() {
    let fx = fixture();
    let reopened = reopened_to_terminal(&fx,json!({"engine":"gone","model":"gpt-5.4"})).await;
    assert!(reopened.warnings.iter().any(|w|w.contains("gone")),"{:?}",reopened.warnings);
}

/// SF2: o registro que não grava depois da vida nova de pé deixa a próxima reabertura na conta antiga: a
/// pessoa fica sabendo.
#[cfg(unix)]
#[tokio::test]
async fn a_spec_not_written_after_the_reopen_is_told_to_the_caller() {
    use std::os::unix::fs::PermissionsExt;
    let fx = fixture();
    let specs = fx.home.join(".hangar/session-specs");
    std::fs::create_dir_all(&specs).unwrap();
    std::fs::set_permissions(&specs,std::fs::Permissions::from_mode(0o555)).unwrap();
    let reopened = reopened_to_terminal(&fx,json!({})).await;
    std::fs::set_permissions(&specs,std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(reopened.changed);
    assert!(!reopened.warnings.is_empty(),"o registro não gravado aparece");
}

/// SF4: a pasta que não pôde ser confiada na conta deixaria o terminal novo preso no "trust this folder?":
/// recusa antes de encerrar, com o código próprio.
#[tokio::test]
async fn a_folder_that_cannot_be_trusted_refuses_before_anything_stops() {
    let fx = fixture();
    std::fs::write(fx.home.join(".claude.json"),"{torto").unwrap();
    let (outcome,args) = to_terminal(&fx,json!({})).await;
    assert_eq!(outcome,Err(("reopen_pretrust_failed".into(),false)));
    assert!(args.is_empty() && fx.sidecar_path("s1").exists(),"nada mudou");
}

/// O que a troca vê no meio dela: a marca da troca em curso, com a conta de destino.
struct SeeMark { marks:PathBuf, seen:std::sync::Mutex<Option<Value>> }
impl hangar_server::runtime::claude_reopen::Between for SeeMark {
    fn check<'a>(&'a self,_:&'a hangar_server::session_open::SessionSpec,_:&'a hangar_server::session_open::SessionSpec,_:&'a str)
        -> futures_util::future::BoxFuture<'a,Result<(),hangar_server::runtime::protocol::RuntimeError>> { Box::pin(async { Ok(()) }) }
    fn apply<'a>(&'a self,_:&'a hangar_server::session_open::SessionSpec,_:&'a hangar_server::session_open::SessionSpec,_:&'a str)
        -> futures_util::future::BoxFuture<'a,Result<(),hangar_server::runtime::protocol::RuntimeError>> {
        Box::pin(async {
            let mark = std::fs::read(self.marks.join(format!("{}.switching","ab".repeat(16)))).ok().and_then(|raw|serde_json::from_slice(&raw).ok());
            *self.seen.lock().unwrap() = mark;
            Ok(())
        })
    }
    fn undo<'a>(&'a self,_:&'a hangar_server::session_open::SessionSpec,_:&'a hangar_server::session_open::SessionSpec,_:&'a str)
        -> futures_util::future::BoxFuture<'a,Result<(),hangar_server::runtime::protocol::RuntimeError>> { Box::pin(async { Ok(()) }) }
}

/// RR4: enquanto a conversa muda de conta a troca fica marcada com o destino, e a marca sai quando a vida nova
/// está de pé e gravada.
#[tokio::test]
async fn a_conversation_move_is_marked_while_it_happens() {
    let fx = fixture();
    let b = account_b(&fx);
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":"ab".repeat(16),"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    let registry = fx.registry().await;
    let marks = fx.home.join(".hangar/session-specs");
    let see = SeeMark { marks:marks.clone(),seen:Default::default() };
    let change = SessionChange { reason:ChangeReason::AccountSwitch,surface:Some(Surface::Terminal),
        account:Some(hangar_server::session_open::Account::Claude { config_dir:b.to_string_lossy().into_owned() }),
        permission_mode:None,model:None,effort:None,service_tier:None };
    let reopened = registry.reopen_claude_session("s1",change,Some(&see)).await.expect("é sessão Claude daqui");
    let seen = see.seen.lock().unwrap().clone();
    if reopened.is_ok() { registry.close(&"ab".repeat(16),2).await.unwrap(); fx.finish(); }
    assert_eq!(seen.as_ref().map(|m|m["account"]["config_dir"].clone()),Some(json!(b)),"{seen:?}");
    assert!(!marks.join(format!("{}.switching","ab".repeat(16))).exists(),"a marca sai no fim");
}

/// RR4: na subida, a troca que parou no meio vale pela conta em que a conversa está: o registro e o arquivo da
/// sessão sem terminal passam para ela; a que não chegou a mover fica como estava.
#[test]
fn a_switch_cut_in_the_middle_settles_on_the_account_holding_the_conversation() {
    let fx = fixture();
    let b = account_b(&fx);
    let key = "ab".repeat(16);
    let project = hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy());
    std::fs::create_dir_all(b.join(format!("projects/{project}"))).unwrap();
    std::fs::write(b.join(format!("projects/{project}/{SID}.jsonl")),"{}\n").unwrap();
    let spec = |config_dir:Option<&PathBuf>| json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"headless",
        "account":config_dir.map_or(json!({"kind":"default"}),|dir|json!({"kind":"claude","config_dir":dir})),"account_source":"explicit",
        "model":null,"effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,"customizations":null,
        "jev":false,"read_only":false,"worktree":null,"creator":"mae","created_at":1.0,"conversation":SID});
    let specs = fx.home.join(".hangar/session-specs");
    std::fs::create_dir_all(&specs).unwrap();
    std::fs::write(specs.join(format!("{key}.json")),spec(None).to_string()).unwrap();
    std::fs::write(specs.join(format!("{key}.switching")),spec(Some(&b)).to_string()).unwrap();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"acceptEdits","config_dir":null}));
    let env = AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned())].into());
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let read = |path:PathBuf|serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(read(specs.join(format!("{key}.json")))["account"],json!({"kind":"claude","config_dir":b}));
    assert_eq!(read(fx.sidecar_path("s1"))["config_dir"],json!(b));
    assert!(!specs.join(format!("{key}.switching")).exists());
    // A que não moveu: a conversa segue na conta de antes, nada muda além da marca.
    std::fs::remove_file(b.join(format!("projects/{project}/{SID}.jsonl"))).unwrap();
    std::fs::write(specs.join(format!("{key}.json")),spec(None).to_string()).unwrap();
    std::fs::write(specs.join(format!("{key}.switching")),spec(Some(&b)).to_string()).unwrap();
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    assert_eq!(read(specs.join(format!("{key}.json")))["account"],json!({"kind":"default"}));
    assert!(!specs.join(format!("{key}.switching")).exists());
}

#[test]
fn interrupted_provider_switch_keeps_the_target_binding_until_every_record_is_written() {
    let fx = fixture();
    fx.transcript();
    let key = "ab".repeat(16);
    let specs = fx.home.join(".hangar/session-specs");
    std::fs::create_dir_all(&specs).unwrap();
    let mark = specs.join(format!("{key}.provider-switch"));
    let record = specs.join(format!("{key}.json"));
    let binding = "bound-target";
    let mut saved = json!({"generation":2,"spec":{"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"headless",
        "account":{"kind":"engine","name":"target","account":"target-account","binding":binding},"account_source":"explicit",
        "model":"gpt-target","service_tier":"default","permission_mode":"acceptEdits","jev":false,"read_only":false,
        "created_at":1.0,"conversation":SID}});
    let mut source = saved["spec"].clone();
    source["account"] = json!({"kind":"default"});
    source["model"] = json!("claude-before");
    source["service_tier"] = Value::Null;
    saved["source"] = source;
    std::fs::write(&mark, saved.to_string()).unwrap();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"acceptEdits"}));
    std::fs::create_dir(&record).unwrap();
    let env = AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned())].into());
    let runtime = env.claude_base.join(".hangar-queue/runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let write_generation = |generation| {
        let state = hangar_server::runtime::queue::State::new(&key, generation, "s1", Vec::new());
        std::fs::write(runtime.join(format!("{key}.json")), serde_json::to_vec(&state).unwrap()).unwrap();
    };
    write_generation(2);
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    assert!(mark.is_file());
    std::fs::remove_dir(&record).unwrap();
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let sidecar: Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!(sidecar["engine_binding"], binding);
    assert_eq!(sidecar["engine_account"], "target-account");
    assert_eq!(sidecar["session_id"], SID);
    let archived: Value = serde_json::from_slice(&std::fs::read(specs.join("conversations").join(format!("{SID}.json"))).unwrap()).unwrap();
    assert_eq!(archived["account"]["binding"], binding);
    assert!(!mark.exists());

    let mut newer = saved["spec"].clone();
    newer["model"] = json!("gpt-newer");
    std::fs::write(&record, newer.to_string()).unwrap();
    std::fs::write(&mark, saved.to_string()).unwrap();
    write_generation(3);
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let latest: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert_eq!(latest["model"], "gpt-newer");
    assert!(!mark.exists());

    let pid = std::process::id();
    let birth = hangar_server::terminal_facts::agent_birth(pid).unwrap();
    let cano = json!({"pid":pid,"process_birth":birth});
    let mut live = sidecar;
    live["engine_account"] = json!("old-alias");
    live["cano"] = cano.clone();
    fx.put_sidecar(live);
    let mut interrupted = saved;
    interrupted["generation"] = json!(3);
    std::fs::write(&mark, interrupted.to_string()).unwrap();
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let adopted: Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!(adopted["cano"], cano);
    assert_eq!(adopted["engine_account"], "target-account");
    assert!(!mark.exists());

    std::fs::remove_file(fx.sidecar_path("s1")).unwrap();
    interrupted["spec"]["surface"] = json!("terminal");
    std::fs::write(&mark, interrupted.to_string()).unwrap();
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let fallen = hangar_server::session_open::fallen::get(&fx.home, "s1").unwrap();
    assert_eq!((fallen.key.as_str(), fallen.conversation.as_deref()), (key.as_str(), Some(SID)));
    assert!(!mark.exists());

    hangar_server::session_open::fallen::remove(&fx.home, "s1").unwrap();
    interrupted["source"]["surface"] = json!("terminal");
    std::fs::write(&record, interrupted["source"].to_string()).unwrap();
    std::fs::write(&mark, interrupted.to_string()).unwrap();
    write_generation(2);
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let before_stop: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert_eq!(before_stop["model"], "claude-before");
    assert!(hangar_server::session_open::fallen::get(&fx.home, "s1").is_some());
    assert!(!mark.exists());
}

/// A troca de provedor interrompida da sessão de um convidado cai com ele: o Reabrir a devolve a ele, não ao dono.
#[test]
fn an_interrupted_provider_switch_of_a_guest_session_falls_with_its_guest() {
    let fx = fixture();
    fx.transcript();
    let key = "cd".repeat(16);
    let specs = fx.home.join(".hangar/session-specs");
    std::fs::create_dir_all(&specs).unwrap();
    let spec = json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"terminal",
        "account":{"kind":"engine","name":"target","account":"target-account","binding":"bound"},"account_source":"explicit",
        "model":"gpt-target","service_tier":"default","permission_mode":"acceptEdits","jev":false,"read_only":false,
        "created_at":1.0,"conversation":SID});
    let mut source = spec.clone();
    source["account"] = json!({"kind":"default"});
    source["model"] = json!("claude-before");
    source["service_tier"] = Value::Null;
    std::fs::write(specs.join(format!("{key}.provider-switch")), json!({"generation":2,"spec":spec,"source":source,"guest":"ana"}).to_string()).unwrap();
    let env = AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned())].into());
    let runtime = env.claude_base.join(".hangar-queue/runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let state = hangar_server::runtime::queue::State::new(&key, 2, "s1", Vec::new());
    std::fs::write(runtime.join(format!("{key}.json")), serde_json::to_vec(&state).unwrap()).unwrap();
    hangar_server::runtime::claude_reopen::settle_switches(&env);
    let fallen = hangar_server::session_open::fallen::get(&fx.home, "s1").expect("a sessão caída fica na lista");
    assert_eq!(fallen.guest.as_deref(), Some("ana"));
}

/// Até `check` valer, com teto generoso: o teto só estoura se o código travar.
async fn until<F:std::future::Future<Output=bool>>(what:&str,mut check:impl FnMut()->F) {
    let deadline = std::time::Instant::now()+Duration::from_secs(30);
    while !check().await {
        assert!(std::time::Instant::now()<deadline,"{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Claude sem terminal de verdade (o cano desta compilação e um `claude` falso que responde aos pedidos de
/// controle e anota cada `user` em `users.log`), aberto no Rust, com o socket tomado por outro cliente e o
/// arquivo da escuta apagado: o cano segue vivo e surdo para o ator, e a mensagem enviada fica na fila.
/// `stall`: o prazo do aviso; `turn_open`: antes da queda a primeira vida recebeu uma mensagem e o turno dela
/// ficou aberto (o `claude` falso nunca responde), com um pedido de permissão aberto nele; `never_initialized`:
/// o `claude` da primeira vida não responde ao `initialize`, e a sessão cai ainda subindo.
struct Deaf { fx:Fixture, key:String, registry:Arc<RuntimeRegistry>, first:u32, _thief:hangar_server::runtime::cano::CanoConnection }
async fn deaf_headless_with_a_waiting_message(stall:Duration,turn_open:bool,never_initialized:bool) -> Deaf {
    use hangar_server::runtime::protocol::{CanoBinding,Disposition,OperationKind,RuntimeCommand};
    crate::use_cano_bin();
    let fx = fixture();
    let key = "5a".repeat(16);
    fx.transcript();
    let bin = fx.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let (fake,log,mute,ask) = (fx.home.join("fake-claude.sh"),fx.home.join("users.log"),fx.home.join("mute-init"),fx.home.join("ask-once"));
    if never_initialized { std::fs::write(&mute,"").unwrap(); }
    if turn_open { std::fs::write(&ask,"").unwrap(); }
    // Sai sozinho depois de 120 s parado: nenhum processo do teste sobra. `mute-init` e `ask-once` valem uma vez só.
    crate::write_executable(&fake,format!(r#"#!/bin/bash
mute=0; [ -f '{mute}' ] && rm -f '{mute}' && mute=1
while IFS= read -r -t 120 line; do
  case "$line" in
    *'"type":"control_request"'*)
      [ $mute = 1 ] && grep -q '"subtype":"initialize"' <<<"$line" && continue
      rid=$(sed -E 's/^.*"request_id":"([^"]*)".*$/\1/' <<<"$line")
      printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"commands":[]}}}}}}\n' "$rid";;
    *'"type":"user"'*)
      echo "$line" >> '{log}'
      [ -f '{ask}' ] && rm -f '{ask}' && printf '%s\n' '{{"type":"control_request","request_id":"perm-1","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"ls"}}}}}}';;
  esac
done
"#,mute=mute.display(),log=log.display(),ask=ask.display()));
    // O `argv[0]` é `claude`: é por ele que a abertura reconhece o filho do cano.
    crate::write_executable(&bin.join("claude"),format!("#!/bin/bash\nexec -a claude /bin/bash '{}' \"$@\"\n",fake.display()));
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","cano":null}));
    let path = format!("{}:{}",bin.display(),std::env::var("PATH").unwrap());
    let env = AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned()),("PATH".to_owned(),path)].into());
    let hour = Duration::from_secs(3600);
    let registry = crate::runtime_open::registry_with(|registry|registry.with_codex_environment(env)
        .with_processes(Arc::new(hangar_server::list::procs::SystemProcs::default()))
        .with_reconnect_waits(vec![hour],vec![hour],stall)).await;
    registry.open_claude_headless("s1",true).await.expect("é Claude sem terminal daqui").map_err(|e|(e.code,e.message)).unwrap();
    let handle = registry.handle(&key,1).await.unwrap();
    if !never_initialized {
        until("a primeira vida inicializa",||{let handle=handle.clone();async move {handle.view().await.unwrap()["initialized"]==true}}).await;
    }
    if turn_open {
        handle.command(RuntimeCommand { operation_id:"em-curso".into(),kind:OperationKind::Input,payload:json!({"text":"em-curso","entry_id":"em-curso"}) }).await.unwrap();
        until("o turno da primeira vida abre com a permissão pedida",||{let handle=handle.clone();async move {
            let view=handle.view().await.unwrap();
            view["in_progress"]==true && view["pending"].as_array().is_some_and(|p|!p.is_empty())}}).await;
    }
    let cano:Value = serde_json::from_slice::<Value>(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap()["cano"].clone();
    let first = cano["pid"].as_u64().unwrap() as u32;
    let thief = hangar_server::runtime::cano::connect(&CanoBinding { pid:first,escuta:cano["escuta"].as_str().unwrap().into(),
        token:cano["token"].as_str().unwrap().into(),versao:2 }).await.unwrap();
    until("o ator perde o socket",||{let handle=handle.clone();async move {handle.view().await.unwrap()["deliverable"]==false}}).await;
    // Sem o arquivo da escuta, a religação não chega ao cano, que segue vivo.
    let socket = cano["escuta"].as_str().unwrap().strip_prefix("unix:").expect("escuta por arquivo").to_owned();
    std::fs::remove_file(socket).unwrap();
    let reply = handle.command(RuntimeCommand { operation_id:"preso".into(),kind:OperationKind::Input,
        payload:json!({"text":"oi-preso","entry_id":"preso"}) }).await.unwrap();
    assert_eq!(reply.disposition,Disposition::Deferred,"sem socket, a mensagem fica na fila: {reply:?}");
    Deaf { fx,key,registry,first,_thief:thief }
}

/// Mensagem presa com o cano vivo e surdo e o aviso `headless_delivery_stalled` na tela: Reabrir encerra o
/// cano surdo e o `claude` dele, sobe a vida nova pela mesma conversa e entrega a mensagem nela, uma vez. O
/// turno que ficou aberto na queda não segura o Reabrir.
#[tokio::test]
async fn reload_with_stalled_delivery_delivers_on_new_life() {
    reload_stalled_and_check_delivery(true,false).await;
}

/// O mesmo com a sessão que caiu antes de terminar de subir (`initialize` sem resposta).
#[tokio::test]
async fn reload_with_stalled_delivery_before_initialization_delivers_on_new_life() {
    reload_stalled_and_check_delivery(false,true).await;
}

async fn reload_stalled_and_check_delivery(turn_open:bool,never_initialized:bool) {
    let deaf = deaf_headless_with_a_waiting_message(Duration::from_millis(300),turn_open,never_initialized).await;
    let (fx,key,registry) = (&deaf.fx,&deaf.key,deaf.registry.clone());
    let handle = registry.handle(key,1).await.unwrap();
    until("o aviso de entrega parada aparece",||{let handle=handle.clone();async move {
        let view=handle.view().await.unwrap();
        view["public_state"]["problema"]=="headless_delivery_stalled" && view["in_progress"]==turn_open && view["initialized"]!=never_initialized
            && view["pending"].as_array().is_some_and(|p|p.is_empty()!=turn_open)}}).await;
    let (_python,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let (status,body) = post(server,"recarregar",json!({})).await;
    assert_eq!((status,&body),(200,&json!({"ok":true})),"{body}");
    assert!(hangar_server::runtime::process::liveness(deaf.first,key)!=hangar_server::runtime::process::Liveness::Ours,"o cano surdo saiu");
    let cano:Value = serde_json::from_slice::<Value>(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap()["cano"].clone();
    assert_ne!(cano["pid"].as_u64(),Some(u64::from(deaf.first)),"a vida nova tem outro cano");
    let stuck = ||std::fs::read_to_string(fx.home.join("users.log")).unwrap_or_default().lines().filter(|line|line.contains("oi-preso")).count();
    until("a mensagem presa chega à vida nova",||{let n=stuck();async move {n>0}}).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stuck(),1,"entregue uma vez");
    registry.close_with_kill(key,2).await.unwrap();
}

/// Sem o aviso (o prazo ainda não passou), a mensagem esperando segura o Reabrir como antes, e o cano fica.
#[tokio::test]
async fn reload_without_stalled_delivery_still_refuses_a_waiting_queue() {
    let deaf = deaf_headless_with_a_waiting_message(Duration::from_secs(3600),false,false).await;
    let (_python,server) = crate::runtime_codex_watch::serve_owner(deaf.registry.clone()).await;
    let (status,body) = post(server,"recarregar",json!({})).await;
    assert_eq!((status,body["detail"]["code"].as_str()),(409,Some("erro_fila_pendente")),"{body}");
    assert!(hangar_server::runtime::process::liveness(deaf.first,&deaf.key)==hangar_server::runtime::process::Liveness::Ours,"nada foi encerrado");
    deaf.registry.close_with_kill(&deaf.key,1).await.unwrap();
}

/// O terminal da sessão `s1` na conta padrão, com o spec gravado pela chave dele.
fn terminal_with_spec(fx:&Fixture,key:&str) {
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","s1","-c"]).arg(&fx.cwd).arg("-e").arg(format!("CP_SESSION_KEY={key}")).status().unwrap();
    let spec = json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"terminal","account":{"kind":"default"},
        "account_source":"default","model":null,"effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,
        "customizations":null,"jev":false,"read_only":false,"worktree":null,"creator":null,"created_at":1.0});
    std::fs::create_dir_all(fx.home.join(".hangar/session-specs")).unwrap();
    std::fs::write(fx.home.join(format!(".hangar/session-specs/{key}.json")),spec.to_string()).unwrap();
}

fn logged_in_default(fx:&Fixture) {
    std::fs::write(fx.home.join(".claude/.credentials.json"),"{\"claudeAiOauth\":{\"accessToken\":\"a\"}}").unwrap();
}

/// O sem terminal de verdade: o cano desta compilação e um `claude` falso que responde aos pedidos de
/// controle e anota os argumentos em `claude.args`.
async fn headless_registry(fx:&Fixture) -> Arc<RuntimeRegistry> {
    crate::use_cano_bin();
    let bin = fx.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = fx.home.join("fake-claude.sh");
    crate::write_executable(&fake,format!(r#"#!/bin/bash
printf '%s\n' "$*" >> '{args}'
# `stubborn-agent`: este `claude` ignora o SIGTERM e sobrevive ao cano.
[ -f '{stub}' ] && trap '' TERM
while IFS= read -r -t 120 line; do
  case "$line" in
    # `refuse-bypass`: a vida que não subiu em bypass recusa entrar nele pelo pedido de controle.
    # O JSON do pedido sai com as chaves em ordem alfabética: `mode` vem antes de `subtype`.
    *'"subtype":"set_permission_mode"'*)
      rid=$(sed -E 's/^.*"request_id":"([^"]*)".*$/\1/' <<<"$line")
      if [ -f '{refuse}' ] && [[ "$line" == *'"bypassPermissions"'* ]] && [[ "$*" != *'--permission-mode bypassPermissions'* ]]; then
        printf '{{"type":"control_response","response":{{"subtype":"error","request_id":"%s","error":"bypass recusado"}}}}\n' "$rid"
      else
        printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{}}}}}}\n' "$rid"
      fi;;
    *'"type":"control_request"'*)
      rid=$(sed -E 's/^.*"request_id":"([^"]*)".*$/\1/' <<<"$line")
      printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"commands":[]}}}}}}\n' "$rid";;
  esac
done
[ -f '{stub}' ] && echo $$ > '{stub}.pid' && sleep 30
"#,args=fx.home.join("claude.args").display(),stub=fx.home.join("stubborn-agent").display(),refuse=fx.home.join("refuse-bypass").display()));
    crate::write_executable(&bin.join("claude"),format!("#!/bin/bash\nexec -a claude /bin/bash '{}' \"$@\"\n",fake.display()));
    let path = format!("{}:{}",bin.display(),std::env::var("PATH").unwrap());
    let env = AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned()),("PATH".to_owned(),path)].into());
    let registry = crate::runtime_open::registry_with(|registry|registry.with_codex_environment(env)
        .with_terms(Arc::new(hangar_server::term::Terms::default()))
        .with_processes(Arc::new(hangar_server::list::procs::SystemProcs::default()))).await;
    registry.bind_watcher(fx_watcher(fx));
    registry
}

fn fx_watcher(fx:&Fixture) -> Arc<Watcher> {
    Arc::new(Watcher::new(WatchConfig { home:fx.home.clone(),queue_dir:fx.queue.clone(),
        mux:Mux::with_program(&fx.tmux,Duration::from_secs(5)),mux_program:fx.tmux.clone().into_os_string() }).with_scope_probe(Vec::new))
}

/// Com o painel de terminal: sem ele a guarda da reabertura de um terminal não abre.
async fn terminal_registry(fx:&Fixture) -> Arc<RuntimeRegistry> {
    let registry = crate::runtime_open::registry_with(|registry|registry
        .with_codex_environment(AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned()),("PATH".to_owned(),std::env::var("PATH").unwrap())].into()))
        .with_terms(Arc::new(hangar_server::term::Terms::default()))).await;
    registry.bind_watcher(fx_watcher(fx));
    registry
}

fn generation(fx:&Fixture,key:&str) -> u64 {
    hangar_server::runtime::queue::state_generation(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()
}

fn gone(pid:u32) -> bool { std::fs::read_to_string(format!("/proc/{pid}/cmdline")).unwrap_or_default().is_empty() }

fn to_bypass() -> SessionChange {
    SessionChange { reason:ChangeReason::Bypass,surface:None,account:None,permission_mode:Some(hangar_server::session_open::PermissionMode::BypassPermissions),
        model:None,effort:None,service_tier:None }
}

#[tokio::test]
async fn a_terminal_session_goes_headless_on_the_same_conversation_and_mode() {
    let fx = fixture();
    fx.transcript();
    let key = "34".repeat(16);
    terminal_with_spec(&fx,&key);
    // Na fotografia do restore: sem sair dela antes do pane fechar, o tique seguinte a daria por caída.
    std::fs::write(fx.home.join(".hangar").join(hangar_server::session_open::restore::FILE),
        format!(r#"{{"sessions":{{"{key}":{{"name":"s1","provider":"claude","conversation":"{SID}"}}}}}}"#)).unwrap();
    assert!(hangar_server::session_open::restore::read(&fx.home).sessions.contains_key(&key));
    let old_agent = fx.agent().unwrap();
    let registry = headless_registry(&fx).await;
    let reopened = registry.reopen_claude_session("s1",mode_switch(false),None).await.expect("é sessão Claude daqui");
    let reopened = reopened.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    assert!(reopened.changed);
    assert!(gone(old_agent),"o pane fechou");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!((meta["headless"].as_bool(),meta["session_id"].as_str(),meta["permission_mode"].as_str(),meta["key"].as_str()),
        (Some(true),Some(SID),Some("acceptEdits"),Some(key.as_str())));
    assert!(!hangar_server::session_open::restore::read(&fx.home).sessions.contains_key(&key),"fora da fotografia");
    registry.close_with_kill(&key,generation(&fx,&key)).await.unwrap();
}

/// O passo do meio da troca falha, com o terminal antigo já fechado.
struct MoveFails;
impl hangar_server::runtime::claude_reopen::Between for MoveFails {
    fn check<'a>(&'a self,_:&'a hangar_server::session_open::SessionSpec,_:&'a hangar_server::session_open::SessionSpec,_:&'a str)
        -> futures_util::future::BoxFuture<'a,Result<(),hangar_server::runtime::protocol::RuntimeError>> { Box::pin(async { Ok(()) }) }
    fn apply<'a>(&'a self,_:&'a hangar_server::session_open::SessionSpec,_:&'a hangar_server::session_open::SessionSpec,_:&'a str)
        -> futures_util::future::BoxFuture<'a,Result<(),hangar_server::runtime::protocol::RuntimeError>> {
        Box::pin(async { Err(hangar_server::runtime::protocol::RuntimeError::new("move_failed","a conversa não mudou de conta")) })
    }
    fn undo<'a>(&'a self,_:&'a hangar_server::session_open::SessionSpec,_:&'a hangar_server::session_open::SessionSpec,_:&'a str)
        -> futures_util::future::BoxFuture<'a,Result<(),hangar_server::runtime::protocol::RuntimeError>> { Box::pin(async { Ok(()) }) }
}

/// A ida para sem terminal que falha com o pane já fechado reabre o terminal: a sessão volta à fotografia.
#[tokio::test]
async fn a_failed_switch_that_returns_to_the_terminal_stays_in_the_restore_snapshot() {
    let fx = fixture();
    fx.transcript();
    let key = "36".repeat(16);
    terminal_with_spec(&fx,&key);
    let sessions = json!({key:{"name":"s1","provider":"claude","conversation":SID}});
    std::fs::write(fx.home.join(".hangar").join(hangar_server::session_open::restore::FILE),json!({"mux_started":1,"sessions":sessions}).to_string()).unwrap();
    let before = hangar_server::session_open::restore::read(&fx.home);
    let old_agent = fx.agent().unwrap();
    let registry = headless_registry(&fx).await;
    let failure = registry.reopen_claude_session("s1",mode_switch(false),Some(&MoveFails)).await.expect("é sessão Claude daqui").err();
    let after = hangar_server::session_open::restore::read(&fx.home);
    fx.finish();
    let failure = failure.map(|f|(f.error.code,f.stopped,f.landed));
    assert_eq!(failure,Some(("move_failed".into(),true,Some(hangar_server::session_open::Surface::Terminal))));
    assert!(gone(old_agent),"o pane antigo fechou");
    assert_eq!(after,before);
}

/// R1.3 (D16): o Claude sem terminal aberto aqui cujo agente sobrevive ao cano não fecha pelo nome: o
/// `DELETE` é 500 `session_kill_unconfirmed`, e sidecar e fila ficam para a próxima tentativa.
#[tokio::test]
async fn delete_r1_3_headless_claude_whose_agent_outlives_the_cano_is_500() {
    let fx = fixture();
    fx.transcript();
    let key = "3a".repeat(16);
    terminal_with_spec(&fx,&key);
    std::fs::write(fx.home.join("stubborn-agent"),"").unwrap();
    let registry = headless_registry(&fx).await;
    let reopened = registry.reopen_claude_session("s1",mode_switch(false),None).await.expect("é sessão Claude daqui");
    assert!(reopened.is_ok(),"{:?}",reopened.err().map(|f|f.error.code));
    let (_,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let response = crate::fake::client().delete(format!("http://{server}/api/sessions/s1")).bearer_auth(crate::fake::OWNER).send().await.unwrap();
    let status = response.status().as_u16();
    let body:Value = serde_json::from_str(&response.text().await.unwrap()).unwrap_or(Value::Null);
    let agent = std::fs::read_to_string(fx.home.join("stubborn-agent.pid")).ok().and_then(|pid|pid.trim().parse::<u32>().ok());
    if let Some(pid) = agent {
        let _ = std::process::Command::new("pkill").args(["-9","-P",&pid.to_string()]).status();
        let _ = std::process::Command::new("kill").args(["-9",&pid.to_string()]).status();
    }
    assert!(agent.is_some(),"o agente seguiu vivo depois do cano");
    assert_eq!((status,body["detail"]["code"].as_str()),(500,Some("session_kill_unconfirmed")),"{body}");
    assert!(fx.sidecar_path("s1").exists(),"sidecar conservado");
    assert!(hangar_server::runtime::queue::try_state_exists(&fx.queue.join(format!("runtime/{key}.json"))).unwrap(),"fila conservada");
}

/// R1-01 (decisões 1 e 3): o convidado com conta fecha o Claude sem terminal aberto aqui pelo fechamento
/// do dono: a sessão sai do registro, sidecar e fila também, e o Python não recebe nada.
#[tokio::test]
async fn delete_r1_01_login_guest_closes_a_headless_claude_of_the_rust() {
    let fx = fixture();
    fx.transcript();
    let key = "3b".repeat(16);
    terminal_with_spec(&fx,&key);
    let registry = headless_registry(&fx).await;
    let reopened = registry.reopen_claude_session("s1",mode_switch(false),None).await.expect("é sessão Claude daqui");
    assert!(reopened.is_ok(),"{:?}",reopened.err().map(|f|f.error.code));
    let (_,server,token) = crate::runtime_codex_watch::serve_guest(registry.clone(),&fx.home,&fx.home.join(".claude"),&fx.tmux).await;
    crate::session_close_by_name::guest_owns(&fx.home, "s1");
    let response = crate::fake::client().delete(format!("http://{server}/api/sessions/s1")).bearer_auth(token).send().await.unwrap();
    let status = response.status().as_u16();
    let body:Value = serde_json::from_str(&response.text().await.unwrap()).unwrap_or(Value::Null);
    assert_eq!((status,body),(200,json!({"ok":true,"warning":null})));
    assert!(!registry.has_entry(None,"s1").await,"a entrada saiu");
    assert!(!fx.sidecar_path("s1").exists(),"sidecar apagado");
    // O fechamento não apaga a fila: esvazia e grava nela o fim da vida, que é o que a encerra.
    let queue = serde_json::to_string(&hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().expect("fila com o fechamento")).unwrap();
    assert!(queue.contains(r#""closed":true"#),"fila sem o fechamento gravado: {queue}");
}

/// Rodapé sem o modo na hora de ir ao sem terminal: o modo sai do spec.
#[tokio::test]
async fn an_unreadable_footer_does_not_change_the_mode_of_the_switch_to_headless() {
    let fx = fixture();
    fx.transcript();
    let key = "35".repeat(16);
    terminal_with_spec(&fx,&key);
    std::fs::write(fx.state.with_extension("screen"),UNREADABLE_FOOTER).unwrap();
    let old_agent = fx.agent().unwrap();
    let registry = headless_registry(&fx).await;
    let reopened = registry.reopen_claude_session("s1",mode_switch(false),None).await.expect("é sessão Claude daqui");
    assert!(reopened.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap().changed);
    assert!(gone(old_agent),"o pane fechou");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!((meta["headless"].as_bool(),meta["permission_mode"].as_str()),(Some(true),Some("acceptEdits")));
    let args = std::fs::read_to_string(fx.home.join("claude.args")).unwrap();
    assert!(args.contains(&format!("--resume {SID}")) && args.contains("--permission-mode acceptEdits"),"{args}");
    registry.close_with_kill(&key,generation(&fx,&key)).await.unwrap();
}

/// Rodapé sem o modo na hora de recarregar: o pane novo abre no modo do spec. Quem confirma a volta é o
/// rodapé do pane novo.
#[tokio::test]
async fn an_unreadable_footer_does_not_change_the_mode_of_a_reload() {
    let fx = fixture();
    fx.transcript();
    let key = "57".repeat(16);
    terminal_with_spec(&fx,&key);
    std::fs::write(fx.state.with_extension("screen"),UNREADABLE_FOOTER).unwrap();
    std::fs::write(fx.state.with_extension("next-screen"),FOOTER).unwrap();
    let old_agent = fx.agent().unwrap();
    let registry = terminal_registry(&fx).await;
    let change = SessionChange { reason:ChangeReason::Reload,surface:None,account:None,permission_mode:None,model:None,effort:None,service_tier:None };
    let reopened = registry.reopen_claude_session("s1",change,None).await.expect("é sessão Claude daqui");
    reopened.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    assert!(gone(old_agent),"o Claude antigo saiu");
    let args = fx.args();
    let command = args.last().unwrap();
    assert!(command.contains(&format!("claude --resume {SID}")) && command.contains("--permission-mode acceptEdits"),"{command}");
    let (found,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

#[tokio::test]
async fn bypass_reopens_a_terminal_on_the_same_conversation() {
    let fx = fixture();
    fx.transcript();
    let key = "78".repeat(16);
    terminal_with_spec(&fx,&key);
    let old_agent = fx.agent().unwrap();
    // A reabertura só termina ao ver o modo pedido no rodapé do pane novo.
    std::fs::write(fx.state.with_extension("screen"),"\n❯ \n  ⏵⏵ bypass permissions on (shift+tab to cycle)\n").unwrap();
    let registry = terminal_registry(&fx).await;
    let reopened = registry.reopen_claude_session("s1",to_bypass(),None).await.expect("é sessão Claude daqui");
    reopened.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    assert!(gone(old_agent),"o Claude antigo saiu");
    let args = fx.args();
    let command = args.last().unwrap();
    assert!(command.contains(&format!("claude --resume {SID}")) && command.contains("--permission-mode bypassPermissions"),"{command}");
    let (found,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

#[tokio::test]
async fn bypass_reopens_a_headless_session_on_the_same_conversation() {
    let fx = fixture();
    fx.transcript();
    let key = "9a".repeat(16);
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"manual","cano":null}));
    let registry = headless_registry(&fx).await;
    let reopened = registry.reopen_claude_session("s1",to_bypass(),None).await.expect("é sessão Claude daqui");
    reopened.map_err(|f|(f.error.code,f.error.message,f.stopped)).unwrap();
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!((meta["permission_mode"].as_str(),meta["session_id"].as_str()),(Some("bypassPermissions"),Some(SID)));
    let args = std::fs::read_to_string(fx.home.join("claude.args")).unwrap();
    assert!(args.contains(&format!("--resume {SID}")) && args.contains("--permission-mode bypassPermissions"),"{args}");
    registry.close_with_kill(&key,generation(&fx,&key)).await.unwrap();
}

/// R4-08 (`api.py:3168-3186`): pela rota, o Claude sem terminal que recusa o bypass pelo pedido de controle
/// (`permission_boot_rejected`) reabre já em bypass na mesma conversa, e a resposta é 200.
#[tokio::test]
async fn r4_08_bypass_refused_by_a_headless_claude_reopens_it_in_bypass_through_the_route() {
    let fx = fixture();
    fx.transcript();
    let key = "5d".repeat(16);
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"manual","cano":null}));
    std::fs::write(fx.home.join("refuse-bypass"),"").unwrap();
    let registry = headless_registry(&fx).await;
    let (_,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let (status,body) = post(server,"permission-mode",json!({"mode":"bypassPermissions"})).await;
    assert_eq!(status,200,"{body}");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!((meta["permission_mode"].as_str(),meta["session_id"].as_str()),(Some("bypassPermissions"),Some(SID)));
    let args = std::fs::read_to_string(fx.home.join("claude.args")).unwrap();
    assert!(args.lines().last().is_some_and(|line|line.contains(&format!("--resume {SID}")) && line.contains("--permission-mode bypassPermissions")),"{args}");
    registry.close_with_kill(&key,generation(&fx,&key)).await.unwrap();
}

/// R4-09 (`api.py:3188,3215-3227`): pela rota, bypass fora do ciclo do Shift+Tab (o processo não tem a flag)
/// vai à reabertura em bypass sem girar o modo: nenhum Shift+Tab chega ao pane.
#[tokio::test]
async fn r4_09_bypass_outside_the_cycle_reopens_through_the_route_without_shift_tab() {
    let fx = fixture();
    fx.transcript();
    let key = "6e".repeat(16);
    terminal_with_spec(&fx,&key);
    // A tela do pane que nasce na reabertura já mostra o bypass; a de agora, o modo de antes.
    std::fs::write(fx.state.with_extension("next-screen"),"\n❯ \n  ⏵⏵ bypass permissions on (shift+tab to cycle)\n").unwrap();
    // A memória de modos que o servidor liga ao registro (`lib.rs`): sem ela o ator recusa a troca.
    let memory = Arc::new(std::sync::Mutex::new(hangar_server::state::permission::PermissionMemory::default()));
    let registry = crate::runtime_open::registry_with(|registry|registry
        .with_codex_environment(AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned()),("PATH".to_owned(),std::env::var("PATH").unwrap())].into()))
        .with_terms(Arc::new(hangar_server::term::Terms::default())).with_permissions(memory)).await;
    registry.bind_watcher(fx_watcher(&fx));
    let (_,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let (status,body) = post(server,"permission-mode",json!({"mode":"bypassPermissions"})).await;
    assert_eq!((status,body["reopened"].clone(),body["current"].clone()),(200,json!(true),json!("bypassPermissions")),"{body}");
    let sent = std::fs::read_to_string(fx.state.with_extension("sent")).unwrap_or_default();
    assert!(!sent.contains("BTab"),"nenhum Shift+Tab: {sent}");
    assert!(command(&fx.args()).contains("--permission-mode bypassPermissions"),"{:?}",fx.args());
    let (found,_) = registry.terminal_view("s1").await.unwrap();
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

/// Pergunta aberta na tela: a troca de modo recusa com a frase do app e nada muda.
#[tokio::test]
async fn an_open_question_holds_the_mode_switch_of_a_terminal() {
    let fx = fixture();
    fx.transcript();
    let key = "bc".repeat(16);
    terminal_with_spec(&fx,&key);
    let old_agent = fx.agent().unwrap();
    // A chamada da pergunta está no transcript, como na vida real: sem ela o sidecar vira órfão passada a
    // carência (`ASK_GRACE`), e sob carga a troca chegava depois dela, já sem pergunta aberta.
    let transcript = fx.home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy())).join(format!("{SID}.jsonl"));
    let call = json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{}}]}});
    std::fs::write(&transcript,format!("{}{call}\n",std::fs::read_to_string(&transcript).unwrap())).unwrap();
    let asks = fx.home.join(".claude/.hangar-askq");
    std::fs::create_dir_all(&asks).unwrap();
    std::fs::write(asks.join(format!("{SID}.json")),json!({"tool_use_id":"t1","tool_input":{"questions":[
        {"question":"Cor?","header":"Cor","multiSelect":false,"options":[{"label":"Azul","description":""},{"label":"Verde","description":""}]}]}}).to_string()).unwrap();
    let registry = terminal_registry(&fx).await;
    let (_python,server) = crate::runtime_codex_watch::serve_owner(registry).await;
    let (status,body) = post(server,"modo-execucao",json!({"terminal":false})).await;
    assert_eq!((status,body["detail"]["code"].as_str(),body["detail"]["msg"].as_str()),
        (409,Some("erro_sessao_esperando_resposta"),Some("há uma permissão ou pergunta esperando resposta")),"{body}");
    assert!(!gone(old_agent),"o Claude do terminal segue vivo");
    assert!(!fx.sidecar_path("s1").exists());
    fx.finish();
}

fn seed_quota(fx:&Fixture,account:&std::path::Path,pct:f64) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    std::fs::write(account.join(".hangar-conta"),"").unwrap();
    let cache = json!({format!("claude:{}",account.display()):{"gravado_em":now,
        "cota":{"estado":"lida","janelas":[{"rotulo":"5h","pct":pct}],"ts":now,"motivo":null,"reset_credits":null}}});
    std::fs::create_dir_all(fx.home.join(".hangar")).unwrap();
    std::fs::write(fx.home.join(".hangar/cotas-cache.json"),cache.to_string()).unwrap();
}

#[tokio::test]
async fn a_full_destination_account_is_refused_before_anything_stops() {
    let fx = fixture();
    let b = account_b(&fx);
    logged_in_default(&fx);
    fx.transcript();
    terminal_with_spec(&fx,&"e1".repeat(16));
    let (agent,before) = (fx.agent().unwrap(),fx.args());
    seed_quota(&fx,&b,99.5);
    let server = serve_with_accounts(&fx,terminal_registry(&fx).await).await;
    let (status,body) = post(server,"conta",json!({"config_dir":b})).await;
    assert_eq!((status,&body["detail"]),(409,&json!({"code":"erro_conta_cheia","params":{"conta":"b","pct":99.5},"msg":"a conta b está em 100% da cota"})),"{body}");
    assert!(!gone(agent),"o Claude do terminal segue vivo");
    assert_eq!(fx.args(),before,"nenhum terminal novo");
    fx.finish();
}

#[tokio::test]
async fn an_unknown_account_folder_is_refused() {
    let fx = fixture();
    logged_in_default(&fx);
    fx.transcript();
    terminal_with_spec(&fx,&"e2".repeat(16));
    let (agent,before) = (fx.agent().unwrap(),fx.args());
    let server = serve_with_accounts(&fx,terminal_registry(&fx).await).await;
    let (status,body) = post(server,"conta",json!({"config_dir":fx.home.join(".claude-x")})).await;
    assert_eq!((status,body["detail"]["code"].as_str(),body["detail"]["msg"].as_str()),(400,Some("erro_config_dir_invalido"),Some("config_dir invalido")),"{body}");
    assert!(!gone(agent),"o Claude do terminal segue vivo");
    assert_eq!(fx.args(),before,"nenhum terminal novo");
    fx.finish();
}

#[tokio::test]
async fn switching_to_the_account_the_terminal_is_in_changes_nothing() {
    let fx = fixture();
    logged_in_default(&fx);
    fx.transcript();
    let key = "de".repeat(16);
    terminal_with_spec(&fx,&key);
    let (old_agent,before) = (fx.agent().unwrap(),fx.args());
    let registry = fx.registry().await;
    let server = serve_with_accounts(&fx,registry.clone()).await;
    let current = fx.home.join(".claude");
    let (status,body) = post(server,"conta",json!({"config_dir":current})).await;
    assert_eq!((status,&body),(200,&json!({"ok":true,"config_dir":current})),"{body}");
    assert!(!gone(old_agent),"o Claude do terminal segue vivo");
    assert_eq!(fx.args(),before,"nenhum terminal novo");
    fx.finish();
}

#[tokio::test]
async fn the_account_route_moves_a_headless_conversation_to_the_new_account() {
    let fx = fixture();
    let b = account_b(&fx);
    logged_in_default(&fx);
    fx.transcript();
    let key = "f1".repeat(16);
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"acceptEdits","cano":null}));
    let registry = headless_registry(&fx).await;
    let server = serve_with_accounts(&fx,registry.clone()).await;
    let (status,body) = post(server,"conta",json!({"config_dir":b})).await;
    assert_eq!((status,&body),(200,&json!({"ok":true,"config_dir":b})),"{body}");
    let project = hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy());
    assert!(b.join(format!("projects/{project}/{SID}.jsonl")).exists(),"a conversa foi para a conta B");
    assert!(!fx.home.join(format!(".claude/projects/{project}/{SID}.jsonl")).exists(),"nada ficou na conta de antes");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!((meta["headless"].as_bool(),meta["config_dir"].as_str(),meta["session_id"].as_str()),(Some(true),b.to_str(),Some(SID)));
    registry.close_with_kill(&key,generation(&fx,&key)).await.unwrap();
}

#[tokio::test]
async fn a_provider_switch_preserves_the_claude_conversation_and_surface() {
    use crate::remote_browser::support::Server;
    let proxy = Server::owner(axum::Router::new().route("/v1/models", axum::routing::get(|| async {
        ([("content-type", "application/json")], r#"{"data":[{"id":"pro/gpt-6-pro","context_length":200000},{"id":"plus/gpt-6-plus"}]}"#)
    }))).await;
    for headless in [false, true] {
        let fx = fixture();
        let key = "f3".repeat(16);
        logged_in_default(&fx);
        fx.transcript();
        let project = hangar_workspace::worktrees::sanitize_cwd(&fx.cwd.to_string_lossy());
        let transcript = fx.home.join(format!(".claude/projects/{project}/{SID}.jsonl"));
        let history = std::fs::read(&transcript).unwrap();
        let config = fx.home.join(".cli-proxy-api");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("config.yaml"), format!("host: 127.0.0.1\nport: {}\napi-keys: [fixture-key]\n",proxy.address.port())).unwrap();
        let credential = json!({"type":"codex","account_id":"fixture-pro","email":"pro@example.test","prefix":"pro","plan_type":"pro"});
        let binding = hangar_server::engines::proxy::binding_id(&credential).unwrap();
        std::fs::write(config.join("pro.json"), credential.to_string()).unwrap();
        std::fs::write(fx.home.join(".claude/engines.json"),json!({"target":{
            "base_url":format!("http://{}",proxy.address),"api_key":"fixture-key","model":"gpt-6-pro","cliproxy_binding":binding
        }}).to_string()).unwrap();
        let registry = headless_registry(&fx).await;
        crate::write_executable(&fx.home.join("bin/hangar-engine"), "#!/bin/sh\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n");
        if headless {
            fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"acceptEdits","cano":null}));
        } else { terminal_with_spec(&fx, &key); }
        let server = serve_with_accounts(&fx, registry.clone()).await;
        let entry = hangar_server::engines::proxy::resolve_binding(&hangar_server::accounts::AccountService::new(home_env(&fx)), &binding).unwrap();
        let request = json!({"source":{"lifecycle_id":format!("k:{key}"),"jsonl":transcript,"headless":headless,"engine":null,"engine_account":null,"engine_binding":null},
            "engine":"target","engine_account":entry["account"],"engine_binding":binding,"model":"gpt-6-pro"});
        let mut rejected = request.clone();
        rejected["model"] = json!("gpt-6-plus");
        let before = fx.spawns();
        assert_eq!(post(server,"engine/provider",rejected).await.0, 409);
        assert_eq!(fx.spawns(), before);
        let mut stale = request.clone();
        stale["source"]["headless"] = json!(!headless);
        assert_eq!(post(server,"engine/provider",stale).await.0, 409);
        assert_eq!(fx.spawns(), before);
        let (status, result) = post(server,"engine/provider",request).await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["engine_binding"], binding);
        assert_eq!(result["service_tier"], "default");
        assert_eq!(std::fs::read(&transcript).unwrap(), history);
        let stored = hangar_server::session_open::record::read(&fx.home, &key).unwrap().unwrap();
        assert_eq!(stored.conversation.as_deref(), Some(SID));
        assert_eq!(stored.surface, if headless { Surface::Headless } else { Surface::Terminal });
        assert_eq!(stored.model.as_deref(), Some("gpt-6-pro"));
        if !headless {
            let command = fx.args().last().cloned().unwrap();
            assert!(command.contains("--service-tier default") && command.contains("--account-binding"), "{command}");
        }
        registry.close_with_kill(&key,generation(&fx,&key)).await.unwrap();
        fx.finish();
    }
    proxy.close().await;
}

#[tokio::test]
async fn resume_refuses_a_bad_id_and_a_session_that_does_not_exist() {
    let fx = fixture();
    // O multiplexador de pé com outra sessão: `s1` não existe.
    std::process::Command::new(&fx.tmux).args(["new-session","-d","-s","outra","-c"]).arg(&fx.cwd).status().unwrap();
    let (_python,server) = crate::runtime_codex_watch::serve_owner(fx.registry().await).await;
    let (status,body) = post(server,"resume",json!({"session_id":"nao-e-uuid"})).await;
    assert_eq!((status,body["detail"]["code"].as_str(),body["detail"]["msg"].as_str()),(422,Some("erro_session_id_invalido"),Some("session_id invalido")),"{body}");
    let (status,body) = post(server,"resume",json!({"session_id":SID})).await;
    assert_eq!((status,body["detail"]["code"].as_str(),body["detail"]["msg"].as_str()),(404,Some("erro_sessao_inexistente"),Some("sessao nao encontrada")),"{body}");
    fx.finish();
}

fn home_env(fx:&Fixture) -> AccountEnvironment {
    AccountEnvironment::from_map([("HOME".to_owned(),fx.home.to_string_lossy().into_owned()),("PATH".to_owned(),std::env::var("PATH").unwrap())].into())
}

/// A sessão `s1` adormecida: o spec com terminal e o sidecar sem processo com a marca `asleep`.
fn asleep_terminal(fx:&Fixture,key:&str) {
    fx.transcript();
    let spec = json!({"version":1,"key":key,"name":"s1","cwd":fx.cwd,"provider":"claude","surface":"terminal","account":{"kind":"default"},
        "account_source":"default","model":null,"effort":null,"service_tier":null,"permission_mode":"acceptEdits","subagent_model":null,
        "customizations":null,"jev":false,"read_only":false,"worktree":null,"creator":null,"created_at":1.0});
    std::fs::create_dir_all(fx.home.join(".hangar/session-specs")).unwrap();
    std::fs::write(fx.home.join(format!(".hangar/session-specs/{key}.json")),spec.to_string()).unwrap();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,
        "permission_mode":"acceptEdits","asleep":{"wake_surface":"terminal","since":1.0}}));
}

fn asleep_waking() -> String { hangar_server::runtime::gateway::ASLEEP_WAKING.to_owned() }

/// Adormecer: o Claude e o terminal saem, o shell escondido também, e o sidecar sem processo leva a marca;
/// o spec segue com terminal, a fila passa à geração seguinte e a sessão sai da fotografia do restore.
#[tokio::test]
async fn sleep_terminal_writes_asleep_sidecar_and_keeps_terminal_spec() {
    let fx = fixture();
    fx.transcript();
    let key = "a1".repeat(16);
    terminal_with_spec(&fx,&key);
    std::fs::write(fx.state.with_extension("term"),"").unwrap();
    let agent = fx.agent().unwrap();
    let mut sessions = serde_json::Map::new();
    sessions.insert(key.clone(),json!({"name":"s1","provider":"claude","conversation":SID}));
    std::fs::create_dir_all(fx.home.join(".hangar")).unwrap();
    std::fs::write(fx.home.join(".hangar/session-restore.json"),json!({"mux_started":1,"sessions":sessions}).to_string()).unwrap();
    let in_snapshot = || hangar_server::session_open::restore::read(&fx.home).sessions.values().any(|entry|entry.name=="s1");
    assert!(in_snapshot(),"a fotografia do teste tem a sessão");
    let registry = terminal_registry(&fx).await;
    registry.adopt_claude_terminal("s1").await.map_err(|e|e.code).unwrap();
    let before = registry.terminal_target("s1").await.map_err(|e|e.code).unwrap().expect("adotado").generation;
    let slept = registry.sleep_claude_terminal("s1",Duration::ZERO).await.map_err(|e|(e.code,e.message));
    assert_eq!(slept,Ok(true));
    assert!(gone(agent),"o Claude saiu");
    assert!(!fx.state.exists(),"o terminal fechou");
    assert!(!fx.state.with_extension("term").exists(),"o shell escondido fechou junto");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!((meta["asleep"]["wake_surface"].as_str(),meta["headless"].as_bool(),meta["session_id"].as_str(),meta["key"].as_str(),meta["permission_mode"].as_str()),
        (Some("terminal"),Some(true),Some(SID),Some(key.as_str()),Some("acceptEdits")),"{meta}");
    assert!(meta["asleep"]["since"].as_f64().is_some_and(|since|since>0.0),"{meta}");
    assert!(meta["cano"].is_null(),"sem processo, nada sobe sem terminal: {meta}");
    let spec:Value = serde_json::from_slice(&std::fs::read(fx.home.join(format!(".hangar/session-specs/{key}.json"))).unwrap()).unwrap();
    assert_eq!(spec["surface"],"terminal","o spec segue com terminal");
    assert!(!in_snapshot(),"fora da fotografia: o reboot não a reabre");
    assert_eq!(generation(&fx,&key),before+1,"a vida que acordar é a geração seguinte");
    assert!(registry.terminal_view("s1").await.is_none(),"nenhuma entrada fica aberta");
}

/// O terminal da sessão `s1` adotado, com o painel de terminal ligado; `shell`: um comando roda no shell do Claude.
struct Awake { fx:Fixture, agent:u32, registry:Arc<RuntimeRegistry>, terms:Arc<hangar_server::term::Terms> }

async fn awake_terminal(key:&str,shell:bool) -> Awake {
    let fx = fixture();
    fx.transcript();
    if shell { std::fs::write(fx.state.with_extension("shell"),"sh -c 'while :; do sleep 1; done' &\nwait\n").unwrap(); }
    terminal_with_spec(&fx,key);
    let agent = fx.agent().unwrap();
    let terms = Arc::new(hangar_server::term::Terms::default());
    let registry = crate::runtime_open::registry_with(|registry|registry.with_codex_environment(home_env(&fx)).with_terms(terms.clone())).await;
    registry.bind_watcher(fx_watcher(&fx));
    registry.adopt_claude_terminal("s1").await.map_err(|e|e.code).unwrap();
    Awake { fx,agent,registry,terms }
}

impl Awake {
    /// Pedir para adormecer desiste, e nada muda.
    async fn refused(self,after:Duration,what:&str) {
        let outcome = self.registry.sleep_claude_terminal("s1",after).await.map_err(|e|(e.code,e.message));
        // Lido antes do `pkill`: o `claude` falso que espera o filho sai junto com ele.
        let alive = !gone(self.agent);
        // O comando do shell não morre com o Claude: sai antes.
        let _ = std::process::Command::new("pkill").args(["-P",&self.agent.to_string()]).status();
        self.fx.finish();
        assert_eq!(outcome,Ok(false),"{what}");
        assert!(alive,"{what}: o Claude seguiu vivo");
        assert!(!self.fx.sidecar_path("s1").exists(),"{what}: sem sidecar");
    }
}

/// Atividade entre a escolha da vigia e o fechamento: tudo é conferido de novo com a porta fechada.
#[tokio::test]
async fn sleep_terminal_gives_up_when_busy() {
    // Mexida há pouco: o tempo parado conta do transcript, não da linha da lista.
    awake_terminal(&"b1".repeat(16),false).await.refused(Duration::from_secs(3600),"transcript recente").await;
    let awake = awake_terminal(&"b2".repeat(16),false).await;
    let asks = awake.fx.home.join(".claude/.hangar-askq");
    std::fs::create_dir_all(&asks).unwrap();
    std::fs::write(asks.join(format!("{SID}.json")),json!({"tool_use_id":"t1","tool_input":{"questions":[
        {"question":"Cor?","header":"Cor","multiSelect":false,"options":[{"label":"Azul","description":""},{"label":"Verde","description":""}]}]}}).to_string()).unwrap();
    awake.refused(Duration::ZERO,"pergunta aberta").await;
    let awake = awake_terminal(&"b3".repeat(16),false).await;
    awake.registry.queue_action("s1","fila".into(),hangar_server::runtime::queue::Action::Append { text:"fila".into(),delivered:false,ts:None,
        pre_transcript:false,entry_id:Some("fila".into()) }).await.map_err(|e|e.code).unwrap();
    awake.refused(Duration::ZERO,"fila pendente").await;
    awake_terminal(&"b4".repeat(16),true).await.refused(Duration::ZERO,"comando no shell").await;
    let awake = awake_terminal(&"b5".repeat(16),false).await;
    awake.terms.mark_open_for_test("s1",&hangar_server::diag::DiagClient::new()).await;
    awake.refused(Duration::ZERO,"terminal do rodapé").await;
    let awake = awake_terminal(&"b6".repeat(16),false).await;
    std::fs::write(awake.fx.state.with_extension("attached"),"").unwrap();
    awake.refused(Duration::ZERO,"cliente do multiplexador olhando").await;
}

/// O sono tira a sessão da fotografia antes de pará-la: recusada a parada, ela volta para lá na hora.
#[tokio::test]
async fn sleep_refused_at_the_stop_keeps_the_session_in_the_restore_snapshot() {
    let key = "b7".repeat(16);
    let awake = awake_terminal(&key,false).await;
    let home = awake.fx.home.clone();
    let sessions = json!({key:{"name":"s1","provider":"claude","conversation":SID}});
    std::fs::create_dir_all(home.join(".hangar")).unwrap();
    std::fs::write(home.join(".hangar/session-restore.json"),json!({"mux_started":1,"sessions":sessions}).to_string()).unwrap();
    let before = hangar_server::session_open::restore::read(&home);
    std::fs::write(awake.fx.state.with_extension("copy"),"").unwrap();
    let outcome = awake.registry.sleep_claude_terminal("s1",Duration::ZERO).await.map_err(|e|(e.code,e.message));
    let after = hangar_server::session_open::restore::read(&home);
    awake.fx.finish();
    assert_eq!(outcome,Ok(false),"alguém está olhando");
    assert_eq!(after,before);
}

/// Duas mensagens na adormecida, a segunda no meio do acordar: as duas guardadas, um acordar só e um terminal
/// só; a reabertura de acordar que chega depois acha a marca fora, com a porta fechada, e não reabre por cima.
/// Guardadas como `pre_transcript` na fila que a vida nova (geração seguinte) assume, elas valem para ela
/// mesmo com o terminal nascendo depois.
#[tokio::test]
async fn write_to_asleep_queues_text_and_wakes_once() {
    let fx = fixture();
    let key = "c1".repeat(16);
    asleep_terminal(&fx,&key);
    std::fs::write(fx.state.with_extension("hold"),"").unwrap();
    // A vida nova digita a fila no pane: sem isso a entrega falharia e a linha ficaria incerta.
    std::fs::write(fx.state.with_extension("keys"),"").unwrap();
    let registry = fx.registry().await;
    let (_,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let stored = (200,json!({"ok":true,"delivered":false,"steered":false,"native":false}));
    assert_eq!(post(server,"input",json!({"text":"um"})).await,stored,"a primeira guarda e acorda");
    until("o acordar chegou à subida do terminal",||{let held=fx.state.with_extension("held");async move {held.exists()}}).await;
    assert_eq!(registry.waking_key("s1"),Some(key.clone()));
    assert_eq!(post(server,"input",json!({"text":"dois"})).await,stored,"a segunda, no meio do acordar, também vai à fila");
    assert_eq!(registry.write_health("s1").await,Some(false),"acordando, o painel fica sem botões");
    let queued:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
    let first = queued["rows"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(queue_panel(server,reqwest::Method::DELETE,&format!("queue/{first}?only_waiting=true"),Value::Null).await,409,"no meio do acordar: recusa, sem mexer");
    std::fs::remove_file(fx.state.with_extension("hold")).unwrap();
    until("acordou",||{let registry=registry.clone();async move {registry.waking_key("s1").is_none()}}).await;
    let (found,_) = registry.terminal_view("s1").await.expect("acordou com terminal");
    assert_eq!(found,key);
    let late = SessionChange { reason:ChangeReason::ParkWake,surface:Some(Surface::Terminal),account:None,permission_mode:None,model:None,effort:None,service_tier:None };
    let late = registry.reopen_claude_session("s1",late,None).await.expect("é sessão Claude daqui").map_err(|f|f.error.code).unwrap();
    assert!(!late.changed,"nada reabre por cima");
    assert_eq!(fx.spawns(),1,"um terminal só");
    assert!(command(&fx.args()).contains(&format!("claude --resume {SID}")),"a mesma conversa");
    assert!(!fx.sidecar_path("s1").exists(),"a marca saiu com o sidecar");
    let loaded = hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap();
    let state:Value = serde_json::to_value(&loaded).unwrap();
    assert_eq!(state["generation"],2,"a vida nova é a geração seguinte");
    // Em linhas separadas ou no lote que a entrega junta: as duas, na ordem.
    let ours:Vec<&Value> = state["rows"].as_array().unwrap().iter()
        .filter(|r|r["text"].as_str().is_some_and(|text|text.lines().any(|line|line=="um" || line=="dois"))).collect();
    assert_eq!(ours.iter().map(|r|r["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n"),"um\ndois","{state}");
    let born_later = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()+60.0;
    let waiting = hangar_server::runtime::queue::waiting_ids(&loaded,born_later);
    for row in ours {
        assert_eq!(row["pre_transcript"],true,"{row}");
        assert_ne!(row["desistiu"],true,"{row}");
        assert!(row["delivered"]==true || waiting.iter().any(|id|row["id"]==id.as_str()),"a vida nova a entrega: {row}");
    }
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// Mensagem que chega com a vida nova já dona da fila e o acordar ainda conferindo a subida (o rodapé sem o
/// modo segura a confirmação): guardada pela fila do ator novo, nunca 503.
#[tokio::test]
async fn write_after_the_new_life_took_the_queue_is_stored_not_refused() {
    let fx = fixture();
    let key = "c6".repeat(16);
    asleep_terminal(&fx,&key);
    std::fs::write(fx.state.with_extension("keys"),"").unwrap();
    std::fs::write(fx.state.with_extension("next-screen"),UNREADABLE_FOOTER).unwrap();
    let registry = fx.registry().await;
    let (_python,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let stored = (200,json!({"ok":true,"delivered":false,"steered":false,"native":false}));
    assert_eq!(post(server,"input",json!({"text":"um"})).await,stored);
    until("a vida nova pegou a fila e o acordar segue",||{let registry=registry.clone();async move {
        registry.terminal_view("s1").await.is_some() && registry.waking_key("s1").is_some()}}).await;
    assert_eq!(post(server,"input",json!({"text":"tres"})).await,stored,"guardada, sem 503");
    std::fs::write(fx.state.with_extension("screen"),FOOTER).unwrap();
    until("acordou",||{let registry=registry.clone();async move {registry.waking_key("s1").is_none()}}).await;
    assert!(registry.terminal_view("s1").await.is_some(),"acordou com terminal");
    let state:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
    assert_eq!(state["generation"],2);
    let row = state["rows"].as_array().unwrap().iter().find(|r|r["text"]=="tres").cloned().unwrap_or(Value::Null);
    assert_eq!((row["pre_transcript"].as_bool(),row["desistiu"].as_bool()),(Some(true),None),"na fila da vida nova: {state}");
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// Texto guardado no sono há uma hora (um acordar anterior falhou): o acordar seguinte o devolve à fila com a
/// hora de agora, e a vida nova, nascida depois, o entrega em vez de deixá-lo de fora pelo corte de 15 min.
#[tokio::test]
async fn text_stored_long_before_the_wake_is_still_delivered() {
    let fx = fixture();
    let key = "c9".repeat(16);
    asleep_terminal(&fx,&key);
    std::fs::write(fx.state.with_extension("keys"),"").unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let registry = fx.registry().await;
    for text in ["antigo","antigo2"] { registry.queue_asleep("s1",&key,text,None).await.map_err(|e|e.code).unwrap(); }
    let path = fx.queue.join(format!("runtime/{key}.json"));
    let mut queued:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&path).unwrap().unwrap()).unwrap();
    for row in queued["rows"].as_array_mut().unwrap() { row["ts"] = json!(now-3600.0); }
    hangar_server::runtime::queue::discard(&path,&fx.queue,false).unwrap();
    std::fs::write(&path,queued.to_string()).unwrap();
    registry.clone().register_claude_headless().await;
    until("acordou",||{let registry=registry.clone();async move {
        registry.waking_key("s1").is_none() && registry.terminal_view("s1").await.is_some()}}).await;
    let loaded = hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap();
    let state:Value = serde_json::to_value(&loaded).unwrap();
    // Em linhas separadas ou no lote que a entrega junta: uma de cada, na ordem.
    let ours:Vec<&Value> = state["rows"].as_array().unwrap().iter().filter(|r|r["text"].as_str().is_some_and(|text|text.contains("antigo"))).collect();
    assert_eq!(ours.iter().map(|r|r["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n"),"antigo\nantigo2","{state}");
    let waiting = hangar_server::runtime::queue::waiting_ids(&loaded,now+60.0);
    for row in ours {
        assert!(row["ts"].as_f64().is_some_and(|ts|ts>=now),"com a hora do acordar: {row}");
        assert!(row["delivered"]==true || waiting.iter().any(|id|row["id"]==id.as_str()),"a vida nova a entrega: {row}");
    }
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

async fn queue_panel(server:std::net::SocketAddr,method:reqwest::Method,route:&str,body:Value) -> u16 {
    crate::fake::client().request(method,format!("http://{server}/api/sessions/s1/{route}"))
        .header("authorization", format!("Bearer {}", crate::fake::OWNER)).header("content-type", "application/json")
        .body(body.to_string()).send().await.unwrap().status().as_u16()
}

/// O painel da fila na adormecida (editar, mover, tirar) age no arquivo da fila: a marca fica, nenhum terminal
/// nasce e a linha tirada não sobra para a vida nova entregar.
#[tokio::test]
async fn queue_panel_on_asleep_changes_the_queue_and_wakes_nothing() {
    let fx = fixture();
    let key = "d1".repeat(16);
    asleep_terminal(&fx,&key);
    let registry = fx.registry().await;
    let (_,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    for text in ["um","dois"] { registry.queue_asleep("s1",&key,text,None).await.map_err(|e|e.code).unwrap(); }
    assert_eq!(registry.write_health("s1").await,Some(true),"o painel da adormecida tem botões");
    let rows = || -> Vec<Value> {
        let state:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
        state["rows"].as_array().unwrap().clone()
    };
    let texts = || rows().iter().map(|r|r["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let ids:Vec<String> = rows().iter().map(|r|r["id"].as_str().unwrap().to_owned()).collect();

    assert_eq!(queue_panel(server,reqwest::Method::PATCH,&format!("queue/{}",ids[0]),json!({"text":"editado"})).await,200);
    assert_eq!(texts(),["editado","dois"]);
    let (status,body) = post(server,"queue/reorder",json!({"id":ids[1],"before_id":ids[0]})).await;
    assert_eq!(status,200,"{body}");
    assert_eq!(texts(),["dois","editado"]);
    assert_eq!(queue_panel(server,reqwest::Method::DELETE,&format!("queue/{}?only_waiting=true",ids[0]),Value::Null).await,200);
    assert_eq!(texts(),["dois"],"a linha tirada saiu");
    assert_eq!(queue_panel(server,reqwest::Method::DELETE,&format!("queue/{}?only_waiting=true",ids[0]),Value::Null).await,409,"já saiu");

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(registry.waking_key("s1").is_none(),"nada acorda");
    assert_eq!(fx.spawns(),0,"nenhum terminal nasce");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!(meta["asleep"]["wake_surface"],"terminal","segue adormecida");
}

/// Outra reabertura da adormecida tem a vaga de acordar (aqui a troca de modo) e falha: ela volta a dormir.
/// A mensagem guardada nesse meio-tempo não fica esperando a próxima: a vaga, ao soltar, acorda a sessão,
/// e o terminal sobe com a mensagem na fila da vida nova (entregue ou esperando por ela).
#[tokio::test]
async fn text_stored_while_another_reopen_fails_wakes_the_session_again() {
    let fx = fixture();
    let key = "c8".repeat(16);
    asleep_terminal(&fx,&key);
    std::fs::write(fx.state.with_extension("keys"),"").unwrap();
    std::fs::write(fx.state.with_extension("hold"),"").unwrap();
    let registry = fx.registry().await;
    let (_python,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let switch = {let registry=registry.clone();tokio::spawn(async move {
        registry.reopen_claude_session("s1",mode_switch(true),None).await.map(|outcome|outcome.map(|_|()).map_err(|f|(f.error.code,f.stopped)))
    })};
    until("a troca segura a vaga na subida do terminal",||{let held=fx.state.with_extension("held");async move {held.exists()}}).await;
    assert_eq!(registry.waking_key("s1"),Some(key.clone()),"a troca reservou a vaga");
    let stored = (200,json!({"ok":true,"delivered":false,"steered":false,"native":false}));
    assert_eq!(post(server,"input",json!({"text":"oi"})).await,stored,"guardada enquanto a troca tem a vaga");
    // O terminal da troca não nasce: ela falha e a sessão volta a dormir.
    std::fs::write(fx.state.with_extension("nospawn-once"),"").unwrap();
    std::fs::remove_file(fx.state.with_extension("hold")).unwrap();
    let failed = switch.await.unwrap().expect("é sessão Claude daqui");
    assert_eq!(failed.map_err(|(_,stopped)|stopped),Err(true),"a troca falhou depois de encerrar");
    until("a vaga soltou e acordou de novo",||{let registry=registry.clone();async move {
        registry.waking_key("s1").is_none() && registry.terminal_view("s1").await.is_some()}}).await;
    assert_eq!(fx.spawns(),2,"o terminal da troca, que falhou, e o do acordar");
    assert!(!fx.sidecar_path("s1").exists(),"acordada");
    let generation = generation(&fx,&key);
    let state:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
    let row = state["rows"].as_array().unwrap().iter().find(|r|r["text"]=="oi").cloned().unwrap_or(Value::Null);
    assert_eq!((row["pre_transcript"].as_bool(),row["desistiu"].as_bool()),(Some(true),None),"na fila que a vida nova assume: {state}");
    registry.close(&key,generation).await.unwrap();
    fx.finish();
}

/// Ler o modo de permissão da adormecida (o app pergunta ao passar o mouse na aba) responde pelo spec e não
/// a acorda: a marca fica e nenhum terminal nasce.
#[tokio::test]
async fn reading_the_permission_mode_does_not_wake_the_asleep_session() {
    let fx = fixture();
    asleep_terminal(&fx,&"c7".repeat(16));
    let registry = fx.registry().await;
    let (_python,server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let response = crate::fake::client().get(format!("http://{server}/api/sessions/s1/permission-modes"))
        .header("authorization", format!("Bearer {}", crate::fake::OWNER)).send().await.unwrap();
    let status = response.status().as_u16();
    let body:Value = serde_json::from_str(&response.text().await.unwrap()).unwrap_or(Value::Null);
    assert_eq!((status,body["current"].as_str()),(200,Some("acceptEdits")),"{body}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(registry.waking_key("s1").is_none(),"nada acorda");
    assert_eq!(fx.spawns(),0,"nenhum terminal nasce");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!(meta["asleep"]["wake_surface"],"terminal","segue adormecida");
}

/// Quem escreveu desiste logo depois de pedir: o acordar corre numa tarefa própria e o terminal sobe assim mesmo.
#[tokio::test]
async fn wake_survives_dropped_request() {
    let fx = fixture();
    let key = "c2".repeat(16);
    asleep_terminal(&fx,&key);
    std::fs::write(fx.state.with_extension("hold"),"").unwrap();
    let registry = fx.registry().await;
    let (asked,answer) = tokio::sync::oneshot::channel();
    let caller = {let registry=registry.clone();tokio::spawn(async move {
        let _ = asked.send(registry.adopt_now("s1").await.map(|opened|opened.map_err(|e|e.code)));
        std::future::pending::<()>().await;
    })};
    assert_eq!(answer.await.unwrap(),Some(Err(asleep_waking())),"a escrita volta na hora");
    until("o acordar chegou à subida do terminal",||{let held=fx.state.with_extension("held");async move {held.exists()}}).await;
    caller.abort();
    std::fs::remove_file(fx.state.with_extension("hold")).unwrap();
    until("acordou sem ninguém esperando",||{let registry=registry.clone();async move {registry.waking_key("s1").is_none()}}).await;
    assert!(registry.terminal_view("s1").await.is_some(),"o terminal subiu");
    assert!(!fx.sidecar_path("s1").exists(),"o sidecar saiu dentro do acordar");
    assert_eq!(fx.spawns(),1);
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// O Rust que sobe com a adormecida e uma mensagem esperando a acorda com terminal; sem terminal ela não sobe.
#[tokio::test]
async fn register_wakes_asleep_with_pending_queue_in_terminal() {
    let fx = fixture();
    let key = "c3".repeat(16);
    asleep_terminal(&fx,&key);
    let registry = fx.registry().await;
    registry.queue_asleep("s1",&key,"oi",None).await.map_err(|e|e.code).unwrap();
    registry.clone().register_claude_headless().await;
    until("acordou na subida",||{let registry=registry.clone();async move {
        registry.waking_key("s1").is_none() && registry.terminal_view("s1").await.is_some()}}).await;
    assert_eq!(fx.spawns(),1,"um terminal");
    assert!(command(&fx.args()).contains(&format!("claude --resume {SID}")),"a mesma conversa, com terminal");
    assert!(!fx.sidecar_path("s1").exists());
    registry.close(&key,2).await.unwrap();
    fx.finish();
}

/// `/conta` na adormecida reabre com terminal na conta nova, levando a conversa; a marca sai com o sidecar.
#[tokio::test]
async fn account_switch_on_asleep_reopens_with_terminal() {
    let fx = fixture();
    let b = account_b(&fx);
    logged_in_default(&fx);
    let key = "c4".repeat(16);
    asleep_terminal(&fx,&key);
    let registry = fx.registry().await;
    let server = serve_with_accounts(&fx,registry.clone()).await;
    let (status,body) = post(server,"conta",json!({"config_dir":b})).await;
    assert_eq!((status,&body),(200,&json!({"ok":true,"config_dir":b})),"{body}");
    let args = fx.args();
    assert!(args.windows(2).any(|w|w[0]=="-e" && w[1]==format!("CLAUDE_CONFIG_DIR={}",b.display())),"com terminal, na conta B: {args:?}");
    assert!(command(&args).contains(&format!("--resume {SID}")),"{args:?}");
    assert!(!fx.sidecar_path("s1").exists(),"a marca saiu com o sidecar");
    let spec:Value = serde_json::from_slice(&std::fs::read(fx.home.join(format!(".hangar/session-specs/{key}.json"))).unwrap()).unwrap();
    assert_eq!((spec["surface"].as_str(),spec["account"]["config_dir"].as_str()),(Some("terminal"),b.to_str()));
    let (found,_) = registry.terminal_view("s1").await.expect("com terminal");
    registry.close(&found,2).await.unwrap();
    fx.finish();
}

/// A transferência para o Codex é recusada na adormecida sem chamar o Python.
#[tokio::test]
async fn transfer_on_asleep_is_refused() {
    let fx = fixture();
    asleep_terminal(&fx,&"c5".repeat(16));
    let (_,server) = crate::runtime_codex_watch::serve_owner(fx.registry().await).await;
    let (status,body) = post(server,"conta",json!({"credential_id":"codex:x"})).await;
    assert_eq!((status,body["detail"]["code"].as_str()),(409,Some("erro_sessao_adormecida")),"{body}");
    assert!(fx.sidecar_path("s1").exists(),"segue adormecida");
}

#[path = "conversation_transfer.rs"]
mod conversation_transfer;

/// Mudança de máquina parada: nem a subida nem uma mensagem sobem o Claude sem terminal aqui; o texto
/// entra na fila dele, que vai no pacote ou no repasse do fechamento, e o resto recusa com 409.
#[tokio::test]
async fn a_session_moving_to_another_machine_is_never_raised_here() {
    use hangar_server::session_open::{AgentProvider as P, Surface as Sf};
    use hangar_server::machine_move::outgoing::{Origin, Outgoing, save};
    let fx = fixture();
    let key = "e7".repeat(16);
    fx.transcript();
    fx.put_sidecar(json!({"name":"s1","provider":"claude","headless":true,"key":key,"cwd":fx.cwd,"session_id":SID,"permission_mode":"acceptEdits","cano":null}));
    let registry = fx.registry().await;
    registry.queue_asleep("s1",&key,"antes",None).await.map_err(|e|e.code).unwrap();
    let origin = Origin { provider:P::Claude,surface:Sf::Headless,key:key.clone(),cwd:fx.cwd.to_string_lossy().into_owned(),
        git_cwd:fx.cwd.to_string_lossy().into_owned(),repo:None,managed_worktree:false };
    let mut parked = Outgoing::new("m1","s1","casa",origin,"/b",1.0);
    parked.record.phase = hangar_machine_move::record::OutgoingPhase::Parked;
    save(&fx.home,&parked).unwrap();
    registry.clone().register_claude_headless().await;
    assert!(registry.handle(&key,1).await.is_err(),"a subida não sobe a sessão com fila");
    assert_eq!(registry.open_claude_headless("s1",true).await.map(|r|r.map_err(|e|e.code)),Some(Err(hangar_server::machine_move::guard::BUSY.to_owned())));
    let (_, server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let (status, body) = post(server,"input",json!({"text":"depois"})).await;
    assert_eq!(status,200,"o texto fica na fila: {body}");
    assert_eq!(post(server,"interrupt",json!({})).await.0,409);
    assert!(registry.handle(&key,1).await.is_err(),"a mensagem não sobe a sessão");
    let state:Value = serde_json::to_value(hangar_server::runtime::queue::load_state(&fx.queue.join(format!("runtime/{key}.json"))).unwrap().unwrap()).unwrap();
    let texts:Vec<&str> = state["rows"].as_array().unwrap().iter().filter_map(|r|r["text"].as_str()).collect();
    assert_eq!(texts,vec!["antes","depois"],"{state}");
    fx.finish();
}

/// Depois de a sessão ir para outra máquina, escrever aqui no nome dela não cria fila nova que ninguém
/// leva: a recusa diz para onde ela foi, enquanto o registro existir.
#[tokio::test]
async fn writing_to_a_session_that_moved_says_where_it_went() {
    use hangar_server::session_open::{AgentProvider as P, Surface as Sf};
    use hangar_server::machine_move::outgoing::{Origin, Outgoing, save};
    let fx = fixture();
    let origin = Origin { provider:P::Claude,surface:Sf::Terminal,key:"f1".repeat(16),cwd:fx.cwd.to_string_lossy().into_owned(),
        git_cwd:fx.cwd.to_string_lossy().into_owned(),repo:None,managed_worktree:false };
    let mut moved = Outgoing::new("m1","s1","casa",origin,"/b",1.0);
    moved.record.phase = hangar_machine_move::record::OutgoingPhase::Complete;
    moved.record.phase_at = 4_000_000_000.0;
    save(&fx.home,&moved).unwrap();
    let registry = fx.registry().await;
    let (_, server) = crate::runtime_codex_watch::serve_owner(registry.clone()).await;
    let (status, body) = post(server,"input",json!({"text":"tarde"})).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (409, Some("session_moved")), "{body}");
    assert_eq!(body["detail"]["params"]["target"], "casa::s1");
    assert!(!fx.queue.join("runtime").exists(), "nenhuma fila nova");
    fx.finish();
}


/// A pasta da casa inteira: as linhas `sessao.acordada` que o diário gravou.
fn wake_lines(dir:&std::path::Path) -> Vec<Value> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() { found.extend(wake_lines(&path)); continue; }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        found.extend(text.lines().filter_map(|line|serde_json::from_str::<Value>(line).ok()).filter(|line|line["evento"]=="sessao.acordada"));
    }
    found
}

/// Login apagado pelo CLI no disco: o acordar não abre terminal, a sessão segue adormecida e a conta vai ao vigia
/// de login, que troca para a conta logada de mais folga ou avisa.
#[tokio::test]
async fn a_wake_with_the_login_over_opens_nothing_and_goes_to_the_login_watch() {
    let fx = fixture();
    let key = "d1".repeat(16);
    asleep_terminal(&fx,&key);
    std::fs::write(fx.home.join(".claude/.credentials.json"),
        json!({"claudeAiOauth":{"accessToken":"","refreshToken":"","expiresAt":0}}).to_string()).unwrap();
    let registry = fx.registry().await;
    let (sink,mut refusals) = tokio::sync::mpsc::unbounded_channel();
    registry.set_auth_sink(sink);
    registry.wake("s1",&key);
    let hit = tokio::time::timeout(Duration::from_secs(30),refusals.recv()).await.expect("a recusa chega ao vigia").unwrap();
    assert_eq!((hit.name.as_str(),hit.code.as_str()),("s1","wake_login_needed"));
    assert!(hit.account.as_deref().is_some_and(|dir|dir.ends_with(".claude")),"a conta da sessão: {:?}",hit.account);
    until("o acordar terminou",||{let registry=registry.clone();async move {registry.waking_key("s1").is_none()}}).await;
    assert_eq!(fx.spawns(),0,"nenhum terminal");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!(meta["asleep"]["wake_surface"],"terminal","segue adormecida: {meta}");
}

const CODE_MODE:&str = "This session was started in Code Mode (experimental), which isn't available because Claude Code couldn't read your organization's settings or policy (starting Claude Code again may help), so it can't be resumed.";

/// A sessão `s1` adormecida com um `claude` que sai sozinho deixando `screen` na tela.
async fn waking_into(key:&str,screen:&str) -> (Fixture,Arc<RuntimeRegistry>,tokio::sync::mpsc::UnboundedReceiver<hangar_server::runtime::gateway::AuthHit>) {
    let fx = fixture();
    asleep_terminal(&fx,key);
    std::fs::write(fx.state.with_extension("dies"),"").unwrap();
    std::fs::write(fx.state.with_extension("next-screen"),format!("\n{screen}\n\nPane is dead (status 1, Mon Dec  7 08:00:00 2026)\n")).unwrap();
    let registry = fx.registry().await;
    let (sink,refusals) = tokio::sync::mpsc::unbounded_channel();
    registry.set_auth_sink(sink);
    registry.wake("s1",key);
    (fx,registry,refusals)
}

/// A tela de política ilegível com o login bom no disco pode ser a rede: a tentativa desiste na hora, a linha vai
/// ao diário, e a conta não vai ao vigia de login.
#[tokio::test]
async fn a_policy_screen_with_a_good_login_is_not_a_login_refusal() {
    let (fx,registry,mut refusals) = waking_into(&"d3".repeat(16),CODE_MODE).await;
    until("o acordar terminou",||{let registry=registry.clone();async move {registry.waking_key("s1").is_none()}}).await;
    until("o diário gravou o acordar",||{let home=fx.home.clone();async move {!wake_lines(&home).is_empty()}}).await;
    let line = wake_lines(&fx.home).pop().unwrap();
    assert_eq!((line["codigo"].as_str(),line["screen"].as_str()),(Some("relaunch_exited"),Some(CODE_MODE)),"{line}");
    assert!(refusals.try_recv().is_err(),"nada vai ao vigia de login");
}

/// O Claude que sai sozinho logo ao acordar: a tentativa desiste na hora (não espera os 5 min), a mensagem de login
/// da tela vai ao diário mesmo com outra linha depois dela, o terminal fecha, a sessão volta a dormir e a recusa vai
/// ao vigia de login.
#[tokio::test]
async fn a_claude_that_exits_on_wake_gives_up_at_once_and_keeps_what_the_screen_said() {
    let key = "d2".repeat(16);
    let (fx,registry,mut refusals) = waking_into(&key,"Not logged in · Run /login\nResume this session with: claude --resume x").await;
    let hit = tokio::time::timeout(Duration::from_secs(30),refusals.recv()).await.expect("desiste na hora e vai ao vigia").unwrap();
    assert_eq!((hit.name.as_str(),hit.code.as_str()),("s1","relaunch_login_refused"));
    until("o acordar terminou",||{let registry=registry.clone();async move {registry.waking_key("s1").is_none()}}).await;
    assert_eq!(fx.spawns(),1);
    assert!(std::fs::read_to_string(fx.state.with_extension("options")).unwrap_or_default().contains("remain-on-exit on"),"a tela sobrevive ao processo");
    assert!(!fx.state.exists(),"o terminal da tentativa fechou");
    let meta:Value = serde_json::from_slice(&std::fs::read(fx.sidecar_path("s1")).unwrap()).unwrap();
    assert_eq!(meta["asleep"]["wake_surface"],"terminal","volta a dormir: {meta}");
    until("o diário gravou o acordar",||{let home=fx.home.clone();async move {!wake_lines(&home).is_empty()}}).await;
    let line = wake_lines(&fx.home).pop().unwrap();
    assert_eq!((line["nivel"].as_str(),line["codigo"].as_str()),(Some("erro"),Some("relaunch_login_refused")),"{line}");
    assert_eq!(line["screen"].as_str(),Some("Not logged in · Run /login"),"{line}");
}
