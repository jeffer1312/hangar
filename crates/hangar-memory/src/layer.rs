//! Camadas da memória além do projeto: Pessoal (vale em todo projeto e agente) e Conhecimento
//! (referência por tema). Cada camada é um `Store` numa pasta reservada de `private/`; o `_`
//! inicial nunca sai do `slugify`, então nenhum projeto colide com ela.
use std::collections::{BTreeMap, BTreeSet};
use std::mem::Discriminant;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::store::Store;
use crate::{Error, fingerprint};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Layer {
    Project,
    Personal,
    Knowledge,
}

impl Layer {
    pub const EXTRA: [Layer; 2] = [Layer::Personal, Layer::Knowledge];

    /// Nome usado no ID qualificado e nas ferramentas dos agentes.
    pub const fn prefix(self) -> &'static str {
        match self {
            Layer::Project => "",
            Layer::Personal => "pessoal",
            Layer::Knowledge => "conhecimento",
        }
    }

    pub const fn dir(self) -> Option<&'static str> {
        match self {
            Layer::Project => None,
            Layer::Personal => Some("_pessoal"),
            Layer::Knowledge => Some("_conhecimento"),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Layer::Project => "Projeto",
            Layer::Personal => "Pessoal",
            Layer::Knowledge => "Conhecimento",
        }
    }

    pub fn id(self) -> Option<String> {
        self.dir()?;
        Some(fingerprint(format!("layer:{}", self.prefix()).as_bytes()))
    }

    /// `projeto`, `pessoal` ou `conhecimento`, como as ferramentas recebem e as respostas mostram.
    pub const fn name(self) -> &'static str {
        match self {
            Layer::Project => "projeto",
            other => other.prefix(),
        }
    }

    /// Inverso de [Layer::name].
    pub fn parse(name: &str) -> Option<Self> {
        [Layer::Project, Layer::Personal, Layer::Knowledge]
            .into_iter()
            .find(|l| l.name() == name)
    }

    /// A camada dona de um ID fixo de [Layer::id].
    pub fn from_id(id: &str) -> Option<Self> {
        Self::EXTRA
            .into_iter()
            .find(|layer| layer.id().as_deref() == Some(id))
    }

    pub(crate) fn from_dir(dir: &str) -> Option<Self> {
        Self::EXTRA
            .into_iter()
            .find(|layer| layer.dir() == Some(dir))
    }
}

/// Separa `pessoal:decisions/x` em camada e ID local; ID sem prefixo é do projeto.
pub fn split(id: &str) -> (Layer, &str) {
    if let Some((prefix, local)) = id.split_once(':')
        && let Some(layer) = Layer::EXTRA.into_iter().find(|l| l.prefix() == prefix)
    {
        return (layer, local);
    }
    (Layer::Project, id)
}

pub fn qualify(layer: Layer, id: &str) -> String {
    match layer {
        Layer::Project => id.to_owned(),
        _ => format!("{}:{id}", layer.prefix()),
    }
}

/// ID qualificado de camada com ID local válido para o store.
pub(crate) fn valid_qualified(id: &str) -> bool {
    matches!(split(id), (layer, local) if layer != Layer::Project && crate::store::valid_id(local))
}

/// Abre o store da camada. A pasta só nasce na primeira gravação; a leitura de uma camada vazia
/// não cria nada.
///
/// # Errors
/// [Error::Invalid] para [Layer::Project]; demais erros da raiz privada.
pub fn open(memory_root: &Path, layer: Layer) -> Result<Store, Error> {
    let (Some(dir), Some(id)) = (layer.dir(), layer.id()) else {
        return Err(Error::Invalid);
    };
    let private = crate::settings::private_root(memory_root)?;
    crate::project::register_fixed(&private, &id, dir, layer.label())?;
    Ok(Store::with_project(
        &private.join(dir),
        id,
        Some(layer.label().to_owned()),
    ))
}

/// As camadas que já têm pasta, abertas; camada que nunca recebeu nota fica de fora sem criar nada.
/// A que não abre também fica: ela não pode derrubar o projeto nem a outra.
pub fn available(memory_root: &Path) -> Vec<(Layer, Store)> {
    Layer::EXTRA
        .into_iter()
        .filter_map(|layer| {
            let store = or_left_out(layer, memory_root, open(memory_root, layer))?;
            store.path().is_dir().then_some((layer, store))
        })
        .collect()
}

