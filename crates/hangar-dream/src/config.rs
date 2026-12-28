//! Configuração do sonho desta máquina (`~/.hangar/dream/config.json`, 0600). Fica fora da
//! configuração compartilhada: a chave só existe na máquina que sonha.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::run::ORGANIZER_MODEL;
use crate::state::{Mode, ProjectState};

/// Os níveis que o `--effort` do Claude Code aceita.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const PROJECT_FOLDERS: usize = 16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub api_key: String,
    /// `HH:MM` no fuso da máquina.
    #[serde(default = "default_hour")]
    pub hour: String,
    #[serde(default = "default_project_cap")]
    pub project_cap_usd: f64,
    /// Crédito do mês da chave; vazio = sem teto do mês.
    #[serde(default)]
    pub month_cap_usd: Option<f64>,
    /// Rodadas de cada projeto da memória do Hangar por noite, enquanto houver nota sem ler; vazio = sem
    /// limite. Os tetos de gasto continuam valendo.
    #[serde(default = "default_rounds")]
    pub rounds_per_night: Option<u32>,
    /// Id do servidor que sonha por todos; igual em todas as máquinas.
    #[serde(default)]
    pub machine: String,
    /// A passada que escreve `~/.claude/rules/memoria-do-usuario.md`, lido por toda sessão: nasce
    /// desligada, a pessoa liga depois de ler o que ela gera.
    #[serde(default)]
    pub user_memory: bool,
    /// Marca que o usuário ou o cadastro central removeu a chave explicitamente, impedindo reimportação automática do Jev auxiliar legado.
    #[serde(default, skip_serializing_if = "is_false")]
    pub key_cleared: bool,
    /// Projeto da memória privada sem escolha gravada (o que aparece depois) já entra sonhando.
    #[serde(default)]
    pub new_projects_enabled: bool,
    #[serde(default)]
    pub new_projects_mode: Mode,
    /// Pastas cujos projetos a tela lista e de onde vêm os projetos novos; vazio = todas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_folders: Vec<String>,
    /// Quem junta e aposenta as notas; um apelido (`sonnet`) segue a versão mais nova.
    #[serde(default = "default_model")]
    pub model: String,
    /// `None` = o esforço padrão do modelo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

fn default_model() -> String {
    ORGANIZER_MODEL.into()
}

/// O modelo vira argumento do CLI: não pode começar por `-`.
fn valid_model(model: &str) -> bool {
    model.len() <= 128
        && model.starts_with(|c: char| c.is_ascii_alphanumeric())
        && model.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._[]".contains(&b))
}

