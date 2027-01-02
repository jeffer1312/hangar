//! O que as duas máquinas dizem uma à outra.
use base64::Engine;
use hangar_machine_move::git::GitManifest;
use serde::{Deserialize, Serialize};

/// Maior pedaço de saída numa resposta: em base64 cabe no teto de 1 MiB do cliente entre máquinas.
pub const CHUNK_BYTES: usize = 512 * 1024;
/// O pacote vai num pedido só.
pub const MAX_PACKAGE_BYTES: u64 = hangar_machine_move::git::MAX_PACKAGE_BYTES;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    pub id: String,
    /// A máquina que pede, como esta a conhece.
    pub from: String,
    /// O `origin` sem usuário e senha. Vazio: o código só pode ir por lista de arquivos, e a versão anterior recusa o pedido.
    pub origin: String,
    /// O projeto, quando o código pode ir por lista de arquivos: o `origin` ou, sem ele, a pasta do repositório na máquina que pede.
    #[serde(default)]
    pub project: Option<String>,
    /// A pasta do checkout na origem, para trocar os caminhos.
    pub checkout: String,
    pub argv: Vec<String>,
    /// Pasta do comando dentro do checkout.
    pub cwd_rel: String,
    pub env: Vec<(String, String)>,
    /// Versão e arquitetura do cargo na origem: outra dá outro resultado.
    pub toolchain: String,
    /// O canal do rustup que o projeto pede na origem: lá o arquivo dele ainda pode ser o de antes.
    #[serde(default)]
    pub channel: Option<String>,
    /// Quanto a origem aceita esperar, pelo que a oferta prometeu. `None`: a pessoa escolheu a máquina.
    #[serde(default)]
    pub max_wait_secs: Option<u32>,
}

impl RunRequest {
    /// O que chega de outra máquina é conferido antes de virar pasta ou argumento.
    pub fn valid(&self) -> bool {
        let named = !self.origin.is_empty() || self.project.as_ref().is_some_and(|project| !project.is_empty());
        valid_id(&self.id) && !self.argv.is_empty() && self.checkout.starts_with('/') && named
            && crate::paths::inside(&self.cwd_rel)
            && self.env.iter().all(|(name, _)| crate::carried::travels(name))
            && self.argv.iter().chain(self.env.iter().map(|(_, value)| value)).all(|text| !text.contains('\0'))
            && crate::eligible::portable(&self.argv).is_ok()
    }

    /// O que separa um projeto dos outros. A mesma pasta em duas máquinas são dois projetos.
    pub fn project_id(&self) -> String {
        match &self.project {
            Some(folder) if self.origin.is_empty() && folder.starts_with('/') => format!("/{}{folder}", self.from),
            Some(project) if self.origin.is_empty() => project.clone(),
            _ => self.origin.clone(),
        }
    }
}

pub fn valid_id(id: &str) -> bool { id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// O pacote não chegou ou não abriu.
    Transfer,
    /// A máquina não tem o repositório, ou a cópia não foi criada.
    Prepare,
    NoTool,
    NoDisk,
    Memory,
    LostContact,
    Cancelled,
    /// A vez de usar a cópia ou de compilar não chegou.
    Busy,
    /// Sem o systemd do usuário, reiniciar o servidor mataria o comando.
    NoScope,
    /// O comando gravou arquivos do projeto, que não voltam. Quem diz é a origem, e a executora nunca o manda.
    WroteFiles,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Preparing,
    /// A cópia está pronta; `have` são os commits que ela tem.
    AwaitingPackage { have: Vec<String> },
    /// A cópia é por lista de arquivos, e a lista ainda não chegou.
    AwaitingList,
    /// Os arquivos da lista que a cópia não tem iguais, pela posição.
    AwaitingFiles { missing: Vec<u32> },
    /// Outro comando usa a cópia, a memória ou a vez de compilar.
    Waiting,
    Running,
    Exited { code: i32 },
    Failed { reason: FailReason, detail: String },
}

impl RunState {
    pub fn finished(&self) -> bool { matches!(self, Self::Exited { .. } | Self::Failed { .. }) }
    /// Parado à espera de algo da origem.
    pub fn awaits(&self) -> bool { matches!(self, Self::AwaitingPackage { .. } | Self::AwaitingList | Self::AwaitingFiles { .. }) }
}

/// O que a executora mediu e a origem não vê.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// A espera por uma cópia livre, em segundos: fica dentro do envio.
    pub copy_wait: f64,
    /// A espera pela memória e pela vez de compilar: fica dentro da execução.
    pub turn_wait: f64,
    /// Este comando nunca tinha compilado inteiro nesta cópia.
    pub cold: bool,
    /// Nenhum comando tinha: a cópia é nova, e o código foi inteiro.
    #[serde(default)]
    pub empty: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub state: RunState,
    /// A pasta da cópia lá, para trocar os caminhos da saída.
    #[serde(default)]
    pub copy: String,
    /// O que foi instalado para o comando rodar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installed: Vec<String>,
    /// `None`: não deu para separar a espera.
    #[serde(default)]
    pub measured: Option<Measured>,
    /// Os primeiros arquivos do projeto que o comando verde gravou, mudou ou apagou na cópia. `None`: não se sabe.
    #[serde(default)]
    pub wrote: Option<Vec<String>>,
}

/// O estado e a saída a partir de onde a origem parou.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chunk {
    pub status: Status,
    pub next: u64,
    /// Registros do `output`, em base64.
    data: String,
}

