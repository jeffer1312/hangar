//! Ordem dos itens e execução dos CLIs; o pós-aplicar recebe o relatório parcial inteiro.
use super::{apply::Apply,bundle::{Bundle,Error,Expected,Fingerprint,ITEMS,Outcome},command,entries::can_delete,export,paths};
use serde_json::json;
use std::{collections::{BTreeMap,BTreeSet},path::Path,time::Duration};

/// Conferidos e gravados entrada por entrada; os outros itens, inteiros.
const BY_ENTRY:[&str;7]=["claude_instructions","claude_skills","claude_agents","engines","api_keys","hangar_prefs","hangar_settings"];
/// O que só vai com o toque e o motor da cópia manual grava de uma vez.
const WHOLE:[&str;6]=["claude_hooks","claude_plugins","claude_mcp","claude_env","claude_settings","codex"];

/// Aplica só as entradas de `expected`, cada uma se ainda tiver aqui o hash esperado, e deixa em `outcomes` uma
/// resposta para todas elas. Sem o `after::run`: publicar plugin e afins é de quem chama.
pub async fn run_entries(mut apply:Apply,expected:Expected)->Result<Apply,Error> {
    apply.expected=Some(expected.clone());
    let items:BTreeSet<String>=expected.keys().filter_map(|entry|entry.split_once('/')).map(|(item,_)|item.to_owned()).collect();
    let mut chosen=Vec::new();
    for item in items {
        let entries:Vec<&String>=expected.keys().filter(|entry|item_of(entry)==item).collect();
        if WHOLE.contains(&item.as_str()) {
            let context=apply.context.clone();
            let name=item.clone();
            let now=tokio::task::spawn_blocking(move||hashes(&context,&name)).await.map_err(|_|failed(&item))?;
            check_whole(&mut apply,&item,&entries,now);
            keep_ignored(&mut apply,&item,&entries);
            // Sem o programa que grava, nada seria aplicado.
            let program=match item.as_str() {"claude_plugins"=>"claude","codex"=>"codex",_=>""};
            if !program.is_empty()&&!apply.programs.contains_key(program) {
                for entry in entries.iter().filter(|entry|entry.as_str()!="codex/AGENTS.md") {
                    if !apply.outcomes.contains_key(*entry) {apply.settle(entry,Outcome::refused("config_sync_missing_program"));}
                }
            }
        }else if !BY_ENTRY.contains(&item.as_str()) {
            for entry in &entries {apply.settle(entry,Outcome::refused("config_sync_entry_unsupported"));}
        }
        if entries.iter().any(|entry|!apply.outcomes.contains_key(*entry)) {chosen.push(item);}
    }
    let mut apply=run_items(apply,&chosen).await?;
    for item in chosen {
        let missing:Vec<String>=expected.keys().filter(|entry|item_of(entry)==item&&!apply.outcomes.contains_key(*entry)).cloned().collect();
        if missing.is_empty() {continue;}
        let code=if apply.result(&item)["status"]=="failed" {Some("config_sync_item_failed")}
            else if WHOLE.contains(&item.as_str()) {None} else {Some("config_sync_entry_missing")};
        if let Some(code)=code {
            for entry in missing {apply.settle(&entry,Outcome::refused(code));}
            continue;
        }
        let context=apply.context.clone();
        let name=item.clone();
        let now=tokio::task::spawn_blocking(move||hashes(&context,&name)).await.map_err(|_|failed(&item))??;
        let plain=apply.context.exec_unknown||apply.bundle.items[&item]["exec_unknown"]==true;
        let sent=prints(&apply.bundle,&item);
        let pick=|of:&BTreeMap<String,Fingerprint>,entry:&str|of.get(entry).map(|print|print.pick(plain).to_owned());
        for entry in missing {
            let outcome=match pick(&sent,&entry) {
                None=>Outcome::refused("config_sync_entry_missing"),
                received=>{
                    let stored=pick(&now,&entry);
                    let before=expected[&entry].clone();
                    let replaced=before.is_some()&&before!=stored;
                    // Aplicado sem erro e ainda assim ausente: o programa disse que instalou e não instalou.
                    if stored.is_none() {Outcome::refused("config_sync_item_failed")} else {Outcome::Applied {stored,received,replaced}}
                }
            };
            apply.settle(&entry,outcome);
        }
    }
    Ok(apply)
}

fn item_of(entry:&str)->&str {entry.split_once('/').map_or("",|(item,_)|item)}
fn failed(item:&str)->Error {Error::new("config_sync_failed","falha ao aplicar a configuração",json!({"item":item}))}

