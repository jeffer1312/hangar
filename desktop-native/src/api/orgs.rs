//! Rotas `/api/orgs*` e `/api/sessions/{name}/org-*` no app desktop nativo.
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Api, Failure, PairLevel, SendBy};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrganizationProfile {
    pub account: String,
    #[serde(default)]
    pub display_name: Option<String>,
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
}

impl OrgMember {
    pub fn label(&self) -> String {
        match self.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => format!("{name} (@{})", self.account),
            None => format!("@{}", self.account),
        }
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
}

impl OrgSessionInvite {
    pub fn from_label(&self) -> String {
        match self.from_display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => format!("{name} (@{})", self.from_account),
            None => format!("@{}", self.from_account),
        }
    }

    pub fn to_label(&self) -> String {
        match self.to_display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => format!("{name} (@{})", self.to_account),
            None => format!("@{}", self.to_account),
        }
    }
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
        for org in &mut orgs {
            match self.server_read(&["orgs", &org.slug, "members"], &[], 15).await {
                Ok(members_raw) => match parse::<Vec<OrgMember>>(
                    members_raw.get("members").cloned().unwrap_or(Value::Array(Vec::new())),
                ) {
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
                },
                Err(err) => {
                    org.members_error = Some(org_failure_text(&err));
                }
            }
        }
        Ok(OrgsOverview {
            account: profile.account,
            display_name: profile.display_name,
            orgs,
        })
    }

    pub async fn org_profile_update(&self, display_name: Option<&str>) -> Result<Value, Failure> {
        self.server_send(Method::PUT, &["orgs", "profile"], Some(json!({"display_name": display_name})), 15).await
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