impl Chunk {
    pub fn new(status: Status, next: u64, raw: &[u8]) -> Self {
        Self { status, next, data: base64::engine::general_purpose::STANDARD.encode(raw) }
    }
    pub fn raw(&self) -> Option<Vec<u8>> { base64::engine::general_purpose::STANDARD.decode(&self.data).ok() }
}

/// O que vai junto do pacote, no endereço do envio: o corpo é só o pacote.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub manifest: GitManifest,
    pub sha256: String,
    /// O resumo dos arquivos no disco da origem, sem as conversões do git.
    pub disk: String,
}

impl Package {
    pub fn to_param(&self) -> serde_json::Result<String> {
        serde_json::to_vec(self).map(|raw| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw))
    }
    pub fn from_param(text: &str) -> Option<Self> {
        serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).ok()?).ok()
    }
}

/// O fim do envio dos arquivos da lista: quantas partes foram, e o pacote inteiro.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sent {
    pub sha256: String,
    pub bytes: u64,
    pub parts: u32,
}

/// O que o comando pede ao servidor da própria máquina.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Outgoing {
    pub machine: String,
    pub request: RunRequest,
}

/// Se há vaga para mais um comando.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub now: bool,
    /// Quanto falta para os de agora acabarem. `None`: não se sabe.
    pub left_secs: Option<f64>,
}

/// Por que uma máquina não roda o comando.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused { Off, System, NoRepo, NoDisk, Toolchain, Settings, Battery, Outdated }

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Off => "não roda comandos das outras",
            Self::System => "não é Linux",
            Self::NoRepo => "não tem o repositório",
            Self::NoDisk => "está com pouco espaço em disco",
            Self::Toolchain => "tem outra versão do cargo",
            Self::Settings => "tem uma configuração do cargo que muda o resultado",
            Self::Battery => "está na bateria",
            Self::Outdated => "precisa de uma versão mais nova do Hangar para este projeto",
        })
    }
}

/// O que uma máquina responde a quem procura onde rodar. Nada fica reservado.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// `None`: aceita.
    pub refused: Option<Refused>,
    /// O comando já compilou inteiro na cópia que usaria.
    pub warm: bool,
    /// Nenhum comando compilou nela: o código vai inteiro.
    #[serde(default)]
    pub empty: bool,
    pub slot: Slot,
    pub free_memory: u64,
    /// Ela diz o que o comando gravou.
    #[serde(default)]
    pub reports_writes: bool,
}

impl Offer {
    pub fn refusing(why: Refused) -> Self { Self { refused: Some(why), ..Self::default() } }
}

/// A resposta de uma máquina. `offer` vazio: ela não respondeu a tempo, ou a versão dela não conhece a pergunta.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub machine: String,
    pub offer: Option<Offer>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> RunRequest {
        RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: vec!["cargo".into(), "test".into()], cwd_rel: "crates".into(), env: vec![("RUST_BACKTRACE".into(), "1".into())],
            toolchain: "cargo 1".into(), max_wait_secs: None, channel: None, project: None,
        }
    }

    #[test]
    fn a_request_that_leaves_the_copy_or_carries_a_secret_is_refused() {
        assert!(request().valid());
        for broken in [
            RunRequest { id: "../x".into(), ..request() },
            RunRequest { cwd_rel: "../fora".into(), ..request() },
            RunRequest { argv: vec!["bash".into(), "-c".into(), "x".into()], ..request() },
            RunRequest { env: vec![("CARGO_REGISTRY_TOKEN".into(), "x".into())], ..request() },
            RunRequest { env: vec![("LD_PRELOAD".into(), "x".into())], ..request() },
        ] {
            assert!(!broken.valid(), "{broken:?}");
        }
    }

    #[test]
    fn a_project_without_an_origin_says_its_name_and_the_previous_version_refuses_it() {
        let listed = RunRequest { origin: String::new(), project: Some("/h/b".into()), ..request() };
        assert!(listed.valid());
        // Sem o campo novo, é o que a versão anterior lê.
        assert!(!RunRequest { project: None, ..listed.clone() }.valid());
        assert_eq!((listed.project_id(), request().project_id()), ("/nb/h/b".into(), request().origin));
    }

    #[test]
    fn state_and_output_survive_the_trip() {
        let measured = Some(Measured { copy_wait: 1.5, turn_wait: 0.0, cold: true, empty: true });
        let status = Status { state: RunState::Exited { code: 101 }, copy: "/c".into(), installed: Vec::new(), measured, wrote: Some(vec!["a.rs".into()]) };
        let text = serde_json::to_string(&Chunk::new(status.clone(), 7, b"\x01ok\xff")).unwrap();
        let back: Chunk = serde_json::from_str(&text).unwrap();
        assert_eq!((back.raw().unwrap().as_slice(), back.next), (&b"\x01ok\xff"[..], 7));
        assert_eq!(back.status, status);
        // A máquina com a versão anterior não mede nem diz o que foi gravado.
        let old: Status = serde_json::from_str(r#"{"state":"running","copy":"/c"}"#).unwrap();
        assert_eq!((old.state, old.measured, old.wrote), (RunState::Running, None, None));
        let old: Offer = serde_json::from_str(r#"{"refused":null,"warm":true,"slot":{"now":true,"left_secs":0.0},"free_memory":1}"#).unwrap();
        assert!(!old.reports_writes);
    }
}
