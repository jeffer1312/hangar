//! Reabertura conserva a receita do processo vivo, não os padrões atuais da conta.
use crate::list::procs::{ProcessRecipe,ProcessView};
use super::protocol::RuntimeError;
use std::{ffi::{OsStr,OsString},io,path::{Path,PathBuf},time::Duration};

pub const RELAUNCH_FLAG:&str="--session-relaunch";
/// Comando montado, sem fingir identidade de um processo que ainda não nasceu.
#[derive(Clone)]
pub struct LaunchRecipe {pub executable:PathBuf,pub cwd:PathBuf,pub argv:Vec<OsString>,pub environ:Vec<OsString>}
impl From<&ProcessRecipe> for LaunchRecipe {
    fn from(recipe:&ProcessRecipe)->Self {Self {executable:recipe.executable.clone(),cwd:recipe.cwd.clone(),argv:recipe.argv.clone(),environ:recipe.environ.clone()}}
}

fn failure(code:&str)->RuntimeError {RuntimeError::new(code,"não há prova suficiente para reabrir a sessão")}
fn variable<'a>(recipe:&'a ProcessRecipe,key:&str)->Option<&'a OsStr> {
    let prefix=format!("{key}=");
    recipe.environ.iter().find_map(|entry| {
        let raw=entry.as_encoded_bytes();
        let head=raw.get(..prefix.len())?;
        // No Windows o nome da variável não tem caixa (o Python a repassa em maiúsculas).
        let same=if cfg!(windows) {head.eq_ignore_ascii_case(prefix.as_bytes())} else {head==prefix.as_bytes()};
        if !same {return None;}
        let value=&raw[prefix.len()..];
        // SAFETY: `=` ASCII delimita uma fronteira do encoding de OsStr.
        Some(unsafe {OsStr::from_encoded_bytes_unchecked(value)})
    })
}
pub(crate) fn flag(argv:&[OsString],name:&str)->Result<Option<(usize,usize,OsString)>,RuntimeError> {
    let mut found=None;
    for (i,arg) in argv.iter().enumerate().skip(1) {
        if arg=="--" { break; }
        let value=if arg==name {
            Some((i,2,argv.get(i+1).filter(|v|!v.is_empty()).ok_or_else(||failure("relaunch_flag"))?.clone()))
        } else {
            arg.to_str().and_then(|s|s.strip_prefix(&format!("{name}="))).map(|v|(i,1,OsString::from(v)))
        };
        if let Some(value)=value {
            if found.replace(value).is_some() {return Err(failure("relaunch_duplicate_flag"));}
        }
    }
    Ok(found)
}

