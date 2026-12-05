//! Empresas (organizações), membros com visibilidade mínima e caixa efêmera de convites de sessão (C1).
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account::{AccountSession, auth};
use crate::client::{ConnectClient, segment};
use crate::error::{Code, Error, fail};
use crate::transport::{Method, Transport};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgProfile {
    pub account: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgSummary {
    pub slug: String,
    pub name: String,
    pub role: String,
    pub member_count: u64,
    pub online_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgInfo {
    pub slug: String,
    pub name: String,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgMember {
    pub account: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub role: String,
    pub online: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgMembersResponse {
    pub org: OrgInfo,
    pub members: Vec<OrgMember>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrgJoinInvite {
    pub id: String,
    pub code: String,
    pub url: String,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub uses: u64,
    pub max_uses: u64,
    pub expires_at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrgSessionInvite {
    pub id: String,
    pub org_slug: String,
    pub org_name: String,
    pub from_account: String,
    #[serde(default)]
    pub from_display_name: Option<String>,
    pub to_account: String,
    #[serde(default)]
    pub to_display_name: Option<String>,
    pub kind: String,
    pub session_name: String,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    pub created_at: f64,
    pub expires_at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrgSessionInvitesResponse {
    pub received: Vec<OrgSessionInvite>,
    pub sent: Vec<OrgSessionInvite>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreatedOrgSessionInvite {
    pub id: String,
    pub expires_at: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgSessionInviteLink {
    pub id: String,
    pub org_slug: String,
    pub kind: String,
    pub link: String,
    pub from_account: String,
    #[serde(default)]
    pub from_display_name: Option<String>,
    pub session_name: String,
    #[serde(default)]
    pub level: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NewOrgSessionInvite<'a> {
    pub to_account: &'a str,
    pub kind: &'a str,
    pub session_name: &'a str,
    pub link: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'a str>,
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|_| fail(Code::ConnectResponseInvalid))
}

impl<T: Transport> ConnectClient<T> {
    pub async fn get_profile(&self, session: &AccountSession) -> Result<OrgProfile, Error> {
        let value = self.call(&session.service_url, "/v1/profile", Method::Get, None, auth(session)).await?;
        decode(value)
    }

    pub async fn update_profile(&self, session: &AccountSession, display_name: Option<&str>) -> Result<OrgProfile, Error> {
        let value = self
            .call(&session.service_url, "/v1/profile", Method::Put, Some(json!({ "display_name": display_name })), auth(session))
            .await?;
        decode(value)
    }

    pub async fn list_orgs(&self, session: &AccountSession) -> Result<Vec<OrgSummary>, Error> {
        #[derive(Deserialize)]
        struct Resp { orgs: Vec<OrgSummary> }
        let value = self.call(&session.service_url, "/v1/orgs", Method::Get, None, auth(session)).await?;
        Ok(decode::<Resp>(value)?.orgs)
    }

    pub async fn create_org(&self, session: &AccountSession, slug: &str, name: &str) -> Result<OrgInfo, Error> {
        let value = self
            .call(&session.service_url, "/v1/orgs", Method::Post, Some(json!({ "slug": slug, "name": name })), auth(session))
            .await?;
        decode(value)
    }

    pub async fn list_org_members(&self, session: &AccountSession, slug: &str) -> Result<OrgMembersResponse, Error> {
        let path = format!("/v1/orgs/{}/members", segment(slug));
        let value = self.call(&session.service_url, &path, Method::Get, None, auth(session)).await?;
        decode(value)
    }

    pub async fn update_org_member_role(&self, session: &AccountSession, slug: &str, account: &str, role: &str) -> Result<(), Error> {
        let path = format!("/v1/orgs/{}/members/{}", segment(slug), segment(account));
        self.call(&session.service_url, &path, Method::Patch, Some(json!({ "role": role })), auth(session)).await?;
        Ok(())
    }

    pub async fn remove_org_member(&self, session: &AccountSession, slug: &str, account: &str) -> Result<(), Error> {
        let path = format!("/v1/orgs/{}/members/{}", segment(slug), segment(account));
        self.call(&session.service_url, &path, Method::Delete, None, auth(session)).await?;
        Ok(())
    }

    pub async fn list_org_join_invites(&self, session: &AccountSession, slug: &str) -> Result<Vec<OrgJoinInvite>, Error> {
        #[derive(Deserialize)]
        struct Resp { invites: Vec<OrgJoinInvite> }
        let path = format!("/v1/orgs/{}/join-invites", segment(slug));
        let value = self.call(&session.service_url, &path, Method::Get, None, auth(session)).await?;
        Ok(decode::<Resp>(value)?.invites)
    }

    pub async fn create_org_join_invite(&self, session: &AccountSession, slug: &str, max_uses: Option<u32>, ttl_days: Option<u32>) -> Result<OrgJoinInvite, Error> {
        let path = format!("/v1/orgs/{}/join-invites", segment(slug));
        let body = json!({ "max_uses": max_uses, "ttl_days": ttl_days });
        let value = self.call(&session.service_url, &path, Method::Post, Some(body), auth(session)).await?;
        decode(value)
    }

    pub async fn revoke_org_join_invite(&self, session: &AccountSession, slug: &str, id: &str) -> Result<(), Error> {
        let path = format!("/v1/orgs/{}/join-invites/{}", segment(slug), segment(id));
        self.call(&session.service_url, &path, Method::Delete, None, auth(session)).await?;
        Ok(())
    }

    pub async fn join_org(&self, session: &AccountSession, code: &str) -> Result<OrgInfo, Error> {
        let value = self
            .call(&session.service_url, "/v1/orgs/join", Method::Post, Some(json!({ "code": code })), auth(session))
            .await?;
        decode(value)
    }

    pub async fn create_org_session_invite(
        &self,
        session: &AccountSession,
        slug: &str,
        invite: &NewOrgSessionInvite<'_>,
    ) -> Result<CreatedOrgSessionInvite, Error> {
        let path = format!("/v1/orgs/{}/session-invites", segment(slug));
        let body = serde_json::to_value(invite).map_err(|_| fail(Code::ConnectRequestFailed))?;
        let value = self.call(&session.service_url, &path, Method::Post, Some(body), auth(session)).await?;
        decode(value)
    }

    pub async fn list_org_session_invites(&self, session: &AccountSession) -> Result<OrgSessionInvitesResponse, Error> {
        let value = self.call(&session.service_url, "/v1/org-invites", Method::Get, None, auth(session)).await?;
        decode(value)
    }

    pub async fn get_org_session_invite_link(&self, session: &AccountSession, id: &str) -> Result<OrgSessionInviteLink, Error> {
        let path = format!("/v1/org-invites/{}/link", segment(id));
        let value = self.call(&session.service_url, &path, Method::Get, None, auth(session)).await?;
        decode(value)
    }

    pub async fn complete_org_session_invite(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        let path = format!("/v1/org-invites/{}/complete", segment(id));
        self.call(&session.service_url, &path, Method::Post, None, auth(session)).await?;
        Ok(())
    }

    pub async fn decline_org_session_invite(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        let path = format!("/v1/org-invites/{}/decline", segment(id));
        self.call(&session.service_url, &path, Method::Post, None, auth(session)).await?;
        Ok(())
    }

    pub async fn cancel_org_session_invite(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        let path = format!("/v1/org-invites/{}", segment(id));
        self.call(&session.service_url, &path, Method::Delete, None, auth(session)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, body, json as fake_json, route};

    fn session() -> AccountSession {
        AccountSession { service_url: "https://connect.hangar.dev.br".into(), token: "tok".into(), device: None }
    }

    #[tokio::test]
    async fn orgs_routes_and_error_codes_match_c1() {
        let fake = Fake::new(|req| match route(req).as_str() {
            "GET connect.hangar.dev.br/v1/profile" => fake_json(200, json!({"account": "waldir", "display_name": "Waldir Jr."})),
            "PATCH connect.hangar.dev.br/v1/orgs/promedico/members/jeff" => {
                assert_eq!(body(req)["role"], "admin");
                fake_json(409, json!({"error": "last", "reason": "last_admin"}))
            }
            "GET connect.hangar.dev.br/v1/org-invites/abc/link" => fake_json(200, json!({
                "id": "abc", "org_slug": "promedico", "kind": "pair",
                "link": "https://casa--guest.waldir.hangar.dev.br/par/xyz",
                "from_account": "waldir", "from_display_name": "Waldir Jr.",
                "session_name": "api", "level": "view"
            })),
            "POST connect.hangar.dev.br/v1/org-invites/abc/complete" => fake_json(200, json!({"ok": true})),
            other => panic!("unexpected route: {other}"),
        });
        let client = ConnectClient::new(fake);
        let s = session();

        let p = client.get_profile(&s).await.unwrap();
        assert_eq!(p.display_name.as_deref(), Some("Waldir Jr."));

        let err = client.update_org_member_role(&s, "promedico", "jeff", "admin").await.unwrap_err();
        assert_eq!(err.code(), Code::ConnectLastAdmin);
        assert_eq!(err.status(), Some(409));

        let link = client.get_org_session_invite_link(&s, "abc").await.unwrap();
        assert_eq!(link.link, "https://casa--guest.waldir.hangar.dev.br/par/xyz");
        client.complete_org_session_invite(&s, "abc").await.unwrap();
    }
}
