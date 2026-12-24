//! Modos de permissão nos atores; o relançamento só começa sem IngressPass.
use std::{net::SocketAddr,sync::Arc};
use axum::{extract::{ConnectInfo,Request,State},body::to_bytes,http::StatusCode,response::Response};
use serde::Deserialize;
use serde_json::{Value,json};
use crate::{routes::{AppState,who,cors},session_open::PermissionMode,runtime::{gateway::EntryHandle,protocol::{OperationKind,RuntimeCommand,Disposition}}};
use super::{BODY_LIMIT,enter_then_find,json_response,detail_body,session_name};
// A ordem do `MODOS_PERMISSAO_CLAUDE` do Python: é a que os clientes recebiam.
const MODES:[&str;6]=["acceptEdits","auto","bypassPermissions","manual","dontAsk","plan"];
// Os do ciclo do `agy` com terminal mais o bypass, que sem terminal religa o `agy acp` com a flag.
const AGY_HEADLESS_MODES:[&str;5]=["auto","plan","manual","acceptEdits","bypassPermissions"];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeBody {mode:Option<String>,permission_mode:Option<String>}
fn mode_body(bytes:&[u8])->Result<String,(&'static str,StatusCode)> {
    // Corpo fora de forma (campo a mais, tipo errado, não objeto) é o 422 de corpo; modo ausente é o da permissão.
    let body:ModeBody=serde_json::from_slice::<Value>(bytes).ok().filter(Value::is_object).and_then(|v|serde_json::from_value(v).ok())
        .ok_or(("erro_corpo_invalido",StatusCode::UNPROCESSABLE_ENTITY))?;
    let mode=body.mode.or(body.permission_mode).filter(|s|!s.is_empty()).ok_or(("erro_permissao_invalida",StatusCode::UNPROCESSABLE_ENTITY))?;
    if !MODES.contains(&mode.as_str()) && mode != "yolo" {return Err(("erro_permissao_invalida",StatusCode::CONFLICT));}
    Ok(mode)
}
/// As recusas que o app já explica, nos códigos que ele conhece (os do Python).
fn public_code(code:&str)->&str {
    match code {"terminal_panel_active"|"terminal_panel_open"=>"erro_terminal_aberto","permission_menu_open"=>"erro_menu_aberto",_=>code}
}
fn result(reply:crate::runtime::protocol::RuntimeReply)->(StatusCode,Value) {
    if reply.disposition==Disposition::Accepted {return (StatusCode::OK,reply.payload);}
    let code=public_code(reply.payload["error_code"].as_str().or_else(||reply.payload["code"].as_str()).unwrap_or("erro_permissao_leitura"));
    // A frase do app (`erro_permissao_teto`) lê `alvo` e `ficou`, os nomes do Python.
    let mut params=reply.payload.clone();
    if params["requested"].is_string() {params["alvo"]=params["requested"].clone();params["ficou"]=params["current"].clone();}
    (StatusCode::CONFLICT,detail_body(code,"não consegui confirmar o modo de permissão; confira a sessão",params))
}
const ONLY_CLAUDE:&str="erro_permissao_so_claude";
const ONLY_CLAUDE_MSG:&str="modo de permissao so vale para claude";
/// Provedor e "sem terminal" da linha da lista; erro é o código da lista.
async fn listed(st:&AppState,name:&str)->Result<Option<(String,bool)>,&'static str> {
    st.list.discovered_session(name).await.map(|row|row.map(|(row,_)|(row.provider,row.headless))).map_err(|e|e.code)
}
/// O modo do sidecar do Antigravity sem terminal parado: ler não sobe o `agy acp`.
async fn reply_agy_sidecar(runtime:&crate::runtime::gateway::RuntimeRegistry,name:&str,reply:impl Fn(StatusCode,Value)->Response)->Option<Response> {
    let meta=runtime.antigravity_headless_meta(name).await?;
    let (status,body)=match crate::runtime::antigravity_launch::stored_mode(&meta) {
        Ok(mode)=>(StatusCode::OK,json!({"current":mode.name(),"modes":AGY_HEADLESS_MODES,"sondavel":false,"previous_non_plan":null})),
        Err(error)=>(StatusCode::CONFLICT,detail_body(&error.code,&error.message,json!({}))),
    };
    Some(reply(status,body))
}
/// O modo gravado no spec, para quem não deve acordar nem subir o processo só para ler.
async fn reply_spec(runtime:&crate::runtime::gateway::RuntimeRegistry,name:&str,reply:impl Fn(StatusCode,Value)->Response)->Response {
    let (status,body)=match runtime.claude_spec(name).await {
        Some(Ok(spec))=>{
            let previous=runtime.claude_previous_non_plan(name).await;
            (StatusCode::OK,json!({"current":spec.permission_mode.map(crate::session_open::PermissionMode::name),"modes":MODES,"sondavel":false,"previous_non_plan":previous}))
        },
        Some(Err(error))=>(StatusCode::CONFLICT,detail_body(public_code(&error.code),&error.message,json!({}))),
        None=>(StatusCode::CONFLICT,detail_body("runtime_binding","a sessão parada não tem registro legível",json!({}))),
    };
    reply(status,body)
}
async fn serve(st:Arc<AppState>,peer:SocketAddr,req:Request,set:bool)->Response {
    // Dono e convidado que alcança a sessão pelo mesmo caminho; o Python não tem mais estas rotas.
    let (_,caller)=match who(&st,peer,&req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let Some(name)=session_name(req.uri().path()).filter(|n|caller.as_ref().is_some_and(|c|c.can(n,req.method()))) else {
        return super::stranger(&st,peer,req,caller.as_ref()).await;
    };
    let (parts,body)=req.into_parts();
    // Lido uma vez; o erro dele só responde lá embaixo, na ordem de sempre.
    let body=if set {Some(to_bytes(body,BODY_LIMIT).await.map(|bytes|mode_body(&bytes)))} else {None};
    // O convidado marcado nunca põe a sessão num modo que age sem perguntar.
    let asked=body.as_ref().and_then(|read|read.as_ref().ok()?.as_deref().ok())
        .and_then(|mode|crate::session_open::PermissionMode::claude(mode).or_else(||crate::session_open::PermissionMode::kimi(mode)));
    if let Some(refused)=super::guest_mode_refusal(super::asks_approval(&parts.extensions),asked,&parts.headers) {return refused;}
    let Some(runtime)=st.state.runtime.get().cloned() else {return super::no_runtime(&parts.headers)};
    // Cópia dos cabeçalhos: o pedido não atravessa os `await` emprestado, e o futuro segue `Send`.
    let headers=parts.headers.clone();
    let reply=|status:StatusCode,body:Value|{let mut response=json_response(status,body);cors(&headers,response.headers_mut());response};
    // Ler não acorda a adormecida (o app pergunta ao passar o mouse na aba): o modo vem do spec dela.
    if !set && runtime.asleep(&name).await.is_some() {return reply_spec(&runtime,&name,reply).await;}
    if !set && runtime.antigravity_headless(&name).await.is_none() && let Some(response)=reply_agy_sidecar(&runtime,&name,&reply).await {return response;}
    // Claude com terminal ainda sem ator aqui: o Rust o adota agora, em vez de mandar ao Python.
    let found=match enter_then_find(&runtime,&name,st.write_gate_wait).await {
        // Sem terminal parado, como a adormecida: ler não sobe o processo.
        Ok(None) if !set && listed(&st,&name).await.is_ok_and(|row|row.is_some_and(|(provider,headless)|provider=="claude" && headless))
            =>return reply_spec(&runtime,&name,reply).await,        Ok(None)=>match runtime.adopt_now(&name).await {
            Some(Ok(()))=>enter_then_find(&runtime,&name,st.write_gate_wait).await,
            // Codex abrindo a conversa: esta rota é do Claude, e segue como antes.
            Some(Err(error)) if error.code==crate::runtime::codex_relaunch::STARTING=>Ok(None),
            Some(Err(error))=>return reply(StatusCode::CONFLICT,detail_body(public_code(&error.code),&error.message,json!({}))),
            None=>Ok(None),
        },
        other=>other,
    };
    let target=match found {
        // O Antigravity com terminal troca pelo rodapé e pelo shift+tab, no ator dele.
        Ok(Some((held,target))) if target.provider=="claude" || target.provider=="antigravity" || target.provider=="kimi" || target.provider=="opencode"=>(held,target),
        Ok(Some(_))=>return reply(StatusCode::CONFLICT,detail_body(ONLY_CLAUDE,ONLY_CLAUDE_MSG,json!({}))),
        // Sem entrada aqui: a linha da lista diz se a sessão existe e de quem é; nunca Shift+Tab por fora.
        Ok(None)=>return match listed(&st,&name).await {
            Ok(None)=>reply(StatusCode::NOT_FOUND,detail_body("erro_sessao_inexistente","sessao nao encontrada",json!({}))),
            Ok(Some((provider,_))) if provider!="claude" && provider!="antigravity" && provider!="kimi" && provider!="opencode"=>reply(StatusCode::CONFLICT,detail_body(ONLY_CLAUDE,ONLY_CLAUDE_MSG,json!({}))),
            // Sem terminal parado que nada religou: repetir não muda; só reabrir a sessão.
            Ok(Some((_,true)))=>reply(StatusCode::CONFLICT,detail_body("erro_permissao_sessao_parada","a sessão está parada; reabra-a para trocar o modo de permissão",json!({}))),
            Ok(Some(_))=>reply(StatusCode::SERVICE_UNAVAILABLE,detail_body("runtime_unhealthy","o terminal desta sessão não está com o servidor; tente de novo",json!({}))),
            Err(code)=>reply(StatusCode::SERVICE_UNAVAILABLE,detail_body("erro_lista_indisponivel","a lista de sessões está indisponível",json!({"detalhe":code}))),
        },
        Err(_)=>return reply(StatusCode::CONFLICT,super::busy_body()),
    };
    let (held,target)=target;
    let id=headers.get("x-hangar-operation-id").and_then(|v|v.to_str().ok()).filter(|id|!id.is_empty() && id.len()<=200 && id.bytes().all(|b|b.is_ascii_alphanumeric() || b"._:-".contains(&b))).map(str::to_owned).unwrap_or_else(||crate::mods::state::random_hex(16));
    let query=parts.uri.query().unwrap_or("");
    let probe=form_urlencoded::parse(query.as_bytes()).find(|(key,_)|key=="sondar").is_some_and(|(_,value)|matches!(value.to_ascii_lowercase().as_str(),"1"|"true"|"on"|"yes"));
    let mode=match body {
        None=>None,
        Some(Ok(Ok(mode)))=>Some(mode),
        Some(Ok(Err(("erro_corpo_invalido",_))))=>return super::invalid_body(&headers),
        Some(Ok(Err((code,status))))=>{let mut response=json_response(status,detail_body(code,"modo de permissão inválido",json!({})));cors(&headers,response.headers_mut());return response},
        Some(Err(_))=>return super::too_large(&headers),
    };
    // A tarefa carrega o passe só pelo comando; o freeze nunca espera o próprio pedido.
    if let Some(mode)=mode.as_deref() {
        let valid=match target.provider.as_str() {"kimi"=>["manual","yolo","auto"].contains(&mode),"opencode"=>PermissionMode::opencode(mode).is_some(),_=>mode!="yolo"};
        if !valid {return reply(StatusCode::CONFLICT,detail_body("erro_permissao_invalida","modo de permissão inválido",json!({})));}
    }
    let life_st=st.clone();
    let job=tokio::spawn(async move {
        let reply=match &target.handle {
            EntryHandle::Terminal {handle,..}=>handle.control(id.clone(),if set {"set_permission_mode"} else {"permission_modes"}.into(),if let Some(mode)=&mode {json!({"mode":mode})} else {json!({"probe":probe})}).await?,
            EntryHandle::OtherTerminal {handle,..} if target.provider=="kimi"=>
                handle.control(id.clone(),if set {"set_permission_mode"} else {"permission_modes"}.into(),json!({"mode":mode})).await?,
            EntryHandle::OtherTerminal {handle,..} if target.provider=="antigravity"=> {
                // O bypass é flag do processo e não aparece no rodapé: o registro da abertura diz se ele está ligado.
                let bypass=match runtime.antigravity_spec_bypass(&target.key).await {
                    Ok(bypass)=>bypass,
                    // Ler segue pelo rodapé; trocar sem saber de onde parte reabriria às cegas.
                    Err(error) if !set=>{tracing::warn!(session=%name,code=%error.code,"registro do Antigravity ilegível; o modo vem do rodapé");false},
                    Err(error)=>return Err(error),
                };
                let wanted=mode.as_deref()==Some("bypassPermissions");
                if set && wanted!=bypass {
                    drop(held);
                    return agy_terminal_reopen(&life_st,&runtime,&name,mode.as_deref().unwrap_or_default()).await;
                }
                if set && bypass {
                    return Ok((StatusCode::OK,json!({"ok":true,"mode":"bypassPermissions","current":"bypassPermissions","requested":"bypassPermissions","changed":false,"previous_non_plan":null})));
                }
                let mut reply=handle.control(id.clone(),if set {"set_permission_mode"} else {"permission_modes"}.into(),json!({"mode":mode})).await?;
                if bypass && reply.disposition==Disposition::Accepted {reply.payload["current"]=json!("bypassPermissions");}
                reply
            },
            EntryHandle::Headless(handle) if set=> {
                if target.provider=="antigravity" {crate::runtime::gateway::RuntimeRegistry::antigravity_ready(handle).await?;}
                if target.provider=="opencode" {runtime.opencode_awake(&name).await?;}
                let mut reply=handle.command(RuntimeCommand {operation_id:id.clone(),kind:OperationKind::SetPermissionMode,payload:json!({"mode":mode})}).await?;
                if reply.disposition==Disposition::Accepted && reply.payload["reopened"]!=true {
                    let view=handle.view().await?;
                    reply.payload=json!({"mode":view["permission_mode"],"current":view["permission_mode"],"previous_non_plan":view["previous_non_plan"]});
                }
                reply
            },
            EntryHandle::Headless(handle)=> {
                let view=handle.view().await?;
                let modes=match target.provider.as_str() {"antigravity"=>AGY_HEADLESS_MODES.to_vec(),"opencode"=>PermissionMode::OPENCODE.map(PermissionMode::name).to_vec(),_=>MODES.to_vec()};
                return Ok((StatusCode::OK,json!({"current":view["permission_mode"],"modes":modes,"sondavel":false,"previous_non_plan":view["previous_non_plan"]})));
            },
            _=>return Err(crate::runtime::protocol::RuntimeError::new("lifecycle_provider","sessão não é Claude")),
        };
        drop(held);
        let terminal_reopen=target.terminal && reply.payload["requires_reopen"]==true && reply.payload["cycle_closed"]==true;
        let headless_reopen=!target.terminal && reply.disposition==Disposition::Rejected && reply.payload["permission_boot_rejected"]==true;
        if set && mode.as_deref()==Some("bypassPermissions") && terminal_reopen && reply.payload["uncertain"]!=true {
            return Ok(bypass_reopen(&life_st,runtime.clone(),&name).await);
        }
        if set && mode.as_deref()==Some("bypassPermissions") && headless_reopen && reply.payload["uncertain"]!=true {
            return runtime.reopen_claude(name,target.key,target.generation,id).await.map(|value|(StatusCode::OK,value));
        }
        Ok(result(reply))
    });
    let (status,body)=match job.await {
        Ok(Ok(value))=>value,
        Ok(Err(error))=>(StatusCode::CONFLICT,detail_body(public_code(&error.code),&error.message,json!({}))),
        Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,detail_body("lifecycle_panic","não consegui confirmar o modo de permissão",json!({}))),
    };
    let mut response=json_response(status,body);cors(&headers,response.headers_mut());response
}
/// Antigravity com terminal entrando ou saindo do bypass: o pane reabre pelo registro, na mesma conversa.
async fn agy_terminal_reopen(st:&Arc<AppState>,runtime:&Arc<crate::runtime::gateway::RuntimeRegistry>,name:&str,mode:&str)-> Result<(StatusCode,Value),crate::runtime::protocol::RuntimeError> {
    let mode=crate::session_open::PermissionMode::antigravity(mode)
        .ok_or_else(||crate::runtime::protocol::RuntimeError::new("erro_permissao_invalida","modo desconhecido para o Antigravity"))?;
    let reopened=crate::session_write::relaunch::during_life_change(st,name,crate::session_write::relaunch::antigravity_terminal_reopen(st,runtime,name,mode)).await;
    st.list.invalidate();
    reopened.map(|value|(StatusCode::OK,value))
}
/// Bypass fora do ciclo do terminal: a sessão reabre pelo spec já em bypass. A falha depois de encerrar
/// volta pelo spec de antes e diz onde a sessão ficou.
async fn bypass_reopen(st:&Arc<AppState>,runtime:Arc<crate::runtime::gateway::RuntimeRegistry>,name:&str)->(StatusCode,Value) {
    use crate::session_open::{ChangeReason,PermissionMode,SessionChange};
    let change=SessionChange {reason:ChangeReason::Bypass,surface:None,account:None,permission_mode:Some(PermissionMode::BypassPermissions),model:None,effort:None,service_tier:None};
    let owned=name.to_owned();
    match crate::session_write::relaunch::reopen_detached(st,name,async move {runtime.reopen_claude_session(&owned,change,None).await}).await {
        Some(Ok(reopened))=>(StatusCode::OK,reopened.answer(json!({"mode":"bypassPermissions","current":"bypassPermissions","previous_non_plan":"bypassPermissions","reopened":true}))),
        Some(Err(failure))=>{
            let error=&failure.error;
            if let Some(message)=crate::runtime::claude_reopen::busy_message(&error.code) {
                return (StatusCode::CONFLICT,detail_body(&error.code,&format!("para entrar em bypass a sessão reinicia: {message}"),json!({})));
            }
            let message=if failure.stopped {error.message.clone()} else {format!("não reabri em bypass: {}",error.message)};
            (StatusCode::CONFLICT,detail_body("erro_permissao_reabrir",&message,json!({"erro":error.message,"code":error.code})))
        },
        None=>(StatusCode::CONFLICT,detail_body("erro_permissao_reabrir","não reabri em bypass: a sessão não está aberta aqui",json!({}))),
    }
}
pub async fn modes(State(st):State<Arc<AppState>>,ConnectInfo(peer):ConnectInfo<SocketAddr>,req:Request)->Response {serve(st,peer,req,false).await}
pub async fn set_mode(State(st):State<Arc<AppState>>,ConnectInfo(peer):ConnectInfo<SocketAddr>,req:Request)->Response {serve(st,peer,req,true).await}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::caller::{Caller,GuestGrant};
    fn guest_post(mode:&str,asks_approval:bool)->Request {
        let mut req=Request::builder().method(axum::http::Method::POST).uri("/api/sessions/s/permission-mode")
            .header("content-type","application/json").body(axum::body::Body::from(json!({"mode":mode}).to_string())).unwrap();
        req.extensions_mut().insert(Caller::Guest(Arc::new(GuestGrant {token:"t".into(),token_hash:"0".repeat(64),
            sessions:[("s".to_owned(),crate::share::store::Kind::Share)].into(),pair_roots:vec![],invite:true})));
        let guest=crate::login_guests::store::Guest {id:"g".into(),name:"g".into(),root:"/g".into(),sees_owner:false,owner_sees:true,asks_approval};
        req.extensions_mut().insert(crate::login_guests::gate::Login {guest,token:"t".into()});
        req
    }
    fn state()->Arc<AppState> {
        Arc::new(AppState::new(crate::config::Config {listen:"127.0.0.1:0".parse().unwrap(),internal_secret:"s".into(),
            auth_token:"dono".into(),log_path:None,trusted:crate::auth::TrustedHosts::parse("127.0.0.1")}))
    }
    /// O convidado marcado para pedir aprovação nunca põe a sessão num modo que age sem perguntar.
    #[tokio::test]
    async fn a_marked_guest_cannot_switch_to_a_mode_that_acts_alone() {
        let st=state();
        let peer:SocketAddr="127.0.0.1:43210".parse().unwrap();
        for mode in ["bypassPermissions","auto","yolo"] {
            let response=set_mode(State(st.clone()),ConnectInfo(peer),guest_post(mode,true)).await;
            assert_eq!(response.status(),StatusCode::FORBIDDEN,"{mode}");
            let body:Value=serde_json::from_slice(&to_bytes(response.into_body(),usize::MAX).await.unwrap()).unwrap();
            assert_eq!(body["detail"]["code"],"erro_convidado_modo_permissao","{mode}");
        }
        // O modo que pergunta segue o caminho de sempre: aqui, o servidor sem registro de sessões.
        let response=set_mode(State(st),ConnectInfo(peer),guest_post("manual",true)).await;
        assert_eq!(response.status(),StatusCode::SERVICE_UNAVAILABLE);
    }
    /// O convidado sem a marca troca de modo como o dono, bypass inclusive.
    #[tokio::test]
    async fn an_unmarked_guest_may_switch_to_bypass() {
        let peer:SocketAddr="127.0.0.1:43210".parse().unwrap();
        let response=set_mode(State(state()),ConnectInfo(peer),guest_post("bypassPermissions",false)).await;
        assert_eq!(response.status(),StatusCode::SERVICE_UNAVAILABLE);
    }
    /// A mesma recusa no seletor do Codex: Full Access sim, os outros dois não; sem a marca, nada recusa.
    #[test]
    fn the_codex_picker_refuses_full_access_only_to_a_marked_guest() {
        use crate::session_open::PermissionMode;
        let headers=axum::http::HeaderMap::new();
        let refused=super::super::guest_mode_refusal(true,PermissionMode::codex(" full access"),&headers).map(|r|r.status());
        assert_eq!(refused,Some(StatusCode::FORBIDDEN));
        assert!(super::super::guest_mode_refusal(true,PermissionMode::codex("Approve for me"),&headers).is_none());
        assert!(super::super::guest_mode_refusal(false,PermissionMode::codex("Full Access"),&headers).is_none());
    }
    #[test]
    fn legacy_alias_and_rejection_status_are_preserved() {
        assert_eq!(mode_body(br#"{"permission_mode":"bypassPermissions"}"#).unwrap(),"bypassPermissions");
        assert_eq!(mode_body(br#"{"mode":"plan","permission_mode":"manual"}"#).unwrap(),"plan");
        assert_eq!(mode_body(b"{}").unwrap_err(),("erro_permissao_invalida",StatusCode::UNPROCESSABLE_ENTITY));
        // Decisão 11: corpo fora de forma é o 422 de corpo, não o da permissão.
        for body in [&br#"{"mode":"plan","x":1}"#[..],br#"{"mode":5}"#,b"[]",b"x"] {
            assert_eq!(mode_body(body).unwrap_err(),("erro_corpo_invalido",StatusCode::UNPROCESSABLE_ENTITY));
        }
        assert_eq!(mode_body(br#"{"mode":"wrong"}"#).unwrap_err().1,StatusCode::CONFLICT);
    }
    #[test]
    fn uncertain_control_cannot_report_requested_bypass() {
        let reply=crate::runtime::protocol::RuntimeReply {operation_id:"id".into(),disposition:Disposition::Unknown,payload:json!({"current":null,"requested":"bypassPermissions","uncertain":true,"error_code":"permission_key_timeout"})};
        let (status,body)=result(reply);
        assert_eq!(status,StatusCode::CONFLICT);
        assert_eq!(body["detail"]["params"]["current"],Value::Null);
        assert_eq!(body["detail"]["code"],"permission_key_timeout");
    }
    /// Parity B2 (`test_perm_post_teto_409_devolve_ficou`).
    #[test]
    fn ceiling_refusal_carries_the_python_names() {
        let reply=crate::runtime::protocol::RuntimeReply {operation_id:"id".into(),disposition:Disposition::Rejected,payload:json!({"current":"plan","mode":"plan","requested":"dontAsk","error_code":"erro_permissao_teto"})};
        let (status,body)=result(reply);
        assert_eq!(status,StatusCode::CONFLICT);
        assert_eq!((body["detail"]["params"]["alvo"].as_str(),body["detail"]["params"]["ficou"].as_str(),body["detail"]["params"]["mode"].as_str()),(Some("dontAsk"),Some("plan"),Some("plan")));
        // Parity B3: painel e menu abertos recusam com os códigos que o app explica.
        for (internal,public) in [("terminal_panel_active","erro_terminal_aberto"),("permission_menu_open","erro_menu_aberto")] {
            let reply=crate::runtime::protocol::RuntimeReply {operation_id:"id".into(),disposition:Disposition::Rejected,payload:json!({"error_code":internal})};
            assert_eq!(result(reply).1["detail"]["code"],public);
        }
    }
}