/// A receita original permanece para reconferir identidade; cópias privadas são só do próximo lançamento.
pub struct Recipe {
    chain:Vec<ProcessRecipe>,
    agent:ProcessRecipe,
    envelope:Option<ProcessRecipe>,
    settings:Vec<(usize,tempfile::NamedTempFile)>,
    owner:std::sync::Mutex<Option<(i64,f64)>>,
}
impl Drop for Recipe {
    fn drop(&mut self) {
        let owner=self.owner.lock().ok().and_then(|owner|*owner);
        let still_used=owner.is_some_and(|(pid,birth)|match crate::list::procs::SystemProcs::default().recipe(pid) {
            Ok(current)=>crate::terminal_facts::same_birth(current.birth,birth),
            Err(error)=>error.kind()!=io::ErrorKind::NotFound,
        });
        if still_used && !self.settings.is_empty() {
            let mut paths=Vec::new();
            for (_,file) in self.settings.drain(..) {
                match file.keep() {Ok((file,path))=>{drop(file);paths.push(path);},Err(_)=>tracing::warn!(code="relaunch_settings_retention","não conservei um arquivo privado ainda usado pelo processo")}
            }
            if let (Some((pid,birth)),Ok(runtime))=(owner,tokio::runtime::Handle::try_current()) {
                runtime.spawn(async move {
                    let procs=crate::list::procs::SystemProcs::default();
                    loop {
                        match super::process::process_absent(&procs,pid,birth) {
                            Ok(true)=>break,
                            Ok(false)=>{},
                            Err(error)=>if hangar_core::warn_limit::allow(None,&error.code) {tracing::warn!(code=%error.code,"não consegui conferir a saída do dono dos settings privados");},
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    for path in paths {if let Err(error)=std::fs::remove_file(path) && error.kind()!=io::ErrorKind::NotFound {tracing::warn!(code="relaunch_settings_cleanup",kind=?error.kind(),"arquivo privado próprio não foi removido");}}
                });
            } else {tracing::warn!(code="relaunch_settings_process_alive","settings privados conservados sem vigia porque o runtime terminou");}
        }
    }
}
impl Recipe {
    pub fn root_identity(&self)->Result<(i64,f64),RuntimeError> {self.chain.first().map(|process|(process.pid,process.birth)).ok_or_else(||failure("relaunch_process_binding"))}
    pub fn agent_identity(&self)->(i64,f64) {(self.agent.pid,self.agent.birth)}
    pub fn pin_settings(&self,pid:i64,birth:f64)->Result<(),RuntimeError> {
        *self.owner.lock().map_err(|_|failure("relaunch_settings_owner"))?=Some((pid,birth));Ok(())
    }
    pub fn argument_conversation(process:&ProcessRecipe)->Result<String,RuntimeError> {
        let sid=flag(&process.argv,"--session-id")?;let resume=flag(&process.argv,"--resume")?;
        if sid.is_some() && resume.is_some() {return Err(failure("relaunch_conversation"));}
        sid.or(resume).and_then(|(_,_,sid)|sid.into_string().ok()).filter(|sid|!sid.is_empty()).ok_or_else(||failure("relaunch_conversation"))
    }
    pub fn capture(procs:&dyn ProcessView,pane_pid:i64,agent_pid:i64,birth:f64,conversation:&str,read_only:bool)->Result<Self,RuntimeError> {
        let children=procs.children(Duration::ZERO).map_err(|_|failure("relaunch_process_read"))?;
        Self::capture_with_children(&children,procs,pane_pid,agent_pid,birth,conversation,read_only)
    }

    pub(super) fn capture_with_children(children:&crate::list::procs::ChildrenMap,procs:&dyn ProcessView,pane_pid:i64,agent_pid:i64,birth:f64,conversation:&str,read_only:bool)->Result<Self,RuntimeError> {
        let mut paths=vec![vec![pane_pid]];
        let mut chain=None;
        while let Some(path)=paths.pop() {
            if path.len()>64 {return Err(failure("relaunch_process_tree"));}
            let last=*path.last().unwrap();
            if last==agent_pid {chain=Some(path);break;}
            for child in children.get(&last).into_iter().flatten() {
                if path.contains(child) {return Err(failure("relaunch_process_tree"));}
                let mut next=path.clone();next.push(*child);paths.push(next);
            }
        }
        let chain=chain.ok_or_else(||failure("relaunch_process_binding"))?;
        let mut snapshots=Vec::new();
        for pid in chain {
            snapshots.push(procs.recipe(pid).map_err(|_|failure("relaunch_process_read"))?);
        }
        Self::from_chain(snapshots,birth,conversation,read_only)
    }

    /// Captura direta quando o cano já informou o pid do filho (`CanoSnapshot::pid`):
    /// lê só o cano e o filho (`recipe_with_parent`), sem varrer a tabela inteira de processos.
    /// Devolve `None` se o filho ainda não for o `claude` (ex.: `hangar-engine` antes do exec,
    /// wrapper intermediário, leitor sem `ppid` ou corrida na leitura), deixando o chamador cair na varredura da árvore.
    pub(super) fn capture_direct(procs:&dyn ProcessView,root_pid:i64,agent_pid:i64,read_only:bool)->Option<(Self,String)> {
        if agent_pid<=0 || agent_pid==root_pid {return None;}
        let (agent,ppid)=procs.recipe_with_parent(agent_pid).ok()?;
        if ppid!=Some(root_pid) || agent.argv.is_empty() || agent.environ.is_empty() || !is_claude_process(&agent) {return None;}
        let argv_sid=Self::argument_conversation(&agent).ok()?;
        let birth=agent.birth;
        let root=procs.recipe(root_pid).ok()?;
        let recipe=Self::from_chain(vec![root,agent],birth,&argv_sid,read_only).ok()?;
        Some((recipe,argv_sid))
    }

    fn from_chain(snapshots:Vec<ProcessRecipe>,birth:f64,conversation:&str,read_only:bool)->Result<Self,RuntimeError> {
        let agent=snapshots.last().cloned().ok_or_else(||failure("relaunch_process_binding"))?;
        if !crate::terminal_facts::same_birth(agent.birth,birth) || agent.argv.is_empty() || agent.environ.is_empty() {return Err(failure("relaunch_process_binding"));}
        if !is_claude_process(&agent) {return Err(failure("relaunch_not_claude"));}
        let sid=flag(&agent.argv,"--session-id")?;
        let resume=flag(&agent.argv,"--resume")?;
        if sid.is_some() && resume.is_some() || sid.as_ref().or(resume.as_ref()).is_none_or(|(_,_,sid)|sid!=conversation) {return Err(failure("relaunch_conversation"));}
        let protected=read_only || variable(&agent,"HANGAR_ORQ_READ_ONLY")==Some(OsStr::new("1"));
        let envelope=snapshots.iter().rev().skip(1).find(|p|p.executable.file_stem()==Some(OsStr::new("bwrap"))).cloned();
        if protected {
            let bwrap=envelope.as_ref().ok_or_else(||failure("relaunch_read_only"))?;
            let cut=bwrap.argv.iter().position(|a|a=="--").ok_or_else(||failure("relaunch_read_only"))?;
            let prefix=&bwrap.argv[..cut];
            if !prefix.windows(3).any(|w|w==["--bind","/","/"].map(OsString::from))
                || !prefix.windows(3).any(|w|w==["--dev-bind","/dev","/dev"].map(OsString::from))
                || !prefix.windows(3).any(|w|w==["--setenv","HANGAR_ORQ_READ_ONLY","1"].map(OsString::from))
                || !prefix.windows(3).any(|w|w[0]=="--ro-bind" && Path::new(&w[1])==agent.cwd && w[1]==w[2]) {
                return Err(failure("relaunch_read_only"));
            }
        } else if envelope.as_ref().is_some_and(|bwrap|!hangar_bench_isolation::is_bwrap_envelope(&bwrap.argv)) {return Err(failure("relaunch_read_only"));}
        Ok(Self {chain:snapshots,agent,envelope,settings:vec![],owner:std::sync::Mutex::new(None)})
    }
    fn settings_path(&self,value:&OsStr,windows:bool)->Result<PathBuf,RuntimeError> {
        let raw=value.as_encoded_bytes();
        if windows {
            let drive=raw.get(1)==Some(&b':') && raw.first().is_some_and(|b|b.is_ascii_alphabetic());
            let separator=|byte:Option<&u8>|byte.is_some_and(|b|matches!(*b,b'\\'|b'/'));
            if drive && !separator(raw.get(2)) || separator(raw.first()) && !separator(raw.get(1)) {return Err(failure("relaunch_settings_drive_relative"));}
            if drive || raw.starts_with(b"\\\\") {return Ok(PathBuf::from(value));}
        }
        let path=self.agent.cwd.join(value);
        // O /tmp do envelope da bancada é outro: o arquivo que o hangar-engine gravou lá só aparece pela raiz do processo.
        if self.envelope.as_ref().is_some_and(|bwrap|hangar_bench_isolation::is_bwrap_envelope(&bwrap.argv)) {
            return Ok(Path::new("/proc").join(self.agent.pid.to_string()).join("root").join(path.strip_prefix("/").unwrap_or(&path)));
        }
        Ok(path)
    }
    /// Copia antes do kill do pai do hangar-engine; o original nunca é removido por este código.
    pub fn preserve_settings(&mut self,dir:&Path)->Result<(),RuntimeError> {
        if let Some((at,width,value))=flag(&self.agent.argv,"--settings")? {
            if value.to_str().is_some_and(|s|s.trim_start().starts_with('{')) {return Ok(());}
            let path=self.settings_path(&value,cfg!(windows))?;
            let bytes=std::fs::read(path).map_err(|_|failure("relaunch_settings_read"))?;
            let mut copy=tempfile::Builder::new().prefix("claude-settings-").suffix(".json").tempfile_in(dir).map_err(|_|failure("relaunch_settings_copy"))?;
            #[cfg(windows)] restrict_file(copy.path()).map_err(|_|failure("relaunch_settings_private"))?;
            use std::io::Write;
            copy.write_all(&bytes).and_then(|_|copy.as_file().sync_all()).map_err(|_|failure("relaunch_settings_copy"))?;
            self.settings.push((at+usize::from(width==2),copy));
        }
        Ok(())
    }
    pub fn verify(&self,procs:&dyn ProcessView)->Result<(),RuntimeError> {
        for (at,copy) in &self.settings {
            let value=&self.agent.argv[*at];
            let value=if let Some(raw)=value.to_str().and_then(|s|s.strip_prefix("--settings=")) {OsStr::new(raw)} else {value.as_os_str()};
            let path=self.settings_path(value,cfg!(windows))?;
            if std::fs::read(path).map_err(|_|failure("relaunch_settings_read"))?!=std::fs::read(copy.path()).map_err(|_|failure("relaunch_settings_copy"))? {return Err(failure("relaunch_settings_changed"));}
        }
        for expected in &self.chain {
            let actual=procs.recipe(expected.pid).map_err(|_|failure("relaunch_process_read"))?;
            if !actual.same_process(expected) {return Err(failure("relaunch_process_changed"));}
        }
        Ok(())
    }
    pub fn config_dir(&self)->Result<PathBuf,RuntimeError> {
        if let Some(path)=variable(&self.agent,"CLAUDE_CONFIG_DIR").filter(|p|!p.is_empty()) {return Ok(PathBuf::from(path));}
        let home=variable(&self.agent,if cfg!(windows) {"USERPROFILE"} else {"HOME"}).filter(|p|!p.is_empty()).ok_or_else(||failure("relaunch_config_missing"))?;
        Ok(PathBuf::from(home).join(".claude"))
    }
    pub fn bypass_enabled(&self)->Result<bool,RuntimeError> {
        Ok(self.agent.argv.iter().any(|a|a=="--allow-dangerously-skip-permissions" || a=="--dangerously-skip-permissions")
            || flag(&self.agent.argv,"--permission-mode")?.is_some_and(|(_,_,v)|v=="bypassPermissions"))
    }
    pub fn policy_preflight(&self,config:&Path)->Result<(),RuntimeError> {
        let mut paths=vec![config.join("settings.json"),self.agent.cwd.join(".claude/settings.json"),self.agent.cwd.join(".claude/settings.local.json")];
        #[cfg(target_os="linux")] paths.push(PathBuf::from("/etc/claude-code/managed-settings.json"));
        #[cfg(target_os="macos")] paths.push(PathBuf::from("/Library/Application Support/ClaudeCode/managed-settings.json"));
        #[cfg(windows)] {
            let program_files=variable(&self.agent,"ProgramFiles").ok_or_else(||failure("relaunch_policy_source"))?;
            paths.push(PathBuf::from(program_files).join("ClaudeCode/managed-settings.json"));
        }
        for path in paths {
            let bytes=match std::fs::read(&path) {Ok(bytes)=>bytes,Err(error) if error.kind()==io::ErrorKind::NotFound=>continue,Err(_)=>return Err(failure("relaunch_policy_read"))};
            let value:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|failure("relaunch_policy_read"))?;
            if value["permissions"]["disableBypassPermissionsMode"]=="disable" {return Err(failure("relaunch_policy_forbids_bypass"));}
        }
        if let Some((_,_,settings))=flag(&self.agent.argv,"--settings")? {
            let bytes=if settings.to_str().is_some_and(|s|s.trim_start().starts_with('{')) {settings.to_str().unwrap().as_bytes().to_vec()}
                else {std::fs::read(self.settings_path(&settings,cfg!(windows))?).map_err(|_|failure("relaunch_policy_read"))?};
            let value:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|failure("relaunch_policy_read"))?;
            if value["permissions"]["disableBypassPermissionsMode"]=="disable" {return Err(failure("relaunch_policy_forbids_bypass"));}
        }
        Ok(())
    }
    pub fn apply_choices(&self,launch:&mut ProcessRecipe,model:Option<&str>,effort:Option<&str>)->Result<(),RuntimeError> {
        let start=if self.envelope.is_some() {launch.argv.iter().position(|a|a=="--").ok_or_else(||failure("relaunch_read_only"))?+1} else {0};
        for (name,value) in [("--model",model),("--effort",effort)] {
            let Some(value)=value.filter(|v|!v.is_empty()) else {continue};
            if value.as_bytes().contains(&0) || name=="--effort" && !["low","medium","high","xhigh","max"].contains(&value) {return Err(failure("relaunch_choice_unsupported"));}
            let found=flag(&launch.argv[start..],name)?;
            if let Some((at,width,_))=found {launch.argv.splice(start+at..start+at+width,[OsString::from(name),OsString::from(value)]);}
            else {
                let end=launch.argv[start..].iter().position(|a|a=="--").map_or(launch.argv.len(),|at|start+at);
                launch.argv.splice(end..end,[OsString::from(name),OsString::from(value)]);
            }
        }
        Ok(())
    }
    /// Tira o `--effort` da receita: a sessão voltou ao padrão do Claude.
    pub fn clear_effort(&self,launch:&mut ProcessRecipe)->Result<(),RuntimeError> {
        let start=if self.envelope.is_some() {launch.argv.iter().position(|a|a=="--").ok_or_else(||failure("relaunch_read_only"))?+1} else {0};
        if let Some((at,width,_))=flag(&launch.argv[start..],"--effort")? {launch.argv.drain(start+at..start+at+width);}
        Ok(())
    }
    pub fn launch(&self,conversation:&str,mode:&str,memory_beta:bool)->Result<ProcessRecipe,RuntimeError> {
        let mut recipe=self.agent.clone();
        for (at,copy) in &self.settings {
            if recipe.argv[*at].to_str().is_some_and(|s|s.starts_with("--settings=")) {
                let mut value=OsString::from("--settings=");value.push(copy.path());recipe.argv[*at]=value;
            } else {recipe.argv[*at]=copy.path().as_os_str().to_owned();}
        }
        let mut replace=Vec::new();
        for name in ["--session-id","--resume","--permission-mode"] {
            if let Some((at,width,_))=flag(&recipe.argv,name)? {replace.push((at,width,name));}
        }
        replace.sort_by_key(|(at,_,_)|std::cmp::Reverse(*at));
        let mut resumed=false;let mut mode_set=false;
        for (at,width,name) in replace {
            let values=if name=="--permission-mode" {mode_set=true;vec![OsString::from(name),OsString::from(mode)]}
                else {resumed=true;vec![OsString::from("--resume"),OsString::from(conversation)]};
            recipe.argv.splice(at..at+width,values);
        }
        let cut=recipe.argv.iter().position(|a|a=="--").unwrap_or(recipe.argv.len());
        let mut extra=Vec::new();
        if !resumed {extra.extend([OsString::from("--resume"),conversation.into()]);}
        if !mode_set {extra.extend([OsString::from("--permission-mode"),mode.into()]);}
        if mode=="bypassPermissions" && !recipe.argv.iter().take(cut).any(|a|a=="--allow-dangerously-skip-permissions") {
            extra.push("--allow-dangerously-skip-permissions".into());
        }
        recipe.argv.splice(cut..cut,extra);
        if mode!="bypassPermissions" {
            recipe.argv.retain(|arg|arg!="--dangerously-skip-permissions");
            if self.agent.argv.iter().any(|arg|arg=="--dangerously-skip-permissions") && !recipe.argv.iter().any(|arg|arg=="--allow-dangerously-skip-permissions") {
                recipe.argv.push("--allow-dangerously-skip-permissions".into());
            }
        }
        if let Some(envelope)=&self.envelope {
            let cut=envelope.argv.iter().position(|a|a=="--").ok_or_else(||failure("relaunch_read_only"))?;
            let mut argv=envelope.argv[..=cut].to_vec();
            argv.push(recipe.executable.as_os_str().to_owned());argv.extend(recipe.argv.into_iter().skip(1));
            recipe.executable=envelope.executable.clone();recipe.argv=argv;
        }
        // O processo aberto antes da variável também perde a tela de outra conta ao ser relançado.
        let dialog=format!("{}=",hangar_terminal_launch::ACCOUNT_DIALOG_ENV);
        if !recipe.environ.iter().any(|entry|entry.as_encoded_bytes().starts_with(dialog.as_bytes())) {recipe.environ.push(format!("{dialog}1").into());}
        use hangar_terminal_launch::{AUTO_MEMORY_ENV, MEMORY_BETA_ENV, PREVIOUS_AUTO_MEMORY_ENV};
        let pairs = hangar_terminal_launch::memory_pairs(memory_beta, |name| variable(&self.agent, name).and_then(OsStr::to_str));
        recipe.environ.retain(|entry| {
            let key = entry.as_encoded_bytes().split(|b| *b == b'=').next().unwrap_or_default();
            ![AUTO_MEMORY_ENV, MEMORY_BETA_ENV, PREVIOUS_AUTO_MEMORY_ENV].iter().any(|name| {
                if cfg!(windows) { key.eq_ignore_ascii_case(name.as_bytes()) } else { key == name.as_bytes() }
            })
        });
        recipe.environ.extend(pairs.into_iter().map(|(name, value)| OsString::from(format!("{name}={value}"))));
        Ok(recipe)
    }
}

