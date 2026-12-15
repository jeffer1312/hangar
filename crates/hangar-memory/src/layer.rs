//! Camadas da memória além do projeto: Pessoal (vale em todo projeto e agente) e Conhecimento
//! (referência por tema). Cada camada é um `Store` numa pasta reservada de `private/`; o `_`
//! inicial nunca sai do `slugify`, então nenhum projeto colide com ela.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::store::{Store, Validity};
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

    /// `projeto`, `pessoal` ou `conhecimento`, como as ferramentas recebem.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "projeto" => Some(Layer::Project),
            "pessoal" => Some(Layer::Personal),
            "conhecimento" => Some(Layer::Knowledge),
            _ => None,
        }
    }

    pub(crate) fn from_dir(dir: &str) -> Option<Self> {
        Self::EXTRA.into_iter().find(|layer| layer.dir() == Some(dir))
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
    Ok(Store::with_project(&private.join(dir), id, Some(layer.label().to_owned())))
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

/// Tema do Conhecimento: um segmento slug que não colide com as pastas de categoria.
pub fn valid_topic(topic: &str) -> bool {
    const RESERVED: [&str; 7] = ["inbox", "sessions", "decisions", "notes", "solutions", "index", "log"];
    (1..=48).contains(&topic.len())
        && topic.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && crate::store::valid_segment(topic)
        && !RESERVED.contains(&topic)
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

/// Temas com nota vigente e a contagem de cada um.
///
/// # Errors
/// Falha de leitura do store.
pub fn topics(store: &Store) -> Result<Vec<(String, usize)>, Error> {
    let mut counts = BTreeMap::<String, usize>::new();
    for note in current_notes(store)? {
        if note.validity == Validity::Current
            && let Some((topic, _)) = note.id.split_once('/')
            && valid_topic(topic)
        {
            *counts.entry(topic.to_owned()).or_default() += 1;
        }
    }
    Ok(counts.into_iter().collect())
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
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten().take(512) {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            for (marker, topic) in MARKERS {
                let hit = if marker.starts_with('.') { name.ends_with(marker) } else { name == marker };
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
