//! Empresas (organizações), membros com visibilidade mínima e caixa efêmera de convites de sessão.
use std::collections::{BTreeMap, BTreeSet};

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
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// 0 sem miniatura; ausente = Connect sem foto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_version: Option<u64>,
}

/// Mudança do perfil: campo ausente (`None`) não vai ao Connect e mantém o valor; `Some(None)` vai
/// como `null` e apaga.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OrgProfilePatch<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<Option<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<Option<&'a str>>,
}

/// Miniatura guardada no Connect, em base64.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgAvatar {
    pub content_type: String,
    pub data_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgAvatarSaved {
    pub account: String,
    pub avatar_version: u64,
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
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub avatar_version: u64,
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
    #[serde(default)]
    pub from_avatar_url: Option<String>,
    #[serde(default)]
    pub from_avatar_version: u64,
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

impl<T: Transport> ConnectClient<T> {
    pub async fn get_profile(&self, session: &AccountSession) -> Result<OrgProfile, Error> {
        let value = self.call(&session.service_url, "/v1/profile", Method::Get, None, auth(session)).await?;
        decode(value)
    }

    pub async fn update_profile(&self, session: &AccountSession, patch: &OrgProfilePatch<'_>) -> Result<OrgProfile, Error> {
        let body = serde_json::to_value(patch).map_err(|_| fail(Code::ConnectRequestFailed))?;
        let value = self.call(&session.service_url, "/v1/profile", Method::Put, Some(body), auth(session)).await?;
        decode(value)
    }

    /// O Connect confere o tipo pelos bytes (422) e o tamanho (413, com ou sem `reason`).
    pub async fn put_profile_avatar(&self, session: &AccountSession, content_type: &str, data_base64: &str) -> Result<OrgAvatarSaved, Error> {
        let body = json!({ "content_type": content_type, "data_base64": data_base64 });
        let value = self.call(&session.service_url, "/v1/profile/avatar", Method::Put, Some(body), auth(session)).await?;
        decode(value)
    }

    pub async fn delete_profile_avatar(&self, session: &AccountSession) -> Result<(), Error> {
        self.call(&session.service_url, "/v1/profile/avatar", Method::Delete, None, auth(session)).await?;
        Ok(())
    }

    /// 403: quem pede não é da empresa; 404: sem miniatura ou alvo fora dela.
    pub async fn get_member_avatar(&self, session: &AccountSession, slug: &str, account: &str) -> Result<OrgAvatar, Error> {
        let path = format!("/v1/orgs/{}/members/{}/avatar", segment(slug), segment(account));
        let value = self.call(&session.service_url, &path, Method::Get, None, auth(session)).await?;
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

    /// O vínculo muda quando a pessoa sai da empresa e entra de novo.
    ///
    /// # Errors
    /// Recusa respostas antigas, incompletas ou ambíguas, além de falhas do Connect.
    pub async fn list_org_memberships(&self, session: &AccountSession, slug: &str) -> Result<BTreeMap<String, String>, Error> {
        // O diretório comum continua sem estes identificadores, inclusive ao serializar para os apps.
        #[derive(Deserialize)]
        struct Membership {
            account: String,
            membership_id: String,
        }
        #[derive(Deserialize)]
        struct Response {
            org: OrgInfo,
            members: Vec<Membership>,
        }

        let path = format!("/v1/orgs/{}/members?membership=1", segment(slug));
        let body = self.call(&session.service_url, &path, Method::Get, None, auth(session)).await?;
        let response: Response = decode(body)?;
        if response.org.slug != slug {
            return Err(fail(Code::ConnectResponseInvalid));
        }
        let mut memberships = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for member in response.members {
            let id = member.membership_id;
            if member.account.is_empty() || id.len() != 64
                || !id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || !ids.insert(id.clone()) || memberships.insert(member.account, id).is_some()
            {
                return Err(fail(Code::ConnectResponseInvalid));
            }
        }
        Ok(memberships)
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

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|_| fail(Code::ConnectResponseInvalid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, body, json as fake_json, route};

    fn session() -> AccountSession {
        AccountSession { service_url: "https://connect.hangar.dev.br".into(), token: "tok".into(), name: None, device: None }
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

    #[tokio::test]
    async fn team_memberships_are_requested_separately_and_never_enter_the_public_directory() {
        let fake = Fake::new(|req| {
            assert_eq!(route(req), "GET connect.hangar.dev.br/v1/orgs/equipe/members");
            fake_json(200, json!({
                "org":{"slug":"equipe","name":"Equipe","role":"member"},
                "members":[{"account":"ana","role":"member","online":true,"membership_id":"a".repeat(64)}]
            }))
        });
        let client = ConnectClient::new(fake);
        let ids = client.list_org_memberships(&session(), "equipe").await.unwrap();
        assert_eq!(ids["ana"], "a".repeat(64));
        let public = client.list_org_members(&session(), "equipe").await.unwrap();
        let body = serde_json::to_value(public).unwrap();
        assert_eq!(body["members"][0]["account"], "ana");
        assert!(body["members"][0].get("membership_id").is_none());
        let calls = client.transport.calls();
        assert!(calls[0].url.ends_with("/members?membership=1"));
        assert!(calls[1].url.ends_with("/members"));
    }

    #[tokio::test]
    async fn team_memberships_reject_missing_malformed_or_ambiguous_identifiers() {
        for members in [
            json!([{"account":"ana"}]),
            json!([{"account":"ana","membership_id":"A".repeat(64)}]),
            json!([{"account":"ana","membership_id":"a".repeat(63)}]),
            json!([{"account":"ana","membership_id":"a".repeat(64)},{"account":"ana","membership_id":"b".repeat(64)}]),
            json!([{"account":"ana","membership_id":"a".repeat(64)},{"account":"bia","membership_id":"a".repeat(64)}]),
        ] {
            let fake = Fake::new(move |_| fake_json(200, json!({
                "org":{"slug":"equipe","name":"Equipe","role":"member"},
                "members":members
            })));
            let error = ConnectClient::new(fake).list_org_memberships(&session(), "equipe").await.unwrap_err();
            assert_eq!(error.code(), Code::ConnectResponseInvalid);
        }
    }

    #[tokio::test]
    async fn profile_patch_sends_only_the_fields_it_has() {
        let fake = Fake::new(|req| match route(req).as_str() {
            "PUT connect.hangar.dev.br/v1/profile" => fake_json(200, json!({"account": "ana", "display_name": null})),
            other => panic!("unexpected route: {other}"),
        });
        let client = ConnectClient::new(fake);
        let s = session();

        let only_url = OrgProfilePatch { avatar_url: Some(Some("https://x.test/ana.png")), ..Default::default() };
        let profile = client.update_profile(&s, &only_url).await.unwrap();
        assert_eq!((profile.avatar_url, profile.avatar_version), (None, None), "Connect antigo sem os campos da foto");
        client.update_profile(&s, &OrgProfilePatch { display_name: Some(None), ..Default::default() }).await.unwrap();
        client.update_profile(&s, &OrgProfilePatch::default()).await.unwrap();

        let bodies: Vec<Value> = client.transport.calls().iter().map(body).collect();
        assert_eq!(bodies[0], json!({"avatar_url": "https://x.test/ana.png"}), "ausente não vai: o Connect manteria só se não viesse");
        assert_eq!(bodies[1], json!({"display_name": null}), "null apaga");
        assert_eq!(bodies[2], json!({}));
    }

    #[tokio::test]
    async fn avatar_routes_follow_the_service_contract() {
        let fake = Fake::new(|req| match route(req).as_str() {
            "PUT connect.hangar.dev.br/v1/profile/avatar" => match body(req)["data_base64"].as_str() {
                Some("grande") => fake_json(413, json!({"error": "too large", "reason": "avatar_too_large"})),
                Some("tipo") => fake_json(422, json!({"error": "type mismatch", "reason": null})),
                _ => {
                    assert_eq!(body(req)["content_type"], "image/png");
                    fake_json(200, json!({"account": "ana", "avatar_version": 4}))
                }
            },
            "DELETE connect.hangar.dev.br/v1/profile/avatar" => fake_json(200, json!({"ok": true})),
            "GET connect.hangar.dev.br/v1/orgs/acme/members/bia/avatar" => {
                fake_json(200, json!({"content_type": "image/webp", "data_base64": "UklGRg=="}))
            }
            "GET connect.hangar.dev.br/v1/orgs/acme/members/zed/avatar" => fake_json(404, json!({"error": "not found", "reason": null})),
            other => panic!("unexpected route: {other}"),
        });
        let client = ConnectClient::new(fake);
        let s = session();

        let saved = client.put_profile_avatar(&s, "image/png", "iVBORw0KGgo=").await.unwrap();
        assert_eq!(saved, OrgAvatarSaved { account: "ana".into(), avatar_version: 4 });
        assert_eq!(client.put_profile_avatar(&s, "image/png", "grande").await.unwrap_err().status(), Some(413));
        assert_eq!(client.put_profile_avatar(&s, "image/png", "tipo").await.unwrap_err().status(), Some(422));
        client.delete_profile_avatar(&s).await.unwrap();
        let avatar = client.get_member_avatar(&s, "acme", "bia").await.unwrap();
        assert_eq!(avatar, OrgAvatar { content_type: "image/webp".into(), data_base64: "UklGRg==".into() });
        let missing = client.get_member_avatar(&s, "acme", "zed").await.unwrap_err();
        assert_eq!((missing.status(), missing.from_service()), (Some(404), true));
    }

    #[test]
    fn photo_fields_of_members_and_invites_default_to_none_and_zero() {
        let member: OrgMember = serde_json::from_value(json!({"account": "bia", "role": "member", "online": true})).unwrap();
        assert_eq!((member.avatar_url, member.avatar_version), (None, 0));
        let invite: OrgSessionInvite = serde_json::from_value(json!({
            "id": "i", "org_slug": "acme", "org_name": "Acme", "from_account": "bia", "to_account": "ana",
            "kind": "share", "session_name": "api", "created_at": 1.0, "expires_at": 2.0,
            "from_avatar_url": "https://x.test/bia.png", "from_avatar_version": 2,
        })).unwrap();
        assert_eq!((invite.from_avatar_url.as_deref(), invite.from_avatar_version), (Some("https://x.test/bia.png"), 2));
        let read: OrgProfile = serde_json::from_value(json!({"account": "ana", "avatar_url": null, "avatar_version": 0})).unwrap();
        assert_eq!((read.avatar_url, read.avatar_version), (None, Some(0)), "Connect com foto e sem miniatura");
        let old = OrgProfile { account: "ana".into(), display_name: None, avatar_url: None, avatar_version: None };
        assert_eq!(serde_json::to_value(&old).unwrap(), json!({"account": "ana", "display_name": null, "avatar_url": null}),
            "Connect sem foto: avatar_version não sai");
        let new = OrgProfile { avatar_version: Some(0), ..old };
        assert_eq!(serde_json::to_value(new).unwrap(), json!({"account": "ana", "display_name": null, "avatar_url": null, "avatar_version": 0}));
    }
}