fn prints(bundle:&Bundle,item:&str)->BTreeMap<String,Fingerprint> {
    let Some(data)=bundle.items.get(item) else {return BTreeMap::new()};
    data["hashes"].as_object().into_iter().flatten().filter_map(|(key,full)| {
        let full=full.as_str()?;
        let plain=data["entries"][key]["plain"].as_str().unwrap_or(full);
        Some((format!("{item}/{key}"),Fingerprint {full:full.to_owned(),plain:plain.to_owned()}))
    }).collect()
}
fn hashes(context:&export::Context,item:&str)->Result<BTreeMap<String,Fingerprint>,Error> {
    let bundle=export::export(context,&[item.to_owned()],None,false)?;
    let mut found=prints(&bundle,item);
    if item=="claude_plugins" {export::without_missing_plugins(context,&mut found)?;}
    if bundle.items.contains_key(item) {Ok(found)} else {Err(Error::new("config_sync_unreadable","item ilegível",json!({"item":item})))}
}
/// O item entra inteiro ou não entra: o motor dele não separa as entradas. A conferência é logo antes da gravação, sem
/// a trava dos arquivos: uma edição nesse meio-tempo só fica na cópia que a gravação guarda.
fn check_whole(apply:&mut Apply,item:&str,entries:&[&String],now:Result<BTreeMap<String,Fingerprint>,Error>) {
    let restoring=apply.bundle.restoring;
    let refused:Vec<Option<Outcome>>=match &now {
        Err(error)=>vec![Some(Outcome::refused(error.code));entries.len()],
        Ok(now)=>entries.iter().map(|entry| {
            // A loja que nenhum plugin usa não aparece neste retrato.
            if let Some(name)=entry.strip_prefix("claude_plugins/marketplace:").filter(|_|restoring) {
                return match export::marketplace_hash(&apply.context.roots,name) {
                    Ok(hash)=>apply.verdict(entry,&[hash.as_deref()]),
                    Err(error)=>Some(Outcome::refused(error.code)),
                };
            }
            if !restoring&&!can_delete(entry)&&apply.bundle.removed.get(item).is_some_and(|keys|keys.contains(&entry[item.len()+1..])) {
                return Some(Outcome::refused("config_sync_entry_unsupported"));
            }
            apply.verdict_of(entry,now.get(*entry))
        }).collect(),
    };
    // O script do hook e a origem do plugin vêm junto com quem os usa, sem serem pedidos.
    let along=|entry:&str|["ref:","marketplace:"].iter().any(|prefix|entry[item.len()+1..].starts_with(prefix));
    let extra=!restoring&&prints(&apply.bundle,item).keys().any(|entry|!entries.contains(&entry)&&!along(entry));
    if !extra&&refused.iter().all(Option::is_none) {return;}
    for (entry,refused) in entries.iter().zip(refused) {
        apply.settle(entry,refused.unwrap_or(Outcome::refused("config_sync_item_changed")));
    }
}

/// O script que não existe aqui e a pessoa quis deixar assim não chega junto de quem o usa. O que existe e difere é
/// conferido na hora de gravar.
fn keep_ignored(apply:&mut Apply,item:&str,entries:&[&String]) {
    let ignored=match hangar_main_machine::load_state(Path::new(&apply.context.roots.home)) {
        Ok(state)=>state.ignored,
        Err(_)=>{
            for entry in entries.iter().filter(|entry|!apply.outcomes.contains_key(**entry)).collect::<Vec<_>>() {
                apply.settle(entry,Outcome::refused("config_sync_unreadable"));
            }
            return;
        }
    };
    let left=|marked:&str| {
        let inside=marked.strip_prefix("⟦CLAUDE⟧/");
        ignored.keys().filter_map(|entry|entry.split_once('/')).any(|(of,name)| {
            name.strip_prefix("ref:")==Some(marked)
                ||of!="codex"&&inside.and_then(|path|path.strip_prefix(name)).is_some_and(|rest|rest.is_empty()||rest.starts_with('/'))
        })
    };
    let refs=apply.bundle.items.get(item).and_then(|data|data["refs"].as_object());
    let kept=refs.into_iter().flatten().map(|(marked,_)|marked).filter(|marked|!marked.starts_with("⟦HANGAR⟧"))
        .filter(|marked|!entries.iter().any(|entry|entry[item.len()+1..].strip_prefix("ref:")==Some(marked.as_str())))
        .find(|marked|left(marked)&&!Path::new(&paths::resolve(marked,&apply.context.roots)).exists()).cloned();
    if let Some(marked)=kept {apply.refuse_script(item,&marked);}
}

pub async fn run_items(mut context:Apply,requested:&[String])->Result<Apply,Error> {
    let chosen:Vec<_>=ITEMS.iter().copied().filter(|item|requested.iter().any(|requested|requested==item)).collect();
    for (index,item) in chosen.iter().enumerate() {
        context.context.emit(json!({"phase":"apply","item":item,"entry":null,"index":index,"total":chosen.len()}));
        context.result(item);
        if !context.bundle.items.contains_key(*item) {
            context.result(item)["status"]=json!("failed");
            context.warn(item,"config_sync_item_missing",json!({"item":item}));
            continue;
        }
        let name=(*item).to_owned();
        let (mut next,mut result)=tokio::task::spawn_blocking(move || {
            let result=context.apply_item(&name);(context,result)
        }).await.map_err(|_|failed(item))?;
        if result.is_ok() {
            if *item=="claude_plugins" {
                let env=next.services.accounts.env.clone();
                // A saída inteira: o `command::run` corta o texto antes de alguém tirar as credenciais dele.
                result=next.install_plugins_with(move |args| {
                    let env=env.clone();
                    async move {
                        match command::capture(args,env,Duration::from_secs(180)).await {
                            Err(error)=>(false,error),
                            Ok(out)=>(out.success,if out.stderr.trim().is_empty() {out.stdout} else {out.stderr}),
                        }
                    }
                }).await;
            }else if *item=="codex" {
                result=next.apply_codex_config().await;
            }
        }
        next.finish_item(item,result);
        context=next;
    }
    Ok(context)
}
