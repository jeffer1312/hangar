//! Arquivos que permitem ao CLI encontrar o plugin e a identidade da máquina.
use super::{bundle::{Blob,Error},files};
use serde_json::json;
use std::{io,path::{Path,PathBuf}};

/// Primeira versão do `claude` com os mods ligados por padrão.
const MODS_BY_DEFAULT:(u64,u64,u64)=(2,1,287);

/// Onde publicar e com que identidade. `repo`: a raiz da instalação, `None` quando não foi achada.
pub struct Machine {
    pub home:PathBuf,
    pub repo:Option<PathBuf>,
    pub port:u16,
    pub secret:String,
    pub probe:hangar_session_base::cli_probe::Probe,
    pub env:hangar_accounts_service::accounts::environment::AccountEnvironment,
}

/// Uma publicação por vez: a da subida, que sonda o `claude` por até 20 s, não pode gravar por cima da
/// que uma troca de `claude_function_hooks` pediu depois.
static TURN:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());

/// Publica os dois arquivos. O endereço sai primeiro e não espera a sonda: o `claude` aberto enquanto
/// ela roda já fala com a ponte certa. A lista de plugins vale só se o `claude` desta máquina a aceita:
/// `--plugin-dir` desconhecido mata a sessão ao nascer. `hooks` é lido já na vez, para valer o estado
/// mais novo; hooks desligados não sondam nada. Leitura dos hooks que não termina não publica a lista.
pub async fn publish_in_turn(machine:Machine,hooks:impl FnOnce()->bool+Send+'static)->Result<(),Error> {
    let _turn=TURN.lock().await;
    let interrupted=|error:tokio::task::JoinError|Error::new("plugin_publish_interrupted",format!("publicação do plugin interrompida: {error}"),json!({}));
    let Machine{home,repo,port,secret,probe,env}=machine;
    let directory=home.join(".hangar");
    let address={
        let directory=directory.clone();
        tokio::task::spawn_blocking(move||publish_address(&directory,port,&secret)).await.map_err(interrupted)?
    };
    let list=async {
        let hooks=tokio::task::spawn_blocking(hooks).await
            .map_err(|error|Error::new("plugin_hooks_unreadable",format!("leitura de claude_function_hooks interrompida: {error}"),json!({})))?;
        let enabled=hooks&&takes_plugin_dir(&probe,&env).await;
        tokio::task::spawn_blocking(move||publish_directories(&directory.join("plugin-dir"),repo.as_deref(),enabled)).await.map_err(interrupted)?
    }.await;
    list.and(address)
}

/// Na subida e quando `claude_function_hooks` muda. A falha vai ao log.
pub async fn publish_logged(home:PathBuf,port:u16,secret:String,probe:hangar_session_base::cli_probe::Probe,config:Result<super::runtime::RuntimeConfig,String>) {
    let service=match config {
        Ok(service)=>service,
        Err(error)=>{
            tracing::warn!(code="plugin_publish_failed",%error,"lista de plugins não foi publicada");
            // Sem a configuração não há como decidir a lista; o endereço não depende dela.
            let directory=home.join(".hangar");
            let _turn=TURN.lock().await;
            match tokio::task::spawn_blocking(move||publish_address(&directory,port,&secret)).await {
                Ok(Ok(()))=>{},
                Ok(Err(error))=>tracing::warn!(code=error.code,%error,"endereço do plugin não foi publicado"),
                Err(error)=>tracing::warn!(code="plugin_publish_interrupted",error = &error as &dyn std::error::Error,"endereço do plugin não foi publicado"),
            }
            return;
        },
    };
    let home=service.env.home.clone();
    let machine=Machine{repo:hangar_core::install_root::root(&home),home,port,secret,probe,env:service.env.clone()};
    if let Err(error)=publish_in_turn(machine,move||hangar_core::pycompat::truthy(&service.get("claude_function_hooks"))).await {
        tracing::warn!(code=error.code,%error,"caminho do plugin não foi publicado");
    }
}

