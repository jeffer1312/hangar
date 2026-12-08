//! Rotas `/api/orgs*` e `/api/sessions/{name}/org-*` no app desktop nativo.
use hangar_api::session::display_name;
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::time::Duration;
use url::Url;

use super::{Api, Failure, PairLevel, SendBy};

/// Teto da foto pelo endereço do perfil: quem escolhe o endereço é o colega, e foto de perfil nenhuma precisa de mais.
const PHOTO_URL_MAX_BYTES: usize = 512 * 1024;
const PHOTO_URL_SECONDS: u64 = 15;

/// Cliente da foto de colega: sem redirecionamento, porque o salto poderia levar a `http` ou à rede local.
pub(super) fn photo_client() -> Result<Client, Failure> {
    Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(PHOTO_URL_SECONDS))
        .redirect(reqwest::redirect::Policy::none()).build().map_err(|_| Failure::local("network_error"))
}

/// Bytes da foto, lidos aos pedaços até o teto: resposta sem tamanho declarado não chega inteira à memória.
async fn fetch_photo(client: &Client, url: Url) -> Result<Vec<u8>, Failure> {
    let mut r = client.get(url).send().await.map_err(|_| Failure::transport(false))?;
    // Redirecionamento também cai aqui: o corpo de terceiro não é lido.
    if !r.status().is_success() {
        let status = r.status().as_u16();
        return Err(Failure { status: Some(status), detail: super::failure_detail(None, status), retry_after: None, uncertain: false, code: None });
    }
    if r.content_length().is_some_and(|n| n > PHOTO_URL_MAX_BYTES as u64) { return Err(Failure::local("photo_too_big")); }
    let mut body = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|_| Failure::transport(false))? {
        if body.len() + chunk.len() > PHOTO_URL_MAX_BYTES { return Err(Failure::local("photo_too_big")); }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrganizationProfile {
    pub account: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// 0 sem miniatura; só cresce, por isso serve de chave da foto guardada. Ausente = o Connect não
    /// aceita foto, e enviar falharia ou apagaria o nome.
    #[serde(default)]
    pub avatar_version: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrgMember {
    pub account: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub role: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub avatar_version: u64,
}

impl OrgMember {
    pub fn label(&self) -> String { person_label(self.display_name.as_deref(), &self.account) }
}

/// "Nome (@conta)", ou só "@conta" sem nome de exibição.
fn person_label(name: Option<&str>, account: &str) -> String {
    match display_name(name) {
        Some(name) => format!("{name} (@{account})"),
        None => format!("@{account}"),
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrgSummary {
    pub slug: String,
    pub name: String,
    pub role: String,
    #[serde(default)]
    pub member_count: u64,
    #[serde(default)]
    pub online_count: u64,
    #[serde(default)]
    pub members: Vec<OrgMember>,
    #[serde(skip)]
    pub members_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OrgsOverview {
    pub account: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    /// `None`: Connect sem suporte a foto.
    pub avatar_version: Option<u64>,
    pub orgs: Vec<OrgSummary>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrgJoinInvite {
    pub id: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub expires_at: f64,
    #[serde(default)]
    pub max_uses: u64,
    #[serde(default)]
    pub uses: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrgSessionInvite {
    pub id: String,
    pub org_slug: String,
    #[serde(default)]
    pub org_name: Option<String>,
    pub kind: String,
    pub from_account: String,
    #[serde(default)]
    pub from_display_name: Option<String>,
    pub to_account: String,
    #[serde(default)]
    pub to_display_name: Option<String>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub session_name: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub expires_at: f64,
    #[serde(default)]
    pub from_avatar_url: Option<String>,
    #[serde(default)]
    pub from_avatar_version: u64,
}

impl OrgSessionInvite {
    pub fn from_label(&self) -> String { person_label(self.from_display_name.as_deref(), &self.from_account) }

    pub fn to_label(&self) -> String { person_label(self.to_display_name.as_deref(), &self.to_account) }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct OrgInvitesInbox {
    #[serde(default)]
    pub received: Vec<OrgSessionInvite>,
    #[serde(default)]
    pub sent: Vec<OrgSessionInvite>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrgInviteSent {
    pub id: String,
    #[serde(default)]
    pub expires_at: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrgInviteLink {
    pub id: String,
    pub kind: String,
    pub link: String,
    #[serde(default)]
    pub level: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AcceptPairNewSession {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Clone, Debug)]
pub enum AcceptPairOutcome {
    Done { complete_pending: bool },
    Failed { error: Failure, created_session: Option<String> },
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))
}

impl Api {
    /// Carrega perfil, lista de empresas e os membros de cada empresa para a UI.
    pub async fn list_organizations(&self) -> Result<OrgsOverview, Failure> {
        let profile: OrganizationProfile = parse(self.server_read(&["orgs", "profile"], &[], 15).await?)?;
        let raw = self.server_read(&["orgs"], &[], 15).await?;
        let mut orgs: Vec<OrgSummary> = parse(raw.get("orgs").cloned().unwrap_or(Value::Array(Vec::new())))?;
        let lists = futures::future::join_all(orgs.iter().map(|org| self.org_members(&org.slug))).await;
        for (org, answer) in orgs.iter_mut().zip(lists) {
            match answer {
                Ok(mut members) => {
                    for m in &mut members {
                        m.is_self = m.account == profile.account;
                    }
                    org.members = members;
                    org.members_error = None;
                }
                Err(err) => {
                    org.members_error = Some(org_failure_text(&err));
                }
            }
        }
        Ok(OrgsOverview {
            account: profile.account,
            display_name: profile.display_name,
            avatar_url: profile.avatar_url,
            avatar_version: profile.avatar_version,
            orgs,
        })
    }

    /// Os membros de uma empresa, sem marcar quem sou eu.
    pub async fn org_members(&self, slug: &str) -> Result<Vec<OrgMember>, Failure> {
        let raw = self.server_read(&["orgs", slug, "members"], &[], 15).await?;
        parse(raw.get("members").cloned().unwrap_or(Value::Array(Vec::new())))
    }

    pub async fn org_profile_update(&self, display_name: Option<&str>) -> Result<Value, Failure> {
        self.server_send(Method::PUT, &["orgs", "profile"], Some(json!({"display_name": display_name})), 15).await
    }

    /// Envia a miniatura já reduzida pelo app; devolve a versão nova da foto.
    pub async fn org_profile_avatar_put(&self, content_type: &str, bytes: &[u8]) -> Result<u64, Failure> {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let body = json!({"content_type": content_type, "data_base64": data});
        let value = self.server_send(Method::PUT, &["orgs", "profile", "avatar"], Some(body), 30).await?;
        value.get("avatar_version").and_then(Value::as_u64).ok_or_else(|| Failure::local("invalid_response"))
    }

    pub async fn org_profile_avatar_delete(&self) -> Result<Value, Failure> {
        self.server_send(Method::DELETE, &["orgs", "profile", "avatar"], None, 15).await
    }

    /// Os bytes da miniatura de um membro; 404 = sem miniatura, 403 = fora da empresa.
    pub async fn org_member_avatar(&self, slug: &str, account: &str) -> Result<Vec<u8>, Failure> {
        use base64::Engine as _;
        let value = self.server_read(&["orgs", slug, "members", account, "avatar"], &[], 15).await?;
        let data = value.get("data_base64").and_then(Value::as_str).ok_or_else(|| Failure::local("invalid_response"))?;
        base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|_| Failure::local("invalid_response"))
    }

    /// A foto do endereço do perfil, baixada direto, sem a credencial do servidor; só `https`.
    pub async fn org_photo_url(&self, url: &str) -> Result<Vec<u8>, Failure> {
        let url = Url::parse(url).ok().filter(|u| u.scheme() == "https" && u.host_str().is_some())
            .ok_or_else(|| Failure::local("invalid_url"))?;
        fetch_photo(&self.photo, url).await
    }

    pub async fn org_create(&self, slug: &str, name: &str) -> Result<OrgSummary, Failure> {
        parse(self.server_send(Method::POST, &["orgs"], Some(json!({"slug": slug, "name": name})), 15).await?)
    }

    pub async fn org_join(&self, code: &str) -> Result<OrgSummary, Failure> {
        parse(self.server_send(Method::POST, &["orgs", "join"], Some(json!({"code": code})), 15).await?)
    }

    pub async fn org_update_member_role(&self, slug: &str, account: &str, role: &str) -> Result<Value, Failure> {
        self.server_send(Method::PATCH, &["orgs", slug, "members", account], Some(json!({"role": role})), 15).await
    }

    pub async fn org_remove_member(&self, slug: &str, account: &str) -> Result<Value, Failure> {
        self.server_send(Method::DELETE, &["orgs", slug, "members", account], None, 15).await
    }

    pub async fn org_join_invites(&self, slug: &str) -> Result<Vec<OrgJoinInvite>, Failure> {
        let value = self.server_read(&["orgs", slug, "join-invites"], &[], 15).await?;
        let invites = value.get("invites").cloned().unwrap_or(Value::Array(Vec::new()));
        parse(invites)
    }

    pub async fn org_create_join_invite(&self, slug: &str, max_uses: Option<u32>, ttl_days: Option<u32>) -> Result<OrgJoinInvite, Failure> {
        let mut body = json!({});
        if let Some(m) = max_uses { body["max_uses"] = json!(m); }
        if let Some(d) = ttl_days { body["ttl_days"] = json!(d); }
        parse(self.server_send(Method::POST, &["orgs", slug, "join-invites"], Some(body), 15).await?)
    }

    pub async fn org_revoke_join_invite(&self, slug: &str, id: &str) -> Result<Value, Failure> {
        self.server_send(Method::DELETE, &["orgs", slug, "join-invites", id], None, 15).await
    }

    pub async fn org_session_invites(&self) -> Result<OrgInvitesInbox, Failure> {
        parse(self.server_read(&["orgs", "invites"], &[], 15).await?)
    }

    pub async fn org_send_share(&self, session: &str, org_slug: &str, to_account: &str, note: Option<&str>) -> Result<OrgInviteSent, Failure> {
        let mut body = json!({"org": org_slug, "to_account": to_account});
        if let Some(note) = note.map(str::trim).filter(|s| !s.is_empty()) { body["note"] = json!(note); }
        parse(self.server_send(Method::POST, &["sessions", session, "org-share"], Some(body), 220).await?)
    }

    pub async fn org_send_pair(&self, session: &str, org_slug: &str, to_account: &str, level: PairLevel, note: Option<&str>) -> Result<OrgInviteSent, Failure> {
        let level = match level { PairLevel::Full => "full", PairLevel::View => "view" };
        let mut body = json!({"org": org_slug, "to_account": to_account, "level": level});
        if let Some(note) = note.map(str::trim).filter(|s| !s.is_empty()) { body["note"] = json!(note); }
        parse(self.server_send(Method::POST, &["sessions", session, "org-pair"], Some(body), 220).await?)
    }

    pub async fn org_invite_link(&self, id: &str) -> Result<OrgInviteLink, Failure> {
        parse(self.server_read(&["orgs", "invites", id, "link"], &[], 15).await?)
    }

    pub async fn org_invite_complete(&self, id: &str) -> Result<Value, Failure> {
        self.server_send(Method::POST, &["orgs", "invites", id, "complete"], None, 15).await
    }

    pub async fn org_invite_decline(&self, id: &str) -> Result<Value, Failure> {
        self.server_send(Method::POST, &["orgs", "invites", id, "decline"], None, 15).await
    }

    pub async fn org_invite_revoke_local(&self, id: &str) -> Result<bool, Failure> {
        let value = self.server_send(Method::POST, &["orgs", "invites", id, "revoke-local"], None, 8).await?;
        Ok(value.get("found").and_then(Value::as_bool).unwrap_or(false))
    }

    pub async fn org_invite_cancel(&self, id: &str) -> Result<Value, Failure> {
        self.server_send(Method::DELETE, &["orgs", "invites", id], None, 15).await
    }

    pub async fn org_accept_pair(
        &self,
        id: &str,
        session: Option<&str>,
        new_session: Option<AcceptPairNewSession>,
        level: PairLevel,
    ) -> AcceptPairOutcome {
        let level = match level { PairLevel::Full => "full", PairLevel::View => "view" };
        let mut body = json!({"level": level});
        if let Some(s) = session { body["session"] = json!(s); }
        if let Some(ns) = new_session { body["new_session"] = json!(ns); }
        let url = self.server_url(&["orgs", "invites", id, "accept-pair"], &[]);
        let resp = match self.client.post(url).json(&body).timeout(std::time::Duration::from_secs(90)).send_by(self).await {
            Ok(r) => r,
            Err(e) => return AcceptPairOutcome::Failed { error: Failure::lost("POST", &e, true), created_session: None },
        };
        let status = resp.status().as_u16();
        if resp.status().is_success() {
            let complete_pending = match resp.json::<Value>().await {
                Ok(value) => value.get("complete_pending").and_then(Value::as_bool).unwrap_or(false),
                Err(_) => true,
            };
            return AcceptPairOutcome::Done { complete_pending };
        }
        let raw = resp.json::<Value>().await.ok();
        let created_session = raw
            .as_ref()
            .and_then(|v| v.get("detail"))
            .and_then(|d| d.get("params"))
            .and_then(|p| p.get("created_session"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let code = super::envelope_code(raw.as_ref());
        let detail = super::failure_detail(raw, status).chars().take(500).collect();
        AcceptPairOutcome::Failed {
            error: Failure { status: Some(status), detail, retry_after: None, uncertain: false, code },
            created_session,
        }
    }
}

/// Recusa do envio da foto: 413 e 422 têm frase própria, mesmo sem código no corpo.
pub fn avatar_failure_text(error: &Failure) -> String {
    match error.status {
        Some(413) => crate::i18n::tr_shared("company_photo_too_big", &[]),
        Some(422) => crate::i18n::tr_shared("company_photo_bad_type", &[]),
        _ => org_failure_text(error),
    }
}

/// Traduz códigos de erro de Empresa para a mensagem do dicionário compartilhado.
pub fn org_failure_text(error: &Failure) -> String {
    match error.code.as_deref() {
        Some("erro_org_ja_existe") => crate::i18n::tr_shared("company_error_org_taken", &[]),
        Some("erro_org_ultimo_admin") => crate::i18n::tr_shared("company_error_last_admin", &[]),
        Some("erro_org_ja_membro") => crate::i18n::tr_shared("company_error_already_member", &[]),
        Some("erro_org_convite_vencido") => crate::i18n::tr_shared("company_error_invite_expired", &[]),
        _ => crate::app::Hangar::failure(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn photo_fields_default_when_the_server_does_not_send_them() {
        let member: OrgMember = serde_json::from_value(json!({"account": "ana", "role": "member"})).unwrap();
        assert_eq!((member.avatar_url, member.avatar_version), (None, 0));
        let member: OrgMember = serde_json::from_value(json!({
            "account": "ana", "role": "member", "avatar_url": "https://x/a.png", "avatar_version": 3,
        })).unwrap();
        assert_eq!((member.avatar_url.as_deref(), member.avatar_version), (Some("https://x/a.png"), 3));
        let invite: OrgSessionInvite = serde_json::from_value(json!({
            "id": "i", "org_slug": "acme", "kind": "share", "from_account": "bia", "to_account": "ana",
            "from_avatar_url": "https://x/b.png", "from_avatar_version": 2,
        })).unwrap();
        assert_eq!((invite.from_avatar_url.as_deref(), invite.from_avatar_version), (Some("https://x/b.png"), 2));
        let profile: OrganizationProfile = serde_json::from_value(json!({"account": "ana"})).unwrap();
        assert_eq!((profile.avatar_url, profile.avatar_version), (None, None), "Connect sem foto");
        let profile: OrganizationProfile = serde_json::from_value(json!({"account": "ana", "avatar_url": null, "avatar_version": 0})).unwrap();
        assert_eq!((profile.avatar_url, profile.avatar_version), (None, Some(0)));
    }

    #[test]
    fn too_big_and_wrong_type_have_their_own_text_even_without_a_code() {
        let refused = |status| Failure { status: Some(status), detail: String::new(), retry_after: None, uncertain: false, code: None };
        assert_eq!(avatar_failure_text(&refused(413)), crate::i18n::tr_shared("company_photo_too_big", &[]));
        assert_eq!(avatar_failure_text(&refused(422)), crate::i18n::tr_shared("company_photo_bad_type", &[]));
    }

    #[tokio::test]
    async fn photo_by_address_stops_at_the_cap_and_never_follows_a_redirect() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = asked.clone();
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut stream = BufReader::new(stream);
                let mut first = String::new();
                stream.read_line(&mut first).await.unwrap();
                loop {
                    let mut line = String::new();
                    if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" { break; }
                }
                let path = first.split_whitespace().nth(1).unwrap().to_owned();
                seen.lock().unwrap().push(path.clone());
                let big = vec![b'x'; PHOTO_URL_MAX_BYTES + 1];
                let reply = match path.as_str() {
                    "/small.png" => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nPNG\0".to_vec(),
                    "/moved.png" => format!("HTTP/1.1 302 Found\r\nLocation: http://{address}/small.png\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes(),
                    "/declared.png" => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", big.len()).into_bytes(),
                    // Sem tamanho declarado: o corpo vai até a conexão fechar.
                    _ => [b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(), &big].concat(),
                };
                let _ = stream.write_all(&reply).await;
            }
        });
        let client = photo_client().unwrap();
        let url = |path: &str| Url::parse(&format!("http://{address}{path}")).unwrap();
        assert_eq!(fetch_photo(&client, url("/small.png")).await.unwrap(), b"PNG\0");
        assert_eq!(fetch_photo(&client, url("/moved.png")).await.unwrap_err().status, Some(302));
        assert_eq!(fetch_photo(&client, url("/declared.png")).await.unwrap_err().detail, "photo_too_big");
        assert_eq!(fetch_photo(&client, url("/streamed.png")).await.unwrap_err().detail, "photo_too_big");
        // O destino do 302 só foi pedido pela primeira chamada.
        assert_eq!(asked.lock().unwrap().iter().filter(|p| *p == "/small.png").count(), 1);
        // Endereço que não é https nem sai daqui.
        let api = Api::new(&format!("http://{address}"), "fixture-owner").unwrap();
        assert_eq!(api.org_photo_url(&format!("http://{address}/small.png")).await.unwrap_err().detail, "invalid_url");
        assert_eq!(asked.lock().unwrap().len(), 4);
        server.abort();
    }
}