/// Reconhece o processo do Claude Code fora de uma lista rígida de caminhos: cobre binário `claude` ou
/// `claude-code`, wrapper/symlink (`argv[0]` ou `executable`), versão nativa (`.../claude/versions/<semver>`),
/// pacote Nix/Homebrew (`claude-code`) e execução via `node`/`bun`/`deno` com flags antes do script `cli.js`.
fn is_claude_process(agent: &ProcessRecipe) -> bool {
    let argv_strings: Vec<String> = agent.argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if crate::list::discover::is_aux(&argv_strings) { return false; }
    let argv0 = Path::new(&agent.argv[0]);
    if is_claude_path(argv0) || is_claude_path(&agent.executable) { return true; }
    let js_runtime = [argv0, agent.executable.as_path()].into_iter().any(|path| {
        path.file_stem().and_then(OsStr::to_str).is_some_and(|stem| {
            matches!(stem.to_ascii_lowercase().as_str(), "node" | "nodejs" | "bun" | "deno")
        })
    });
    if js_runtime {
        return agent.argv.iter().skip(1).take_while(|a| *a != "--").any(|arg| {
            arg.to_str().is_some_and(|s| {
                let norm = s.replace('\\', "/");
                norm.ends_with("/claude-code/cli.js")
                    || norm.ends_with("/claude-code/cli.mjs")
                    || norm.ends_with("/claude-code/cli.cjs")
                    || norm.ends_with("/claude-code/bin/claude.js")
                    || norm.contains("/@anthropic-ai/claude-code/")
            })
        });
    }
    false
}

