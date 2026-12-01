//! Arquivos de grupo em `.hangar-pair`. O sidecar é o formato de hoje (Python, hook e lista leem);
//! `fed` só existe em grupo entre máquinas e é ignorado por quem não o conhece.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const PROTOCOL: u32 = 1;

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fed { pub owner: String, pub local: bool, pub version: u64 }

/// Etiqueta do grupo: texto curto e chave de cor (`tags::Color`), nunca valor de cor. Fica fora do
/// `GroupRecord`, que a versão antiga lê com `deny_unknown_fields`: mora nos sidecars e, na dona de um
/// grupo entre máquinas, em `groups/<gid>.tag`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupTag {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

impl GroupTag {
    /// Texto vazio vale como ausente; sem texto nem cor, não há etiqueta.
    pub fn normalized(self) -> Option<GroupTag> {
        let keep = |v: Option<String>| v.filter(|s| !s.is_empty());
        let tag = GroupTag { label: keep(self.label), color: keep(self.color) };
        (tag.label.is_some() || tag.color.is_some()).then_some(tag)
    }

    /// Leitura tolerante: formato torto vale como sem etiqueta, e vai ao log.
    pub fn from_value(value: &Value) -> Option<GroupTag> {
        if value.is_null() { return None; }
        match serde_json::from_value::<GroupTag>(value.clone()) {
            Ok(tag) => tag.normalized(),
            Err(error) => {
                tracing::warn!(code = "groups_tag_unreadable", error = &error as &dyn std::error::Error, "groups: etiqueta do grupo ilegível no sidecar, tratada como sem etiqueta");
                None
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Sidecar {
    pub peers: Vec<String>,
    /// `None` = `null` no arquivo; a lista mostra `pair_task: null` nesse caso, como o Python.
    pub task: Option<String>,
    pub gid: String,
    pub harness: BTreeMap<String, String>,
    pub orq: bool,
    pub fed: Option<Fed>,
    /// A sessão que criou esta e a ligou ao grupo. Só vale enquanto estiver em `peers`.
    pub linked_by: Option<String>,
    /// A sessão que formou o grupo (`--pair`/`--link`): a principal da aba no app. Só vale enquanto
    /// for o próprio dono do sidecar ou estiver em `peers`.
    pub lead: Option<String>,
    /// Filhas ligadas a esta sessão, vistas daqui, num grupo entre máquinas: a de outra máquina não está
    /// nas linhas daqui, e o pai com ela não adormece. Só vale o que estiver em `peers`.
    pub linked_children: Vec<String>,
    /// Etiqueta do grupo, igual em todos os membros daqui com o mesmo `gid`.
    pub tag: Option<GroupTag>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member { pub server: String, pub name: String, #[serde(default)] pub provider: String }

impl Member {
    pub fn new(server: &str, name: &str, provider: &str) -> Member { Member { server: server.into(), name: name.into(), provider: provider.into() } }

    /// `srv::nome` vira membro de `srv`; nome cru é de `me`.
    pub fn parse(me: &str, raw: &str) -> Member {
        match raw.split_once("::") { Some((srv, name)) => Member::new(srv, name, ""), None => Member::new(me, raw, "") }
    }

    /// Como aparece para a máquina `me`: nome cru se é dela, `srv::nome` se não.
    pub fn view(&self, me: &str) -> String { if self.server == me { self.name.clone() } else { self.key() } }

    pub fn key(&self) -> String { format!("{}::{}", self.server, self.name) }

    /// Mesma sessão, sem olhar o provedor.
    pub fn same(&self, other: &Member) -> bool { self.server == other.server && self.name == other.name }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupRecord {
    pub protocol: u32,
    pub gid: String,
    pub owner: String,
    pub version: u64,
    #[serde(default)]
    pub task: String,
    pub members: Vec<Member>,
    /// Pares de fora, só informativo: o par vale na máquina da ponta e nenhuma outra o grava.
    #[serde(default)]
    pub outside: Vec<OutsideRef>,
    /// Filha ligada (`srv::nome`) → pai (`srv::nome`): a máquina da filha grava o `linked_by` dela daqui.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, String>,
}

/// Membro de fora visto pela dona: `server` é a máquina onde o par foi feito.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutsideRef { pub server: String, pub address: String }

impl Sidecar {
    /// `PairLink.get` (pair.py:75-94), regra movida de `links.rs::pair_of` sem mudança.
    pub fn parse(name: &str, data: &Map<String, Value>) -> Option<Sidecar> {
        let raw = match data.get("peers") {
            Some(p) => p.clone(),
            None => data.get("peer").filter(|p| truthy(p)).map(|p| Value::Array(vec![p.clone()])).unwrap_or(Value::Null),
        };
        let peers: Vec<String> = raw.as_array().map(|a| a.iter().filter_map(Value::as_str).filter(|p| !p.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
        let orq = data.get("orq") == Some(&Value::Bool(true));
        if peers.is_empty() && !orq {
            return None;
        }
        let task = match data.get("task") { None => Some(String::new()), Some(t) => t.as_str().map(str::to_owned) };
        let gid = data.get("gid").and_then(Value::as_str).filter(|g| !g.is_empty()).map(str::to_owned).unwrap_or_else(|| legacy_gid(name, &peers));
        let harness = data.get("harness").and_then(Value::as_object)
            .map(|h| h.iter().filter_map(|(k, v)| v.as_str().map(|p| (k.clone(), p.to_owned()))).collect())
            .unwrap_or_default();
        // `fed` torto = ausente; quem lê pelo `PairDir` registra no diário.
        let fed = data.get("fed").and_then(|f| serde_json::from_value::<Fed>(f.clone()).ok());
        let linked_by = data.get("linked_by").and_then(Value::as_str).filter(|p| !p.is_empty()).map(str::to_owned);
        let lead = data.get("lead").and_then(Value::as_str).filter(|p| !p.is_empty()).map(str::to_owned);
        let linked_children = data.get("linked_children").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).filter(|c| !c.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
        let tag = data.get("tag").and_then(GroupTag::from_value);
        Some(Sidecar { peers, task, gid, harness, orq, fed, linked_by, lead, linked_children, tag })
    }

    /// Mesmo corpo que o `PairLink.set` grava (pair.py:96-108).
    pub fn to_json(&self, name: &str) -> Value {
        let inside: Vec<&str> = std::iter::once(name).chain(self.peers.iter().map(String::as_str)).collect();
        let harness: Map<String, Value> = self.harness.iter()
            .filter(|(k, _)| inside.contains(&k.as_str()))
            .map(|(k, p)| (k.clone(), Value::String(p.clone()))).collect();
        let mut body = json!({"peers": self.peers, "task": self.task, "gid": self.gid, "harness": harness});
        if self.orq { body["orq"] = json!(true); }
        if let Some(fed) = &self.fed { body["fed"] = serde_json::to_value(fed).expect("Fed serializa"); }
        if let Some(parent) = &self.linked_by { body["linked_by"] = json!(parent); }
        if let Some(lead) = &self.lead { body["lead"] = json!(lead); }
        if !self.linked_children.is_empty() { body["linked_children"] = json!(self.linked_children); }
        if let Some(tag) = &self.tag { body["tag"] = json!(tag); }
        body
    }

    /// A dona do grupo entre máquinas; grupo comum é de `me`.
    pub fn owner_or(&self, me: &str) -> String { self.fed.as_ref().map_or_else(|| me.to_owned(), |f| f.owner.clone()) }

    /// O pai só vale enquanto estiver em `peers`: sair do grupo desfaz o vínculo sem apagar o campo.
    pub fn linked_parent(&self) -> Option<&str> {
        self.linked_by.as_deref().filter(|p| self.peers.iter().any(|m| m == p))
    }

    /// Tem filha ligada de outra máquina ainda no grupo.
    pub fn has_remote_child(&self) -> bool {
        self.linked_children.iter().any(|c| is_remote(c) && self.peers.contains(c))
    }

    /// Vínculos que só valem com a outra ponta em `peers`: quem saiu leva o seu junto.
    pub fn drop_stale_links(&mut self) {
        let peers = &self.peers;
        self.linked_by = self.linked_by.take().filter(|p| peers.contains(p));
        self.linked_children.retain(|c| peers.contains(c));
    }

    /// Quem formou o grupo, visto do sidecar de `me`; saiu do grupo = sem principal declarada.
    pub fn group_lead(&self, me: &str) -> Option<&str> {
        self.lead.as_deref().filter(|p| *p == me || self.peers.iter().any(|m| m == p))
    }
}

/// Membro remoto não tem sidecar aqui: vive na máquina dele.
pub fn is_remote(name: &str) -> bool { name.contains("::") }

/// `_gid_legado` do pair.py:55, movido de `links.rs`.
pub fn legacy_gid(name: &str, peers: &[String]) -> String {
    let mut all: Vec<&str> = std::iter::once(name).chain(peers.iter().map(String::as_str)).collect();
    all.sort_unstable();
    sha1_smol::Sha1::from(all.join("\n")).digest().to_string()[..8].to_owned()
}