/// A pasta como o registro da memória a grava, para os dois caminhos se compararem.
fn existing_folder(entry: &str) -> Option<String> {
    let path = Path::new(entry);
    if !path.is_absolute() {
        return None;
    }
    let real = path.canonicalize().ok()?;
    (real.is_dir() && real.to_str().is_some()).then(|| hangar_core::account_env::display_account_path(&real))
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_hour() -> String {
    "01:00".into()
}

fn default_rounds() -> Option<u32> {
    Some(100)
}

fn default_project_cap() -> f64 {
    15.0
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key: String::new(),
            hour: default_hour(),
            project_cap_usd: default_project_cap(),
            month_cap_usd: None,
            rounds_per_night: default_rounds(),
            machine: String::new(),
            user_memory: false,
            key_cleared: false,
            new_projects_enabled: false,
            new_projects_mode: Mode::Key,
            project_folders: Vec::new(),
            model: default_model(),
            effort: None,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        hangar_core::fs::atomic_write(path, &bytes)
    }

    /// Escolha de partida de um projeto da memória privada que ainda não tem a dele gravada; fora das
    /// pastas escolhidas ele nasce desligado.
    pub fn new_project(&self, path: Option<&str>) -> ProjectState {
        let enabled = self.new_projects_enabled && self.in_scope(path);
        ProjectState { enabled, mode: self.new_projects_mode, ..ProjectState::default() }
    }

    /// A pasta escolhida em que o projeto mora; com uma dentro da outra, a mais funda.
    pub fn folder_of(&self, path: Option<&str>) -> Option<&str> {
        let path = Path::new(path?);
        self.project_folders.iter().filter(|folder| path.starts_with(folder)).max_by_key(|folder| folder.len()).map(String::as_str)
    }

    pub fn in_scope(&self, path: Option<&str>) -> bool {
        self.project_folders.is_empty() || self.folder_of(path).is_some()
    }

    /// Troca a lista inteira. A pasta já salva passa mesmo sumida do disco: recusá-la impediria mexer
    /// nas outras.
    pub fn set_project_folders(&mut self, list: Vec<String>) -> Result<(), &'static str> {
        let mut folders = Vec::new();
        for entry in list {
            let folder = if self.project_folders.contains(&entry) { entry } else { existing_folder(&entry).ok_or("project_folders")? };
            if !folders.contains(&folder) {
                folders.push(folder);
            }
            if folders.len() > PROJECT_FOLDERS {
                return Err("project_folders");
            }
        }
        self.project_folders = folders;
        Ok(())
    }

    /// O que a tela pode gravar; o resto é recusado com o nome do campo.
    pub fn validate(&self) -> Result<(), &'static str> {
        let hour_ok = self.hour.split_once(':').is_some_and(|(h, m)| {
            h.len() == 2 && m.len() == 2 && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
        });
        if !hour_ok {
            return Err("hour");
        }
        if !(self.project_cap_usd > 0.0 && self.project_cap_usd.is_finite()) {
            return Err("project_cap_usd");
        }
        if self.month_cap_usd.is_some_and(|c| !(c > 0.0 && c.is_finite())) {
            return Err("month_cap_usd");
        }
        if self.rounds_per_night == Some(0) {
            return Err("rounds_per_night");
        }
        if !valid_model(&self.model) {
            return Err("model");
        }
        if self.effort.as_deref().is_some_and(|e| !EFFORTS.contains(&e)) {
            return Err("effort");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_validation() {
        let c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c, Config::default());
        assert!(c.validate().is_ok());
        assert!(!c.new_projects_enabled);
        assert_eq!(c.new_projects_mode, Mode::Key);
        let fresh = Config { new_projects_enabled: true, new_projects_mode: Mode::Account, ..Config::default() }.new_project(None);
        assert!(fresh.enabled);
        assert_eq!(fresh.mode, Mode::Account);
        assert_eq!(fresh.last_dream_at, None);
        assert_eq!(Config { hour: "24:00".into(), ..Config::default() }.validate(), Err("hour"));
        assert_eq!(Config { hour: "1:00".into(), ..Config::default() }.validate(), Err("hour"));
        assert_eq!(Config { project_cap_usd: 0.0, ..Config::default() }.validate(), Err("project_cap_usd"));
        assert_eq!(Config { month_cap_usd: Some(-1.0), ..Config::default() }.validate(), Err("month_cap_usd"));
        assert_eq!(c.rounds_per_night, Some(100));
        let unlimited: Config = serde_json::from_str(r#"{"rounds_per_night":null}"#).unwrap();
        assert_eq!((unlimited.rounds_per_night, unlimited.validate()), (None, Ok(())));
        assert_eq!(Config { rounds_per_night: Some(0), ..Config::default() }.validate(), Err("rounds_per_night"));
        assert_eq!(Config { model: "--settings".into(), ..Config::default() }.validate(), Err("model"));
        assert_eq!(Config { effort: Some("enorme".into()), ..Config::default() }.validate(), Err("effort"));
        assert!(Config { model: "claude-sonnet-5-6".into(), effort: Some("high".into()), ..Config::default() }.validate().is_ok());
    }

    #[test]
    fn project_folders_are_checked_normalized_and_survive_a_missing_one() {
        let tmp = tempfile::tempdir().unwrap();
        let shown = |dir: &Path| hangar_core::account_env::display_account_path(&dir.canonicalize().unwrap());
        let raw = |dir: &Path| dir.to_string_lossy().into_owned();
        let (a, b, file) = (tmp.path().join("a"), tmp.path().join("b"), tmp.path().join("arquivo"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(&file, "").unwrap();

        let mut c = Config::default();
        assert!(!serde_json::to_string(&c).unwrap().contains("project_folders"));
        c.set_project_folders(vec![raw(&a), raw(&a.join("../a")), raw(&b)]).unwrap();
        assert_eq!(c.project_folders, [shown(&a), shown(&b)]);
        let path = tmp.path().join("config.json");
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);

        for invalid in ["a".to_owned(), String::new(), raw(&file), raw(&tmp.path().join("ausente"))] {
            assert_eq!(c.set_project_folders(vec![invalid]), Err("project_folders"));
        }
        let many: Vec<String> = (0..17)
            .map(|n| {
                let dir = tmp.path().join(format!("m{n}"));
                std::fs::create_dir(&dir).unwrap();
                raw(&dir)
            })
            .collect();
        assert_eq!(c.set_project_folders(many.clone()), Err("project_folders"));
        assert_eq!(c.project_folders.len(), 2, "a recusa mantém a lista de antes");
        c.clone().set_project_folders(many[..16].to_vec()).unwrap();

        // A pasta salva que sumiu carrega, fica na lista e não impede tirar a outra.
        let gone = shown(&b);
        std::fs::remove_dir(&b).unwrap();
        let mut c = Config::load(&path).unwrap();
        c.set_project_folders(vec![gone.clone()]).unwrap();
        assert_eq!(c.project_folders, [gone]);
        c.set_project_folders(Vec::new()).unwrap();
        assert!(c.project_folders.is_empty());
    }

    #[test]
    fn a_folder_holds_projects_by_path_component() {
        let c = Config { new_projects_enabled: true, project_folders: vec!["/a/proj".into(), "/a/proj/dentro".into()], ..Config::default() };
        assert_eq!(c.folder_of(Some("/a/proj")), Some("/a/proj"));
        assert_eq!(c.folder_of(Some("/a/proj/app")), Some("/a/proj"));
        assert_eq!(c.folder_of(Some("/a/proj/dentro/app")), Some("/a/proj/dentro"));
        assert_eq!(c.folder_of(Some("/a/proj2")), None);
        assert_eq!(c.folder_of(None), None);
        assert!(c.new_project(Some("/a/proj/app")).enabled);
        assert!(!c.new_project(Some("/a/proj2")).enabled);
        assert!(!c.new_project(None).enabled);
        assert!(Config { new_projects_enabled: true, ..Config::default() }.in_scope(None));
    }

    #[test]
    fn saved_file_is_private() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("dream").join("config.json");
        let c = Config { api_key: "k".into(), enabled: true, ..Config::default() };
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