fn is_claude_path(path: &Path) -> bool {
    let file_name = path.file_name().and_then(OsStr::to_str).unwrap_or("");
    let stem = path.file_stem().and_then(OsStr::to_str).unwrap_or("");
    let lower_stem = stem.to_ascii_lowercase();
    let lower_name = file_name.to_ascii_lowercase();
    if matches!(lower_stem.as_str(), "claude" | "claude-code" | ".claude-wrapped" | "claude-cli")
        || matches!(lower_name.as_str(), "claude.real" | "claude.exe" | "claude.cmd")
        || lower_stem.strip_prefix("claude-").is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
    {
        return true;
    }
    // Instalação nativa: `.../claude/versions/2.1.339` (incluindo prereleases como `2.1.339-beta.1` ou `.exe`).
    let native_version = path.parent().is_some_and(|p| {
        p.file_name() == Some(OsStr::new("versions"))
            && p.parent().and_then(Path::file_name).and_then(OsStr::to_str)
                .is_some_and(|name| name.eq_ignore_ascii_case("claude") || name.eq_ignore_ascii_case("claude-code"))
    }) && !file_name.is_empty()
        && file_name.as_bytes()[0].is_ascii_digit()
        && file_name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'));
    if native_version { return true; }
    // Binário instalado dentro de um diretório próprio do pacote `claude-code` (ex.: `/opt/claude-code/bin/...`,
    // Nix `/nix/store/<hash>-claude-code-<ver>/bin/...`), exceto executáveis de outros agentes/shells.
    let under_claude_pkg = path.parent().into_iter().flat_map(Path::ancestors).any(|dir| {
        dir.file_name().and_then(OsStr::to_str).is_some_and(|seg| {
            let lower = seg.to_ascii_lowercase();
            lower == "claude-code" || lower.contains("-claude-code-") || lower.ends_with("-claude-code")
        })
    });
    if under_claude_pkg && !matches!(lower_stem.as_str(), "bash" | "sh" | "zsh" | "fish" | "node" | "nodejs" | "bun" | "deno" | "python" | "python3" | "codex" | "pi" | "omp" | "kimi" | "agy") {
        return true;
    }
    false
}

#[cfg(unix)]
type Native=Vec<u8>;
#[cfg(windows)]
type Native=Vec<u16>;
#[cfg(unix)]
fn native(value:&OsStr)->Native {use std::os::unix::ffi::OsStrExt;value.as_bytes().to_vec()}
#[cfg(windows)]
fn native(value:&OsStr)->Native {use std::os::windows::ffi::OsStrExt;value.encode_wide().collect()}
#[cfg(unix)]
fn os(value:Native)->OsString {use std::os::unix::ffi::OsStringExt;OsString::from_vec(value)}
#[cfg(windows)]
fn os(value:Native)->OsString {use std::os::windows::ffi::OsStringExt;OsString::from_wide(&value)}

#[derive(serde::Serialize,serde::Deserialize)]
struct LaunchFrame {executable:Native,cwd:Native,argv:Vec<Native>,environ:Vec<Native>}
impl LaunchFrame {
    fn from_recipe(recipe:&LaunchRecipe)->Self {
        Self {executable:native(recipe.executable.as_os_str()),cwd:native(recipe.cwd.as_os_str()),
            argv:recipe.argv.iter().map(|a|native(a)).collect(),environ:recipe.environ.iter().map(|a|native(a)).collect()}
    }
    fn command(self)->io::Result<std::process::Command> {
        let executable=os(self.executable);let cwd=os(self.cwd);
        let argv:Vec<_>=self.argv.into_iter().map(os).collect();
        if executable.is_empty() || cwd.is_empty() || argv.is_empty()
            || executable.as_encoded_bytes().contains(&0) || cwd.as_encoded_bytes().contains(&0)
            || argv.iter().any(|arg|arg.as_encoded_bytes().contains(&0)) {return Err(io::ErrorKind::InvalidData.into());}
        let mut command=std::process::Command::new(executable);
        command.current_dir(cwd).env_clear().args(&argv[1..]);
        #[cfg(unix)] {use std::os::unix::process::CommandExt;command.arg0(&argv[0]);}
        for entry in self.environ {
            let entry=os(entry);let bytes=entry.as_encoded_bytes();
            if bytes.contains(&0) {return Err(io::ErrorKind::InvalidData.into());}
            let at=bytes.iter().enumerate().find(|(i,b)|*i>0 && **b==b'=').map(|(i,_)|i).ok_or(io::ErrorKind::InvalidData)?;
            // SAFETY: os() reconstrói encoding nativo, cortado só no `=` ASCII.
            let key=unsafe {OsStr::from_encoded_bytes_unchecked(&bytes[..at])};
            let value=unsafe {OsStr::from_encoded_bytes_unchecked(&bytes[at+1..])};
            if ["HANGAR_INTERNAL_SECRET","HANGAR_RUNTIME_INSTANCE", "HANGAR_AUTH_CONTEXT","CP_AUTH_TOKEN"].contains(&key.to_str().unwrap_or("")) {continue;}
            command.env(key,value);
        }
        // A receita é da vida antiga; o elo do novo pane vem do multiplexador que lançou o helper.
        for key in ["TMUX","TMUX_PANE","PSMUX_SESSION"] {
            if let Some(value)=std::env::var_os(key) {command.env(key,value);}
        }
        Ok(command)
    }
}
const IPC_WAIT:Duration=Duration::from_secs(15);
const IPC_LIMIT:usize=16*1024*1024;
async fn write_frame<W:tokio::io::AsyncWrite+Unpin>(stream:&mut W,frame:&LaunchFrame)->io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let bytes=serde_json::to_vec(frame).map_err(io::Error::other)?;
    if bytes.len()>IPC_LIMIT {return Err(io::ErrorKind::InvalidData.into());}
    stream.write_u32(bytes.len() as u32).await?;stream.write_all(&bytes).await?;stream.flush().await
}
async fn read_frame<R:tokio::io::AsyncRead+Unpin>(stream:&mut R)->io::Result<LaunchFrame> {
    use tokio::io::AsyncReadExt;
    let len=stream.read_u32().await? as usize;
    if len>IPC_LIMIT {return Err(io::ErrorKind::InvalidData.into());}
    let mut bytes=vec![0;len];stream.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}
#[cfg(unix)]
type Server=tokio::net::UnixListener;
#[cfg(unix)]
type Channel=tokio::net::UnixStream;
#[cfg(windows)]
type Server=tokio::net::windows::named_pipe::NamedPipeServer;
#[cfg(windows)]
type Channel=tokio::net::windows::named_pipe::NamedPipeServer;