// O motivo da última falha de cada camada, por lugar lido.
static FAILING: Mutex<BTreeMap<(Layer, PathBuf), Discriminant<Error>>> = Mutex::new(BTreeMap::new());

/// O resultado da camada, ou `None` com aviso no log para a leitura seguir sem ela. O aviso só sai
/// quando o motivo muda. `place` é o que foi lido (a raiz ao abrir, a pasta da camada ao ler as
/// notas): abrir bem não pode apagar a falha da leitura que vem depois.
pub fn or_left_out<T>(layer: Layer, place: &Path, result: Result<T, Error>) -> Option<T> {
    let changed = reason_changed(layer, place, result.as_ref().err());
    result
        .inspect_err(|error| {
            if changed {
                left_out(layer, error);
            }
        })
        .ok()
}

fn reason_changed(layer: Layer, place: &Path, error: Option<&Error>) -> bool {
    let key = (layer, place.to_path_buf());
    let mut failing = FAILING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(reason) = error.map(std::mem::discriminant) else {
        failing.remove(&key);
        return false;
    };
    failing.insert(key, reason) != Some(reason)
}

fn left_out(layer: Layer, error: &Error) {
    tracing::warn!(
        code = "memory_layer_unavailable",
        layer = layer.name(),
        %error,
        "camada da memória ficou fora desta leitura"
    );
}

/// Link OKF relativo de `from` até `to`. Fora do mesmo store, sobe até `private/` e entra na
/// pasta da camada de destino; o projeto não tem pasta fixa, então não é destino entre camadas.
pub fn link(from_layer: Layer, from: &str, to_layer: Layer, to: &str) -> Option<String> {
    if from_layer == to_layer {
        return Some(crate::store::relative_link(from, to));
    }
    let dir = to_layer.dir()?;
    let depth = from.matches('/').count() + 1;
    Some(format!("{}{dir}/{to}.md", "../".repeat(depth)))
}

/// Tema do Conhecimento: a regra do Sonho e um segmento válido de caminho no store.
pub fn valid_topic(topic: &str) -> bool {
    hangar_dream::run::review::valid_topic(topic) && crate::store::valid_segment(topic)
}

/// Notas vigentes da camada; camada que nunca recebeu nota devolve lista vazia sem criar a pasta.
///
/// # Errors
/// Falha de leitura do store.
pub fn current_notes(store: &Store) -> Result<Vec<crate::store::Note>, Error> {
    if !store.path().is_dir() {
        return Ok(Vec::new());
    }
    store.current_notes()
}

const MARKERS: [(&str, &str); 14] = [
    ("Cargo.toml", "rust"),
    ("package.json", "typescript"),
    ("tsconfig.json", "typescript"),
    ("pyproject.toml", "python"),
    ("requirements.txt", "python"),
    ("go.mod", "go"),
    ("pubspec.yaml", "flutter"),
    ("Dockerfile", "docker"),
    ("compose.yaml", "docker"),
    (".dpr", "delphi"),
    (".dproj", "delphi"),
    (".pas", "delphi"),
    (".csproj", "dotnet"),
    (".sln", "dotnet"),
];

/// Temas sugeridos pelos marcadores na raiz do Git da sessão (ou na própria pasta, sem Git) e nas
/// subpastas de primeiro nível. `geral` entra sempre.
pub fn detect_topics(cwd: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::from(["geral".to_owned()]);
    // Só o marcador `.git`: a abertura não pode esperar um processo Git.
    let root = cwd
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(cwd);
    let mut scan = |dir: &Path| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten().take(512) {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            for (marker, topic) in MARKERS {
                let hit = if marker.starts_with('.') {
                    name.ends_with(marker)
                } else {
                    name == marker
                };
                if hit {
                    found.insert(topic.to_owned());
                }
            }
        }
    };
    scan(root);
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten().take(256) {
            let name = entry.file_name();
            let hidden = name.to_str().is_none_or(|n| n.starts_with('.'));
            if !hidden && entry.file_type().is_ok_and(|t| t.is_dir()) {
                scan(&entry.path());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