async fn takes_plugin_dir(probe:&hangar_session_base::cli_probe::Probe,env:&hangar_accounts_service::accounts::environment::AccountEnvironment)->bool {
    let Some(version)=probe.version_text(env,"claude").await else {return false};
    if parse_version(&version).is_some_and(|version|version>=MODS_BY_DEFAULT) {return true;}
    probe.help_text(env,"claude").await.is_some_and(|help|help.contains("--plugin-dir"))
}

/// `X.Y.Z` no começo, como o `re.match(r"\s*(\d+)\.(\d+)\.(\d+)")` do Python.
pub fn parse_version(text:&str)->Option<(u64,u64,u64)> {
    let number=|part:&str|(!part.is_empty()&&part.bytes().all(|b|b.is_ascii_digit())).then(||part.parse().ok()).flatten();
    let mut parts=text.trim_start().splitn(3,'.');
    let (major,minor)=(number(parts.next()?)?,number(parts.next()?)?);
    let patch=parts.next()?;
    Some((major,minor,number(&patch[..patch.bytes().take_while(u8::is_ascii_digit).count()])?))
}

pub fn publish(home:&Path,repo:Option<&Path>,port:u16,secret:&str,enabled:bool)->Result<(),Error> {
    let directory=home.join(".hangar");
    let address=publish_address(&directory,port,secret);
    // O endereço e a lista são independentes: uma falha não conserva o interruptor antigo.
    publish_directories(&directory.join("plugin-dir"),repo,enabled)?;
    address
}

/// A assinatura da ponte do plugin: HMAC-SHA256 do token do dono (ou "hangar", sem token), em 32 dígitos hexadecimais.
pub fn hmac_hex(secret: &str, message: &str) -> String {
    let secret = if secret.is_empty() { "hangar" } else { secret };
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    ring::hmac::sign(&key, message.as_bytes()).as_ref()[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn machine_key(secret: &str) -> String { hmac_hex(secret, "plugin:machine") }

/// `plugin.json`: onde a ponte atende e a chave desta máquina.
fn publish_address(directory:&Path,port:u16,secret:&str)->Result<(),Error> {
    let machine=json!({"url":format!("http://127.0.0.1:{port}/api/plugin"),"chave":machine_key(if secret.is_empty(){"hangar"}else{secret})});
    files::write_file(&directory.join("plugin.json"),&Blob{data:hangar_core::pycompat::pyjson::dumps(&machine,false).into_bytes(),mode:0o600})
}

fn publish_directories(target:&Path,repo:Option<&Path>,enabled:bool)->Result<(),Error> {
    if !enabled {
        return match std::fs::remove_file(target) {Err(error) if error.kind()==io::ErrorKind::NotFound=>Ok(()),result=>result.map_err(Error::from)};
    }
    // Lista que aponta para pasta que não existe mataria toda sessão nova; a que já está lá fica.
    let Some(repo)=repo.filter(|repo|repo.join("plugins/hangar").is_dir()) else {
        return Err(Error::new("plugin_root_missing","raiz da instalação sem plugins/hangar; plugin-dir mantido",json!({})));
    };
    let plugins=repo.join("plugins");let own=plugins.join("hangar");
    let others=(||->io::Result<Vec<_>> {
        std::fs::read_dir(&plugins)?.map(|entry|entry.map(|entry|entry.path())).collect()
    })();
    let mut others=match others {
        Ok(paths)=>paths.into_iter().filter(|path|path!=&own&&path.join(".claude-plugin/plugin.json").is_file()).collect::<Vec<_>>(),
        Err(error)=>{tracing::warn!(%error,"Não foi possível listar os plugins; mantido o plugin do Hangar");vec![]},
    };
    others.sort();
    let data=std::iter::once(own).chain(others).map(|path|format!("{}\n",path.display())).collect::<String>();
    files::write_file(target,&Blob{data:data.into_bytes(),mode:files::mode(target).unwrap_or(0o644)})
}
