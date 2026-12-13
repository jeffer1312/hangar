use std::collections::BTreeMap;

use hangar_connect::config::valid_label;
use hangar_memory::Error;
use hangar_org::normalize_slug;

use super::valid_address;
use crate::routes::AppState;

#[cfg(not(test))]
use hangar_connect::state::{machine_session, service_client};
#[cfg(not(test))]
use hangar_connect_client::{AccountSession, ConnectClient, ReqwestTransport};

#[derive(Clone)]
pub(in crate::memory::team) struct Directory {
    pub(in crate::memory::team) account: String,
    pub(in crate::memory::team) org: String,
    pub(in crate::memory::team) members: Vec<String>,
    pub(in crate::memory::team) memberships: BTreeMap<String, String>,
    pub(in crate::memory::team) address: String,
}

impl Directory {
    fn checked(mut self, org: &str) -> Result<Self, Error> {
        if self.org != org
            || !valid_address(&self.address, &self.account)
            || !self.members.contains(&self.account)
            || self
                .members
                .iter()
                .any(|name| !valid_label(name) || name.contains("--"))
        {
            return Err(Error::UnknownProject);
        }
        self.members.sort_unstable();
        self.members.dedup();
        if !self.members.iter().eq(self.memberships.keys())
            || self.memberships.values().any(|id| !super::valid_hash(id))
        {
            return Err(Error::UnknownProject);
        }
        Ok(self)
    }
}

#[cfg(not(test))]
struct Connected {
    account: String,
    address: String,
    client: ConnectClient<ReqwestTransport>,
    session: AccountSession,
}

#[cfg(not(test))]
fn denied(error: hangar_connect_client::Error) -> Error {
    match error.status() {
        Some(401 | 403 | 404) => Error::UnknownProject,
        _ => Error::Unavailable,
    }
}

// Perfil, host e diretório precisam vir da mesma credencial, inclusive durante a troca de conta.
#[cfg(not(test))]
async fn connected(st: &AppState) -> Result<Connected, Error> {
    let linked = st
        .connect_supervisor
        .read_linked()
        .await
        .map_err(|_| Error::Unavailable)?
        .ok_or(Error::UnknownProject)?;
    let address = format!("https://{}", linked.guest_host);
    if !valid_address(&address, &linked.account) {
        return Err(Error::UnknownProject);
    }
    let session = machine_session(&linked).map_err(|_| Error::Unavailable)?;
    let client = service_client(super::DIRECTORY_WAIT).ok_or(Error::Unavailable)?;
    let profile = client.get_profile(&session).await.map_err(denied)?;
    if linked.account != profile.account {
        return Err(Error::UnknownProject);
    }
    Ok(Connected {
        account: profile.account,
        address,
        client,
        session,
    })
}

pub(in crate::memory::team) async fn orgs(st: &AppState) -> Result<Vec<(String, String)>, Error> {
    #[cfg(test)]
    {
        let slug = st.team_transport.simulation()?.directory.org;
        Ok(vec![(slug.clone(), slug)])
    }
    #[cfg(not(test))]
    {
        let connection = connected(st).await?;
        let orgs = connection
            .client
            .list_orgs(&connection.session)
            .await
            .map_err(denied)?;
        Ok(orgs.into_iter().map(|org| (org.slug, org.name)).collect())
    }
}

pub(in crate::memory::team) async fn directory(
    st: &AppState,
    org: &str,
) -> Result<Directory, Error> {
    if normalize_slug(org).as_deref() != Ok(org) {
        return Err(Error::Invalid);
    }
    #[cfg(test)]
    let result = {
        let directory = st.team_transport.simulation()?.directory;
        let pause = st.team_transport.pause_directory.lock().unwrap().take();
        if let Some((started, resume)) = pause {
            started.send(()).unwrap();
            resume.await.unwrap();
        }
        directory
    };
    #[cfg(not(test))]
    let result = {
        let connection = connected(st).await?;
        let memberships = connection
            .client
            .list_org_memberships(&connection.session, org)
            .await
            .map_err(denied)?;
        Directory {
            account: connection.account,
            address: connection.address,
            org: org.to_owned(),
            members: memberships.keys().cloned().collect(),
            memberships,
        }
    };
    result.checked(org)
}

pub(in crate::memory::team) async fn open(st: &AppState) -> Result<String, Error> {
    #[cfg(test)]
    {
        Ok(st.team_transport.simulation()?.directory.address)
    }
    #[cfg(not(test))]
    {
        let connection = connected(st).await?;
        let supervisor = st
            .share
            .as_ref()
            .and_then(|share| share.connect.clone())
            .ok_or(Error::Unavailable)?;
        let deadline = tokio::time::Instant::now() + super::LIFETIME;
        let host = connection
            .address
            .strip_prefix("https://")
            .ok_or(Error::Invalid)?
            .to_owned();
        // Uma publicação já iniciada precisa concluir a troca mesmo se o cliente desconectar.
        let linked =
            tokio::spawn(async move { supervisor.publish_guest_until(deadline, &host).await })
                .await
                .map_err(|_| Error::Unavailable)?
                .map_err(|_| Error::Unavailable)?;
        Ok(format!("https://{}", linked.guest_host))
    }
}
