//! Etiqueta do grupo (texto curto e cor): mora nos sidecars dos membros e, no grupo entre máquinas,
//! no `groups/<gid>.tag` da dona, que manda nela e a leva às outras máquinas pelo envio de sempre.
//! Trocar a etiqueta não acorda ninguém nem manda protocolo.
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_api::session::PairTag;
use serde::Deserialize;
use serde_json::json;

use super::exit::segment;
use super::federation::{Machine, Refusal, no, peer_refusal};
use super::peers::PeerError;
use super::model::GroupTag;
use super::routes::Asked;
use crate::routes::AppState;

/// Corpo de `PUT /api/sessions/{name}/pair/tag` e de `PUT /api/groups/{gid}/tag`: vazio ou nulo nos dois = sem etiqueta.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TagBody {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    color: Option<String>,
}

impl TagBody {
    pub(super) fn tag(self) -> Result<Option<GroupTag>, Refusal> {
        let label = self.label.map(|l| l.trim().to_owned()).filter(|l| !l.is_empty());
        if label.as_deref().is_some_and(|l| !PairTag::label_ok(l)) {
            let max = PairTag::MAX_LABEL;
            return Err(no(StatusCode::UNPROCESSABLE_ENTITY, "erro_grupo_etiqueta_invalida",
                &format!("a etiqueta do grupo tem até {max} caracteres, sem quebra de linha"), json!({"max": max})));
        }
        let color = self.color.filter(|c| !c.is_empty());
        if color.as_deref().is_some_and(|c| !valid_color(c)) {
            return Err(no(StatusCode::UNPROCESSABLE_ENTITY, "erro_grupo_cor_invalida", "cor fora da lista de etiquetas", json!({})));
        }
        Ok(GroupTag { label, color }.normalized())
    }
}

/// As mesmas cores das etiquetas de máquina e conta (`tags::Color`).
pub fn valid_color(color: &str) -> bool { serde_json::from_value::<crate::tags::Color>(json!(color)).is_ok() }

fn answer(asked: &Asked, result: Result<(Option<GroupTag>, u64), Refusal>) -> Response {
    match result {
        Ok((tag, version)) => asked.reply(StatusCode::OK, json!({"tag": tag, "version": version})),
        Err(Refusal(status, body)) => asked.reply(status, body),
    }
}

/// `PUT /api/sessions/{name}/pair/tag`: a etiqueta do grupo da sessão. Grupo de uma máquina grava aqui
/// (versão 0, que só o registro da dona tem); entre máquinas, pela dona.
pub(super) async fn session_put(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let body = match asked.body::<TagBody>() { Ok(body) => body, Err(refused) => return refused };
    let tag = match body.tag() { Ok(tag) => tag, Err(refused) => return answer(&asked, Err(refused)) };
    // O grupo pode virar entre máquinas entre esta leitura e o lock da gravação local: a volta seguinte vai pela dona.
    for _ in 0..2 {
        let link = match asked.groups.link(&asked.name).await { Ok(link) => link, Err(error) => return asked.store_failed(&error) };
        let Some(link) = link.filter(|s| !s.peers.is_empty() || s.orq) else {
            return asked.refuse(StatusCode::CONFLICT, "erro_sem_grupo", "a sessão não está num grupo", json!({}));
        };
        if link.orq {
            return asked.refuse(StatusCode::CONFLICT, "erro_sessao_orq", "grupo de orquestração não tem etiqueta", json!({}));
        }
        let me = asked.groups.server_id();
        let result = match link.fed.as_ref().map(|f| f.owner.clone()) {
            None => match asked.groups.set_tag(&asked.name, tag.clone()).await {
                Ok(true) => Ok((tag, 0)),
                Ok(false) => continue,
                Err(error) => return asked.store_failed(&error),
            },
            Some(owner) if owner == me => super::federation::owner_tag(&asked.st, &asked.groups, &link.gid, tag.clone()).await.map(|v| (tag, v)),
            // Os sidecars daqui mudam quando o envio da dona chega, como em qualquer mudança do grupo.
            Some(owner) => ask_owner(&asked.st, &owner, &link.gid, tag.as_ref()).await.map(|v| (tag, v)),
        };
        return answer(&asked, result);
    }
    asked.refuse(StatusCode::CONFLICT, "erro_grupo_mudou", "o grupo mudou durante a troca da etiqueta; tente de novo", json!({}))
}

async fn ask_owner(st: &AppState, owner: &str, gid: &str, tag: Option<&GroupTag>) -> Result<u64, Refusal> {
    let body = json!({"label": tag.and_then(|t| t.label.clone()), "color": tag.and_then(|t| t.color.clone())});
    match st.peers.call_group(owner, reqwest::Method::PUT, &format!("/api/groups/{}/tag", segment(gid)), Some(&body)).await {
        // Sem a versão a resposta não é a da rota da etiqueta: versão 0 passaria por gravação local.
        Ok(answer) => answer["version"].as_u64().ok_or_else(|| {
            tracing::warn!(code = "groups_tag_owner_no_version", %owner, "groups: a dona respondeu a etiqueta sem a versão");
            no(StatusCode::BAD_GATEWAY, "erro_grupo_dono_indisponivel",
                &format!("a máquina dona do grupo ({owner}) respondeu sem a versão da etiqueta"), json!({"servidor": owner}))
        }),
        // A dona responde 404 sem código quando não tem a rota: só ela, atualizando, grava a etiqueta.
        Err(PeerError::OldVersion) => Err(no(StatusCode::CONFLICT, "erro_grupo_dono_antigo",
            &format!("a máquina dona do grupo ({owner}) está numa versão sem etiqueta de grupo; atualize a máquina dona"), json!({"servidor": owner}))),
        Err(error) => Err(peer_refusal(owner, error)),
    }
}

/// `PUT /api/groups/{gid}/tag`: outra máquina do grupo troca a etiqueta na dona.
pub(super) async fn owner_put(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let m = match Machine::take(st, peer, req).await { Ok(m) => m, Err(r) => return r };
    let body = match m.body::<TagBody>() { Ok(body) => body, Err(r) => return r };
    let result = match body.tag() {
        Ok(tag) => super::federation::owner_tag(&m.st, &m.groups, &m.gid, tag.clone()).await.map(|version| json!({"tag": tag, "version": version})),
        Err(refused) => Err(refused),
    };
    m.answer(result)
}