/// Um consumo, em memória, com confirmação antes de autorizar a parada da origem.
pub struct Handoff {endpoint:String,server:Option<Server>,private:tempfile::TempDir}
pub struct Consumed {channel:Channel,pub pid:u32,_private:tempfile::TempDir}
impl Handoff {
    pub fn prepare()->io::Result<Self> {
        let private=tempfile::Builder::new().prefix("hangar-relaunch-").tempdir()?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(private.path(),std::fs::Permissions::from_mode(0o700))?;
            let path=private.path().join("launch.sock");
            let endpoint=path.to_str().ok_or(io::ErrorKind::InvalidData)?.to_owned();
            let server=tokio::net::UnixListener::bind(path)?;
            Ok(Self {endpoint,server:Some(server),private})
        }
        #[cfg(windows)] {
            let endpoint=format!(r"\\.\pipe\hangar-relaunch-{}",hangar_core::ids::random_hex(16));
            let server=private_pipe(&endpoint)?;
            Ok(Self {endpoint,server:Some(server),private})
        }
    }
    pub fn endpoint(&self)->&str {&self.endpoint}
    pub async fn consume(mut self,expected:&ProcessRecipe,procs:&dyn ProcessView,recipe:&LaunchRecipe)->io::Result<Consumed> {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let expected_pid=u32::try_from(expected.pid).map_err(|_|io::ErrorKind::InvalidData)?;
        if procs.recipe(expected.pid)?!=*expected || expected.executable!=std::env::current_exe()?
            || expected.argv.len()!=3 || expected.argv[1]!=RELAUNCH_FLAG || expected.argv[2]!=*self.endpoint {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let server=self.server.take().ok_or(io::ErrorKind::NotConnected)?;
        let work=async {
            #[cfg(unix)] let mut channel={
                let (channel,_)=server.accept().await?;
                let cred=channel.peer_cred()?;
                // SAFETY: geteuid lê a identidade do chamador.
                if cred.uid()!=unsafe {libc::geteuid()} || cred.pid().and_then(|p|u32::try_from(p).ok())!=Some(expected_pid) {return Err(io::ErrorKind::PermissionDenied.into());}
                channel
            };
            #[cfg(windows)] let mut channel={
                use std::os::windows::io::AsRawHandle;
                server.connect().await?;
                let mut pid=0;
                // SAFETY: pipe vivo e ponteiro de saída local.
                if unsafe {windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId(server.as_raw_handle(),&mut pid)}==0 || pid!=expected_pid {return Err(io::ErrorKind::PermissionDenied.into());}
                server
            };
            if channel.read_u32().await?!=expected_pid || procs.recipe(expected.pid)?!=*expected {return Err(io::ErrorKind::PermissionDenied.into());}
            let frame=LaunchFrame::from_recipe(recipe);
            write_frame(&mut channel,&frame).await?;
            if channel.read_u8().await?!=1 {return Err(io::ErrorKind::InvalidData.into());}
            channel.write_u8(1).await?;channel.flush().await?;
            Ok(Consumed {channel,pid:expected_pid,_private:self.private})
        };
        tokio::time::timeout(IPC_WAIT,work).await.map_err(|_|io::ErrorKind::TimedOut)?
    }
}
impl Consumed {
    pub async fn start(mut self)->io::Result<()> {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let work=async {
            self.channel.write_u8(2).await?;self.channel.flush().await?;
            if self.channel.read_u8().await?!=2 {return Err(io::ErrorKind::InvalidData.into());}
            Ok(())
        };
        tokio::time::timeout(IPC_WAIT,work).await.map_err(|_|io::ErrorKind::TimedOut)?
    }
}
#[cfg(windows)]
use hangar_core::private_acl::owner_security;
#[cfg(windows)]
fn private_pipe(endpoint:&str)->io::Result<Server> {
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    let descriptor=owner_security()?;
    let mut attrs=SECURITY_ATTRIBUTES {nLength:std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,lpSecurityDescriptor:descriptor.0,bInheritHandle:0};
    unsafe {tokio::net::windows::named_pipe::ServerOptions::new().first_pipe_instance(true).reject_remote_clients(true).max_instances(1).create_with_security_attributes_raw(endpoint,&mut attrs as *mut _ as *mut _)}
}
#[cfg(windows)]
fn restrict_file(path:&Path)->io::Result<()> {hangar_core::private_acl::restrict_path(path,"")}

/// Despacho do binário antes de iniciar servidor, logs ou varredura. O endpoint não carrega credencial.
pub fn helper_args(args:&[OsString])->io::Result<Option<&OsStr>> {
    if args.get(1).is_none_or(|a|a!=RELAUNCH_FLAG) {return Ok(None);}
    if args.len()!=3 || args[2].is_empty() {return Err(io::ErrorKind::InvalidInput.into());}
    Ok(Some(&args[2]))
}
pub async fn helper(endpoint:&OsStr)->io::Result<i32> {
    use tokio::io::{AsyncReadExt,AsyncWriteExt};
    let work=async {
        #[cfg(unix)] let mut channel=tokio::net::UnixStream::connect(Path::new(endpoint)).await?;
        #[cfg(unix)] if channel.peer_cred()?.uid()!=unsafe {libc::geteuid()} {return Err(io::ErrorKind::PermissionDenied.into());}
        #[cfg(windows)] let mut channel=tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint)?;
        channel.write_u32(std::process::id()).await?;
        let frame=read_frame(&mut channel).await?;
        let command=frame.command()?;
        channel.write_u8(1).await?;channel.flush().await?;
        if channel.read_u8().await?!=1 || channel.read_u8().await?!=2 {return Err(io::Error::from(io::ErrorKind::PermissionDenied));}
        Ok::<_,io::Error>((command,channel))
    };
    // O prazo cobre o IPC, não o tempo de vida do Claude depois do compromisso.
    let (mut command,mut channel)=tokio::time::timeout(IPC_WAIT,work).await.map_err(|_|io::ErrorKind::TimedOut)??;
    let mut child=command.spawn()?;
    channel.write_u8(2).await?;channel.flush().await?;
    drop(channel);
    Ok(child.wait()?.code().unwrap_or(1))
}

pub use hangar_terminal_launch::quote;

/// A recusa de quem ainda procura o agente: nada foi reaberto nem encerrado.
fn unproven(code:&str)->RuntimeError {RuntimeError::new(code,"a vida da sessão não foi comprovada; nenhum processo alheio será encerrado")}

/// Pid e nascimento do agente que o processo `root` abriu para a conversa.
pub fn launched_agent(procs:&dyn ProcessView,root:i64,conversation:&str)->Result<(i64,f64),RuntimeError> {
    let (recipe,_)=launched_agent_recipe(procs,root,conversation)?;
    Ok(recipe.agent_identity())
}

/// Como [`launched_agent`], devolvendo já a `Recipe` capturada e o id de conversa do argv: uma varredura
/// acha o agente e outra só confirma o escolhido (antes eram três leituras da tabela do SO na subida).
pub fn launched_agent_recipe(procs:&dyn ProcessView,root:i64,_conversation:&str)->Result<(Recipe,String),RuntimeError> {
    let children=procs.children(std::time::Duration::ZERO).map_err(|_|unproven("lifecycle_process_read"))?;
    let mut pending=vec![(root,0usize)];let mut found=Vec::new();let mut seen=std::collections::HashSet::new();
    while let Some((pid,depth))=pending.pop() {
        if !seen.insert(pid) {continue;}
        if let Ok(recipe)=procs.recipe(pid) {
            if let Ok(sid)=Recipe::argument_conversation(&recipe)
                && let Ok(captured)=Recipe::capture_with_children(&children,procs,root,pid,recipe.birth,&sid,false) {
                found.push((depth,captured,sid));
            }
        }
        pending.extend(children.get(&pid).into_iter().flatten().map(|pid|(*pid,depth+1)));
    }
    let depth=found.iter().map(|(depth,_,_)|*depth).min().ok_or_else(||unproven("relaunch_agent_identity"))?;
    let mut owners:Vec<_>=found.into_iter().filter(|(at,_,_)|*at==depth).collect();
    if owners.len()!=1 {return Err(unproven("relaunch_agent_identity"));}
    let (_,recipe,sid)=owners.remove(0);
    // A árvore lida antes dos processos não vê um pid que morreu e foi reaproveitado: relê-a para o escolhido.
    let (pid,birth)=recipe.agent_identity();
    let recipe=Recipe::capture(procs,root,pid,birth,&sid,false)?;
    Ok((recipe,sid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::procs::{ChildrenMap,ProcessRecipe,ProcessView};
    use std::{collections::HashMap,sync::Arc};

    struct Processes { recipes:HashMap<i64,ProcessRecipe>,children:ChildrenMap }
    impl ProcessView for Processes {
        fn children(&self,_:Duration)->io::Result<Arc<ChildrenMap>> {Ok(Arc::new(self.children.clone()))}
        fn argv(&self,_:i64)->Vec<String> {vec![]}
        fn cwd(&self,pid:i64)->Option<PathBuf> {self.recipes.get(&pid).map(|r|r.cwd.clone())}
        fn env_var(&self,_:i64,_:&str)->io::Result<Option<OsString>> {Err(io::ErrorKind::Unsupported.into())}
        fn start_time(&self,pid:i64)->Option<f64> {self.recipes.get(&pid).map(|r|r.birth)}
        fn recipe(&self,pid:i64)->io::Result<ProcessRecipe> {self.recipes.get(&pid).cloned().ok_or(io::ErrorKind::NotFound.into())}
    }
    fn process(pid:i64,args:&[&str])->ProcessRecipe {
        ProcessRecipe {pid,birth:1000.0,executable:args[0].into(),cwd:"/work".into(),argv:args.iter().map(OsString::from).collect(),
            environ:vec!["CLAUDE_CONFIG_DIR=/account".into(),"CP_ENGINE_ACCOUNT=chosen".into()],cgroup:None}
    }
    fn processes()->Processes {
        Processes {recipes:HashMap::from([(10,process(10,&["/bin/fish"])),(11,process(11,&["/bin/claude","--session-id","sid","--model","chosen"]))]),children:HashMap::from([(10,vec![11])])}
    }
    #[test]
    fn relative_settings_use_agent_cwd_in_copy_verify_and_policy() {
        let server=tempfile::tempdir().unwrap();let agent=tempfile::tempdir().unwrap();let private=tempfile::tempdir().unwrap();
        std::fs::write(server.path().join("settings.json"),b"{}").unwrap();
        let restrictive=br#"{"permissions":{"disableBypassPermissionsMode":"disable"}}"#;
        std::fs::write(agent.path().join("settings.json"),restrictive).unwrap();
        let mut source=processes();source.recipes.get_mut(&11).unwrap().cwd=agent.path().into();
        source.recipes.get_mut(&11).unwrap().argv.extend(["--settings".into(),"settings.json".into()]);
        source.recipes.get_mut(&11).unwrap().environ.push(format!("ProgramFiles={}",server.path().display()).into());
        let mut recipe=Recipe::capture(&source,10,11,1000.0,"sid",false).unwrap();
        assert_eq!(recipe.settings_path(OsStr::new("settings.json"),false).unwrap(),agent.path().join("settings.json"));
        recipe.preserve_settings(private.path()).unwrap();
        let launch=recipe.launch("sid","bypassPermissions",false).unwrap();
        let at=launch.argv.iter().position(|a|a=="--settings").unwrap();
        assert_eq!(std::fs::read(Path::new(&launch.argv[at+1])).unwrap(),restrictive);
        recipe.verify(&source).unwrap();
        assert_eq!(recipe.policy_preflight(server.path()).unwrap_err().code,"relaunch_policy_forbids_bypass");
        std::fs::write(agent.path().join("settings.json"),b"{}").unwrap();
        assert_eq!(recipe.verify(&source).unwrap_err().code,"relaunch_settings_changed");
        assert!(recipe.settings_path(OsStr::new("C:settings.json"),true).is_err());
        assert!(recipe.settings_path(OsStr::new("\\settings.json"),true).is_err());
    }
    #[test]
    fn fake_process_tree_includes_the_root_receipt() {
        let source=processes();assert_eq!(source.recipe(10).unwrap().pid,10);
        assert_eq!(Recipe::capture(&source,10,11,1000.0,"sid",false).unwrap().root_identity().unwrap(),(10,1000.0));
    }
    #[test]
    fn memory_beta_recipe_restores_the_inherited_setting() {
        let name = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
        for previous in [None, Some("0"), Some("1")] {
            let mut source = processes();
            if let Some(value) = previous {
                source.recipes.get_mut(&11).unwrap().environ.push(format!("{name}={value}").into());
            }
            for enabled in [true, true, false] {
                let recipe = Recipe::capture(&source, 10, 11, 1000.0, "sid", false).unwrap();
                let launch = recipe.launch("sid", "bypassPermissions", enabled).unwrap();
                let expected = if enabled { Some("1") } else { previous };
                assert_eq!(variable(&launch, name), expected.map(OsStr::new));
                assert_eq!(variable(&launch, "HANGAR_MEMORY_BETA").is_some(), enabled);
                source.recipes.get_mut(&11).unwrap().environ = launch.environ;
            }
        }
    }

    #[test]
    fn explicit_resume_keeps_choices_and_environment() {
        let source=processes();
        let recipe=Recipe::capture(&source,10,11,1000.0,"sid",false).unwrap();
        let launch=recipe.launch("sid","bypassPermissions",false).unwrap();
        assert_eq!(launch.argv,vec!["/bin/claude","--resume","sid","--model","chosen","--permission-mode","bypassPermissions","--allow-dangerously-skip-permissions"].into_iter().map(OsString::from).collect::<Vec<_>>());
        let mut expected=source.recipes[&11].environ.clone();expected.push("CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG=1".into());
        assert_eq!(launch.environ,expected);
        let mut source=source;source.recipes.get_mut(&11).unwrap().environ=expected.clone();
        let again=Recipe::capture(&source,10,11,1000.0,"sid",false).unwrap().launch("sid","bypassPermissions",false).unwrap();
        assert_eq!(again.environ,expected,"a variável já presente não se repete");
    }
    #[test]
    fn absent_proof_never_returns_a_launch_recipe() {
        let mut source=processes();
        let code=|result:Result<Recipe,RuntimeError>|result.err().unwrap().code;
        assert_eq!(code(Recipe::capture(&source,10,11,990.0,"sid",false)),"relaunch_process_binding");
        assert_eq!(code(Recipe::capture(&source,10,11,1000.0,"other",false)),"relaunch_conversation");
        assert_eq!(code(Recipe::capture(&source,10,11,1000.0,"sid",true)),"relaunch_read_only");
        source.recipes.get_mut(&11).unwrap().environ.clear();
        assert_eq!(code(Recipe::capture(&source,10,11,1000.0,"sid",false)),"relaunch_process_binding");
    }
    #[test]
    fn read_only_reuses_proved_envelope_not_unprotected_child() {
        let mut source=processes();
        source.recipes.get_mut(&11).unwrap().environ.push("HANGAR_ORQ_READ_ONLY=1".into());
        source.recipes.insert(10,process(10,&["/bin/bwrap","--bind","/","/","--dev-bind","/dev","/dev","--setenv","HANGAR_ORQ_READ_ONLY","1","--ro-bind","/work","/work","--","/bin/claude","--session-id","sid"]));
        let recipe=Recipe::capture(&source,10,11,1000.0,"sid",true).unwrap();
        let launch=recipe.launch("sid","bypassPermissions",false).unwrap();
        assert_eq!(launch.executable,PathBuf::from("/bin/bwrap"));
        assert!(launch.argv.windows(3).any(|w|w==["--ro-bind","/work","/work"].map(OsString::from)));
        assert!(launch.argv.windows(2).any(|w|w==["--resume","sid"].map(OsString::from)));
    }
    /// cano → bwrap → bwrap (o PID 1 de dentro) → claude, como a sessão isolada da bancada aparece no Linux.
    #[cfg(unix)]
    #[test]
    fn the_claude_inside_the_bench_envelope_is_found_and_another_bwrap_is_refused() {
        use hangar_bench_isolation::{Envelope,Mechanism,Request};
        let dir=tempfile::tempdir().unwrap();
        let at=|name:&str|dir.path().join(name);
        let request=Request {copy:at("copy"),scratch:at("scratch"),history:at("history"),hide:vec![]};
        let program=["/bin/claude","--session-id","sid"].map(str::to_owned);
        let wrapped=hangar_bench_isolation::wrap(Mechanism::Bwrap,&Envelope::new(request),&program).unwrap();
        let mut bwrap:Vec<&str>=wrapped.iter().map(String::as_str).collect();
        bwrap[0]="/usr/bin/bwrap";
        let tree=|bwrap:&[&str]|Processes {
            recipes:HashMap::from([(10,process(10,&["/opt/hangar-cano"])),(11,process(11,bwrap)),(12,process(12,bwrap)),(13,process(13,&["/bin/claude","--session-id","sid"]))]),
            children:HashMap::from([(10,vec![11]),(11,vec![12]),(12,vec![13])]),
        };
        let (agent,_)=launched_agent(&tree(&bwrap),10,"sid").unwrap();
        assert_eq!(agent,13);
        let recipe=Recipe::capture(&tree(&bwrap),10,13,1000.0,"sid",false).unwrap();
        assert_eq!(recipe.settings_path(OsStr::new("/tmp/hangar-engine-a.json"),false).unwrap(),Path::new("/proc/13/root/tmp/hangar-engine-a.json"));
        let other=tree(&["/usr/bin/bwrap","--ro-bind","/","/","--","/bin/claude","--session-id","sid"]);
        assert_eq!(Recipe::capture(&other,10,13,1000.0,"sid",false).err().unwrap().code,"relaunch_read_only");
        let scratch=bwrap.iter().position(|arg|*arg=="/tmp").unwrap()-2;
        let bare=tree(&[&bwrap[..scratch],&["--","/bin/claude","--session-id","sid"]].concat());
        assert_eq!(Recipe::capture(&bare,10,13,1000.0,"sid",false).err().unwrap().code,"relaunch_read_only");
    }
    #[test]
    fn windows_settings_are_copied_before_the_parent_can_remove_them() {
        let source_dir=tempfile::tempdir().unwrap();
        let private=tempfile::tempdir().unwrap();
        let settings=source_dir.path().join("hangar-engine-choice.json");
        std::fs::write(&settings,b"{\"serviceTier\":\"priority\"}").unwrap();
        let mut source=processes();
        source.recipes.get_mut(&11).unwrap().argv.extend([OsString::from("--settings"),settings.into_os_string()]);
        let mut recipe=Recipe::capture(&source,10,11,1000.0,"sid",false).unwrap();
        recipe.preserve_settings(private.path()).unwrap();
        std::fs::remove_dir_all(source_dir.path()).unwrap();
        let launch=recipe.launch("sid","bypassPermissions",false).unwrap();
        let path=PathBuf::from(launch.argv[launch.argv.iter().position(|a|a=="--settings").unwrap()+1].clone());
        assert_eq!(std::fs::read(path).unwrap(),b"{\"serviceTier\":\"priority\"}");
    }
    #[test]
    fn unused_settings_copy_is_removed_without_touching_source() {
        let source_dir=tempfile::tempdir().unwrap();let private=tempfile::tempdir().unwrap();
        let path=source_dir.path().join("source.json");std::fs::write(&path,b"{}").unwrap();
        let mut processes=processes();processes.recipes.get_mut(&11).unwrap().argv.extend([OsString::from("--settings"),path.as_os_str().to_owned()]);
        let mut recipe=Recipe::capture(&processes,10,11,1000.0,"sid",false).unwrap();recipe.preserve_settings(private.path()).unwrap();
        let launch=recipe.launch("sid","bypassPermissions",false).unwrap();
        let copy=PathBuf::from(launch.argv[launch.argv.iter().position(|a|a=="--settings").unwrap()+1].clone());
        assert!(copy.exists());drop(recipe);
        assert!(!copy.exists());assert_eq!(std::fs::read(path).unwrap(),b"{}");
    }
    #[test]
    fn settings_are_not_deleted_while_the_confirmed_owner_is_alive() {
        let source_dir=tempfile::tempdir().unwrap();let private=tempfile::tempdir().unwrap();
        let path=source_dir.path().join("source.json");std::fs::write(&path,b"{}").unwrap();
        let mut processes=processes();processes.recipes.get_mut(&11).unwrap().argv.extend([OsString::from("--settings"),path.as_os_str().to_owned()]);
        let mut recipe=Recipe::capture(&processes,10,11,1000.0,"sid",false).unwrap();recipe.preserve_settings(private.path()).unwrap();
        let launch=recipe.launch("sid","bypassPermissions",false).unwrap();
        let copy=PathBuf::from(launch.argv[launch.argv.iter().position(|a|a=="--settings").unwrap()+1].clone());
        // O dono é o próprio processo de teste, nunca uma sessão Claude.
        let pid=std::process::id();let birth=crate::terminal_facts::agent_birth(pid).unwrap();recipe.pin_settings(i64::from(pid),birth).unwrap();drop(recipe);
        assert!(copy.exists());assert_eq!(std::fs::read(path).unwrap(),b"{}");
    }
    #[test]
    fn confirmed_choices_replace_only_model_and_effort() {
        let processes=processes();let recipe=Recipe::capture(&processes,10,11,1000.0,"sid",false).unwrap();
        let mut launch=recipe.launch("sid","bypassPermissions",false).unwrap();let env=launch.environ.clone();
        recipe.apply_choices(&mut launch,Some("new-model"),Some("high")).unwrap();
        assert!(launch.argv.windows(2).any(|w|w==["--model","new-model"].map(OsString::from)));
        assert!(launch.argv.windows(2).any(|w|w==["--effort","high"].map(OsString::from)));
        assert_eq!(launch.environ,env);
        assert!(recipe.apply_choices(&mut launch,None,Some("ultracode")).is_err());
    }
    #[test]
    fn private_bootstrap_never_selects_server_initialization() {
        let args=["hangar-server",RELAUNCH_FLAG,"private-endpoint"].map(OsString::from);
        let mut server_started=false;
        match helper_args(&args).unwrap() {Some(endpoint)=>assert_eq!(endpoint,"private-endpoint"),None=>server_started=true}
        assert!(!server_started);
        assert!(helper_args(&args[..2]).is_err());
        assert!(helper_args(&[OsString::from("hangar-server")]).unwrap().is_none());
    }
    #[test]
    fn mounted_launch_dto_has_no_fabricated_process_identity() {
        let launch=LaunchRecipe {executable:"/bin/claude".into(),cwd:"/work".into(),argv:vec!["claude".into(),"--resume".into(),"sid".into()],environ:vec!["A=value".into()]};
        let command=LaunchFrame::from_recipe(&launch).command().unwrap();
        assert_eq!(command.get_program(),"/bin/claude");
        assert_eq!(command.get_args().collect::<Vec<_>>(),vec![OsStr::new("--resume"),OsStr::new("sid")]);
        let mut invalid=launch.clone();invalid.argv.push(OsString::from("bad\0argument"));
        assert!(LaunchFrame::from_recipe(&invalid).command().is_err());
    }
    #[test]
    fn wire_command_preserves_environment_and_never_keeps_internal_authority() {
        let mut recipe=process(11,&["/bin/claude","--session-id","sid"]);
        recipe.environ.push("CP_AUTH_TOKEN=must-not-inherit".into());
        let command=LaunchFrame::from_recipe(&LaunchRecipe::from(&recipe)).command().unwrap();
        let env:HashMap<_,_>=command.get_envs().filter_map(|(k,v)|v.map(|v|(k.to_owned(),v.to_owned()))).collect();
        assert_eq!(env.get(OsStr::new("CP_ENGINE_ACCOUNT")),Some(&OsString::from("chosen")));
        assert!(!env.contains_key(OsStr::new("CP_AUTH_TOKEN")));
    }
    #[test]
    fn quote_respects_each_mux_dialect() {
        assert_eq!(quote("C:\\a b\\o'neil$",true),"'C:\\a b\\o''neil$'");
        assert_eq!(quote("o'neil$",false),"'o'\"'\"'neil$'");
        assert_eq!(quote("",true),"''");
    }

    #[test]
    fn capture_and_verify_tolerate_linux_ntp_birth_drift_and_reject_outside() {
        let mut source = processes();
        if cfg!(target_os = "linux") {
            let recipe = Recipe::capture(&source, 10, 11, 1001.2, "sid", false).expect("drift dentro de 1.5 s");
            source.recipes.get_mut(&11).unwrap().birth = 1000.8;
            recipe.verify(&source).expect("verify deve tolerar drift NTP dentro de 1.5 s");
            source.recipes.get_mut(&11).unwrap().birth = 1002.0;
            assert_eq!(recipe.verify(&source).unwrap_err().code, "relaunch_process_changed");
        }
        assert_eq!(Recipe::capture(&source, 10, 11, 1005.0, "sid", false).err().unwrap().code, "relaunch_process_binding");
    }

    #[test]
    fn capture_accepts_claude_wrappers_symlinks_prereleases_and_rejects_unrelated_binaries() {
        let with_agent = |executable: &str, argv: &[&str]| {
            let mut source = processes();
            let agent = source.recipes.get_mut(&11).unwrap();
            agent.executable = PathBuf::from(executable);
            agent.argv = argv.iter().map(OsString::from).collect();
            Recipe::capture(&source, 10, 11, 1000.0, "sid", false)
        };
        // Symlink/wrapper customizado apontando para versão nativa com sufixo semver.
        assert!(with_agent("/home/u/.local/share/claude/versions/2.1.339-beta.1", &["/usr/local/bin/my-wrapper", "--session-id", "sid"]).is_ok());
        // Binário nomeado `claude-code` ou `claude-2.1.339`.
        assert!(with_agent("/opt/tools/claude-code", &["/opt/tools/claude-code", "--session-id", "sid"]).is_ok());
        assert!(with_agent("/opt/tools/claude-2.1.339", &["/opt/tools/claude-2.1.339", "--session-id", "sid"]).is_ok());
        // Empacotamento Nix / diretório `claude-code`.
        assert!(with_agent("/nix/store/abc-claude-code-2.1.339/bin/.claude-wrapped", &["/nix/store/abc-claude-code-2.1.339/bin/.claude-wrapped", "--session-id", "sid"]).is_ok());
        // Runtime JS (`node` / `bun`) com flags antes do script `cli.js`.
        assert!(with_agent("/usr/bin/node", &["node", "--max-old-space-size=4096", "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js", "--session-id", "sid"]).is_ok());
        assert!(with_agent("/usr/local/bin/bun", &["bun", "run", "/opt/@anthropic-ai/claude-code/cli.mjs", "--session-id", "sid"]).is_ok());

        // Processos que NÃO são Claude seguem recusados com `relaunch_not_claude`.
        for (exe, argv) in [
            ("/bin/bash", &["/bin/bash", "--session-id", "sid"][..]),
            ("/usr/bin/codex", &["codex", "--session-id", "sid"][..]),
            ("/usr/bin/node", &["node", "/srv/app/server.js", "--session-id", "sid"][..]),
            ("/usr/local/bin/claude-proxy", &["claude-proxy", "--session-id", "sid"][..]),
            ("/usr/local/bin/claude", &["claude", "daemon", "--session-id", "sid"][..]),
        ] {
            assert_eq!(with_agent(exe, argv).err().unwrap().code, "relaunch_not_claude", "deve recusar {exe} {argv:?}");
        }
    }

    #[test]
    fn capture_direct_uses_parent_pid_without_scanning_children() {
        struct DirectOnly {
            recipes: HashMap<i64, (ProcessRecipe, Option<i64>)>,
        }
        impl ProcessView for DirectOnly {
            fn children(&self, _: Duration) -> io::Result<std::sync::Arc<ChildrenMap>> {
                panic!("capture_direct não pode varrer a tabela inteira de processos");
            }
            fn cwd(&self, _: i64) -> Option<PathBuf> { None }
            fn env_var(&self, _: i64, _: &str) -> io::Result<Option<OsString>> { Ok(None) }
            fn start_time(&self, pid: i64) -> Option<f64> { self.recipes.get(&pid).map(|(r, _)| r.birth) }
            fn recipe(&self, pid: i64) -> io::Result<ProcessRecipe> {
                self.recipes.get(&pid).map(|(r, _)| r.clone()).ok_or(io::ErrorKind::NotFound.into())
            }
            fn recipe_with_parent(&self, pid: i64) -> io::Result<(ProcessRecipe, Option<i64>)> {
                self.recipes.get(&pid).cloned().ok_or(io::ErrorKind::NotFound.into())
            }
        }
        let mut source = DirectOnly {
            recipes: HashMap::from([
                (10, (process(10, &["/bin/hangar-cano", "--escuta", "x"]), Some(1))),
                (11, (process(11, &["/bin/claude", "--session-id", "sid-direct"]), Some(10))),
                (12, (process(12, &["/bin/hangar-engine", "--session-id", "sid-direct"]), Some(10))),
                (13, (process(13, &["/bin/claude", "--session-id", "sid-direct"]), Some(99))),
                (14, (process(14, &["/bin/claude", "--session-id", "sid-direct"]), None)),
            ]),
        };
        let (recipe, sid) = Recipe::capture_direct(&source, 10, 11, false).expect("filho direto claude deve capturar sem children()");
        assert_eq!(sid, "sid-direct");
        assert_eq!(recipe.agent_identity(), (11, 1000.0));
        assert_eq!(recipe.root_identity().unwrap(), (10, 1000.0));

        // Em motor antes do exec, pid com pai diferente ou leitor sem ppid devolvem None para cair na varredura.
        assert!(Recipe::capture_direct(&source, 10, 12, false).is_none(), "hangar-engine antes do exec cai no fallback");
        assert!(Recipe::capture_direct(&source, 10, 13, false).is_none(), "pai diferente cai no fallback");
        assert!(Recipe::capture_direct(&source, 10, 14, false).is_none(), "ppid ausente cai no fallback");
        assert!(Recipe::capture_direct(&source, 10, 0, false).is_none(), "pid 0 cai no fallback");
        source.recipes.remove(&11);
        assert!(Recipe::capture_direct(&source, 10, 11, false).is_none(), "pid ausente cai no fallback");
    }
}
