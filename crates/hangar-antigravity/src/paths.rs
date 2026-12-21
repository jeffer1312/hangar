//! Onde o `agy` guarda cada coisa. A conta padrão é o `~/.gemini` (login no chaveiro do sistema); conta adicional
//! é uma pasta própria usada como `GEMINI_HOME`.
use std::path::{Path, PathBuf};

pub const DATA_DIR: &str = "antigravity-cli";
/// Marca da pasta de conta adicional criada pelo Hangar (`~/.antigravity-<nome>`).
pub const MARKER: &str = ".hangar-antigravity-conta";
pub const ACCOUNT_PREFIX: &str = ".antigravity-";

/// Pasta de conta adicional: nome `.antigravity-<nome>` com a marca do Hangar dentro.
pub fn is_account_dir(dir: &Path) -> bool {
    dir.is_absolute()
        && dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() > ACCOUNT_PREFIX.len() && n.starts_with(ACCOUNT_PREFIX))
        && dir.join(MARKER).is_file()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    /// `None` = conta padrão (`~/.gemini`).
    pub gemini_home: Option<PathBuf>,
}

impl Account {
    pub fn extra(dir: PathBuf) -> Self { Self { gemini_home: Some(dir) } }

    pub fn is_default(&self) -> bool { self.gemini_home.is_none() }

    pub fn gemini_dir(&self, home: &Path) -> PathBuf {
        self.gemini_home.clone().unwrap_or_else(|| home.join(".gemini"))
    }

    pub fn data_dir(&self, home: &Path) -> PathBuf { self.gemini_dir(home).join(DATA_DIR) }

    /// A pasta da conta adicional para o `agy acp`, que é o único que aceita outra pasta além do `~/.gemini`.
    pub fn acp_args(&self) -> Vec<String> {
        match &self.gemini_home {
            Some(dir) => vec!["--gemini-dir".to_owned(), dir.to_string_lossy().into_owned()],
            None => Vec::new(),
        }
    }

    /// O HOME do `agy` sem `acp` (`models`, `/usage`) numa conta adicional: esses comandos só leem `$HOME/.gemini`.
    /// Fica fora da pasta da conta para quem a percorre não seguir o atalho `.gemini` de volta para ela.
    pub fn cli_home(&self, home: &Path) -> Option<PathBuf> {
        let name = self.gemini_home.as_ref()?.file_name()?.to_str()?.strip_prefix(ACCOUNT_PREFIX)?;
        Some(home.join(".hangar").join("antigravity-home").join(name))
    }

    /// `None` para id que não é UUID: o id vem de hook e de spec, e vira parte de caminho.
    pub fn transcript_path(&self, home: &Path, conversation: &str) -> Option<PathBuf> {
        transcript_in(&self.brain_dir(home), conversation)
    }

    pub fn brain_dir(&self, home: &Path) -> PathBuf { self.data_dir(home).join("brain") }

    pub fn hooks_path(&self, home: &Path) -> PathBuf { self.gemini_dir(home).join("config").join("hooks.json") }

    pub fn settings_path(&self, home: &Path) -> PathBuf { self.data_dir(home).join("settings.json") }

    /// A última cota que a statusline do `agy` passou ao Hangar.
    pub fn quota_path(&self, home: &Path) -> PathBuf { self.data_dir(home).join(crate::quota::FILE) }

    /// Os plugins instalados no `agy`, um por pasta.
    pub fn plugins_dir(&self, home: &Path) -> PathBuf { self.gemini_dir(home).join("config").join("plugins") }

    /// Os servidores MCP do usuário (`agy mcp add` grava aqui).
    pub fn mcp_config_path(&self, home: &Path) -> PathBuf { self.gemini_dir(home).join("config").join("mcp_config.json") }

    /// As conversas faladas (`/voice live`) da conversa, com as falas transcritas; `None` para id que não é UUID.
    pub fn voice_chat_path(&self, home: &Path, conversation: &str) -> Option<PathBuf> {
        valid_conversation_id(conversation).then(|| self.data_dir(home).join("voice_chats").join(format!("{conversation}.json")))
    }
}

/// UUID em minúsculas (`8-4-4-4-12`), o formato que o `agy` usa para conversa.
pub fn valid_conversation_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 5
        && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A conta padrão e as adicionais (`~/.antigravity-<nome>` com a marca do Hangar), nessa ordem.
pub fn known_accounts(home: &Path) -> Vec<Account> {
    let mut extra: Vec<PathBuf> = std::fs::read_dir(home).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| is_account_dir(p)).collect();
    extra.sort();
    std::iter::once(Account::default()).chain(extra.into_iter().map(Account::extra)).collect()
}

/// As contas em que o `agy` já rodou (com a pasta de dados): só elas têm login e cota para ler.
pub fn used_accounts(home: &Path) -> Vec<Account> {
    known_accounts(home).into_iter().filter(|account| account.data_dir(home).is_dir()).collect()
}

/// A pasta de trabalho da conversa pelo `history.jsonl` do CLI (`{"workspace", "conversationId", …}` por mensagem
/// digitada): o transcript não guarda a pasta. A última linha da conversa vale.
pub fn workspace_of(account: &Account, home: &Path, conversation: &str) -> Option<String> {
    let text = std::fs::read_to_string(account.data_dir(home).join("history.jsonl")).ok()?;
    text.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        (value["conversationId"] == conversation).then(|| value["workspace"].as_str().map(str::to_owned)).flatten()
    })
}

/// A conversa em que alguém digitou na pasta `workspace` desde `since_ms` (ms desde 1970), pelo mesmo `history.jsonl` do
/// `workspace_of`: a última vale. A pasta confere como o `agy` a gravou ou já resolvida (atalho no caminho).
pub fn conversation_in_workspace(account: &Account, home: &Path, workspace: &Path, since_ms: u64) -> Option<String> {
    let text = std::fs::read_to_string(account.data_dir(home).join("history.jsonl")).ok()?;
    let resolved = std::fs::canonicalize(workspace).ok();
    let same = |path: &str| Path::new(path) == workspace || resolved.as_deref().is_some_and(|resolved| Path::new(path) == resolved);
    text.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        let recent = value["timestamp"].as_u64().is_some_and(|at| at >= since_ms);
        let id = value["conversationId"].as_str().filter(|id| valid_conversation_id(id))?;
        (recent && value["workspace"].as_str().is_some_and(&same)).then(|| id.to_owned())
    })
}

/// O id da conversa a partir do caminho do transcript (`brain/<id>/.system_generated/logs/transcript_full.jsonl`).
pub fn conversation_of_transcript(path: &Path) -> Option<String> {
    let id = path.parent()?.parent()?.parent()?.file_name()?.to_str()?;
    valid_conversation_id(id).then(|| id.to_owned())
}

/// A pasta `brain` da conta e o id da conversa a partir do caminho do transcript dela.
pub fn place_of_transcript(path: &Path) -> Option<(PathBuf, String)> {
    let conversation = conversation_of_transcript(path)?;
    Some((path.parent()?.parent()?.parent()?.parent()?.to_path_buf(), conversation))
}

/// Onde o `agy` guarda as imagens que a pessoa mandou numa conversa; `None` para id que não é UUID.
pub fn uploaded_media_dir(brain: &Path, conversation: &str) -> Option<PathBuf> {
    valid_conversation_id(conversation).then(|| brain.join(conversation).join(".user_uploaded"))
}

/// O arquivo `name` dessa pasta, só com o nome que o `agy` gera (`uploaded_media_<n>_<ms>.<ext>`): nada de
/// separador, `..` ou outro arquivo da conversa.
pub fn uploaded_media(dir: &Path, name: &str) -> Option<PathBuf> {
    let generated = name.starts_with("uploaded_media_") && !name.contains("..")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    generated.then(|| dir.join(name))
}

/// A imagem colada no `agy` pelo nome que ele gera: primeiro na conversa atual da sessão, depois nas outras conversas da
/// mesma pasta `brain` (a mesma conta), para o histórico de antes de um /clear. Só arquivo comum; nome achado em mais de
/// uma dessas outras conversas não vale.
pub fn find_uploaded_media(brain: &Path, current: &str, name: &str) -> Option<PathBuf> {
    let regular = |path: &PathBuf| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file());
    let at = |conversation: &str| uploaded_media_dir(brain, conversation).and_then(|dir| uploaded_media(&dir, name)).filter(regular);
    if let Some(path) = at(current) { return Some(path) }
    let mut found = std::fs::read_dir(brain).ok()?.flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|conversation| conversation != current)
        .filter_map(|conversation| at(&conversation));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Quando a conversa começou: o `created_at` do primeiro passo do transcript.
pub fn conversation_started(transcript: &Path) -> Option<f64> {
    use std::io::BufRead;
    let line = std::io::BufReader::new(std::fs::File::open(transcript).ok()?).lines().next()?.ok()?;
    let step: serde_json::Value = serde_json::from_str(&line).ok()?;
    crate::quota::unix_seconds(step["created_at"].as_str()?)
}

/// O transcript de uma conversa dentro da pasta `brain`; `None` para id que não é UUID.
pub fn transcript_in(brain: &Path, conversation: &str) -> Option<PathBuf> {
    valid_conversation_id(conversation).then(|| brain.join(conversation).join(".system_generated/logs/transcript_full.jsonl"))
}

/// Onde o `agy` registra os subagentes que a conversa lançou (`<id>.json` cada um).
pub fn subagents_dir(brain: &Path, conversation: &str) -> PathBuf { brain.join(conversation).join(".system_generated/subagents") }

/// Os subagentes que a conversa lançou, em ordem. Sem a pasta não há subagente; outra falha de leitura volta
/// como erro, para não parecer conversa sem subagentes.
pub fn subagent_ids(brain: &Path, conversation: &str) -> std::io::Result<Vec<String>> {
    if !valid_conversation_id(conversation) { return Ok(Vec::new()); }
    let entries = match std::fs::read_dir(subagents_dir(brain, conversation)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json")).filter(|id| valid_conversation_id(id)) {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    Ok(ids)
}

/// O descritor (`{typeName, role}`) do subagente `child` lançado pela conversa `parent`; `None` quando `child`
/// não é subagente dela. O `agy` grava o descritor como objeto ou como texto JSON.
pub fn subagent_descriptor(brain: &Path, parent: &str, child: &str) -> Option<serde_json::Value> {
    if !valid_conversation_id(parent) || !valid_conversation_id(child) { return None; }
    let text = std::fs::read_to_string(subagents_dir(brain, parent).join(format!("{child}.json"))).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(match &value["subagentDescriptor"] {
        serde_json::Value::String(raw) => serde_json::from_str(raw).unwrap_or_default(),
        other => other.clone(),
    })
}

/// O estado que o `agy` grava para o subagente (`SUBAGENT_STATE_ALIVE`, `SUBAGENT_STATE_KILLED`).
pub fn subagent_state(brain: &Path, parent: &str, child: &str) -> Option<String> {
    if !valid_conversation_id(parent) || !valid_conversation_id(child) { return None; }
    let text = std::fs::read_to_string(subagents_dir(brain, parent).join(format!("{child}.json"))).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value["state"].as_str().map(str::to_owned)
}

/// O nome do subagente para a tela: `role`, senão `typeName`.
pub fn subagent_name(descriptor: &serde_json::Value) -> Option<String> {
    ["role", "typeName"].iter().find_map(|key| descriptor[*key].as_str().filter(|s| !s.trim().is_empty())).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "904fd70e-847b-49ed-9999-a13d7a4d9a98";

    #[test]
    fn the_default_account_lives_in_dot_gemini() {
        let home = Path::new("/home/u");
        let path = Account::default().transcript_path(home, ID).unwrap();
        assert_eq!(path, Path::new("/home/u/.gemini/antigravity-cli/brain/904fd70e-847b-49ed-9999-a13d7a4d9a98/.system_generated/logs/transcript_full.jsonl"));
        assert_eq!(conversation_of_transcript(&path).as_deref(), Some(ID));
        assert_eq!(Account::default().hooks_path(home), Path::new("/home/u/.gemini/config/hooks.json"));
    }

    #[test]
    fn a_missing_subagent_folder_is_no_subagent_and_an_unreadable_one_is_an_error() {
        let brain = tempfile::tempdir().unwrap();
        assert_eq!(subagent_ids(brain.path(), ID).unwrap(), Vec::<String>::new());
        std::fs::create_dir_all(brain.path().join(ID).join(".system_generated")).unwrap();
        std::fs::write(subagents_dir(brain.path(), ID), "não é pasta").unwrap();
        assert!(subagent_ids(brain.path(), ID).is_err());
    }

    #[test]
    fn an_extra_account_uses_its_own_folder() {
        let account = Account::extra(PathBuf::from("/home/u/.antigravity-trabalho"));
        assert_eq!(account.settings_path(Path::new("/home/u")), Path::new("/home/u/.antigravity-trabalho/antigravity-cli/settings.json"));
    }

    #[test]
    fn the_workspace_comes_from_the_last_history_line_of_the_conversation() {
        let home = tempfile::tempdir().unwrap();
        let data = Account::default().data_dir(home.path());
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("history.jsonl"), format!(
            "{{\"display\":\"a\",\"workspace\":\"/w/old\",\"conversationId\":\"{ID}\"}}\n\
             {{\"display\":\"b\",\"workspace\":\"/w/other\",\"conversationId\":\"00000000-0000-0000-0000-000000000000\"}}\n\
             {{\"display\":\"c\",\"workspace\":\"/w/new\",\"conversationId\":\"{ID}\"}}\n")).unwrap();
        assert_eq!(workspace_of(&Account::default(), home.path(), ID).as_deref(), Some("/w/new"));
        assert_eq!(workspace_of(&Account::default(), home.path(), "11111111-1111-1111-1111-111111111111"), None);
    }

    /// A conversa da pasta é a digitada nela depois do começo pedido; a mesma pasta antes dele e outra pasta não contam.
    #[test]
    fn the_conversation_of_a_workspace_is_the_last_one_typed_there_since_the_start() {
        const OLD: &str = "11111111-1111-1111-1111-111111111111";
        const ELSEWHERE: &str = "22222222-2222-2222-2222-222222222222";
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("ligacao");
        std::fs::create_dir_all(&workspace).unwrap();
        let data = Account::default().data_dir(home.path());
        std::fs::create_dir_all(&data).unwrap();
        let at = |ms: u64, dir: &Path, id: &str| format!("{{\"display\":\"/voice live\",\"timestamp\":{ms},\"workspace\":{},\"conversationId\":\"{id}\"}}\n",
            serde_json::Value::from(dir.to_string_lossy().into_owned()));
        std::fs::write(data.join("history.jsonl"), [at(1_000, &workspace, OLD), at(2_500, &workspace, ID), at(3_000, Path::new("/w/outra"), ELSEWHERE)].concat())
            .unwrap();
        assert_eq!(conversation_in_workspace(&Account::default(), home.path(), &workspace, 2_000).as_deref(), Some(ID));
        assert_eq!(conversation_in_workspace(&Account::default(), home.path(), &workspace, 2_600), None, "a da ligação anterior não vale");
        assert_eq!(Account::default().voice_chat_path(home.path(), ID), Some(data.join("voice_chats").join(format!("{ID}.json"))));
        assert_eq!(Account::default().voice_chat_path(home.path(), "../x"), None);
    }

    #[test]
    fn only_a_generated_media_name_of_the_conversation_folder_is_a_media_file() {
        let dir = uploaded_media_dir(Path::new("/b"), ID).unwrap();
        assert_eq!(dir, Path::new("/b/904fd70e-847b-49ed-9999-a13d7a4d9a98/.user_uploaded"));
        assert_eq!(uploaded_media(&dir, "uploaded_media_0_1795949695146.jpg"), Some(dir.join("uploaded_media_0_1795949695146.jpg")));
        for bad in ["../uploaded_media_0.jpg", "uploaded_media_0/../x", "segredo.txt", "uploaded_media_..jpg"] {
            assert_eq!(uploaded_media(&dir, bad), None, "{bad}");
        }
        assert_eq!(uploaded_media_dir(Path::new("/b"), "../x"), None);
    }

    #[test]
    fn a_pasted_image_is_found_in_the_current_conversation_then_in_one_other_of_the_same_brain() {
        const OTHER: &str = "11111111-1111-1111-1111-111111111111";
        const THIRD: &str = "22222222-2222-2222-2222-222222222222";
        let brain = tempfile::tempdir().unwrap();
        let put = |conversation: &str, name: &str| {
            let dir = uploaded_media_dir(brain.path(), conversation).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), b"jpeg").unwrap();
            dir.join(name)
        };
        let current = put(ID, "uploaded_media_0_1.jpg");
        assert_eq!(find_uploaded_media(brain.path(), ID, "uploaded_media_0_1.jpg"), Some(current));
        let before_clear = put(OTHER, "uploaded_media_0_2.jpg");
        assert_eq!(find_uploaded_media(brain.path(), ID, "uploaded_media_0_2.jpg"), Some(before_clear), "histórico de antes do /clear");
        put(OTHER, "uploaded_media_0_3.jpg");
        put(THIRD, "uploaded_media_0_3.jpg");
        assert_eq!(find_uploaded_media(brain.path(), ID, "uploaded_media_0_3.jpg"), None, "o mesmo nome em duas conversas não vale");
        std::fs::create_dir_all(uploaded_media_dir(brain.path(), ID).unwrap().join("uploaded_media_0_4.jpg")).unwrap();
        assert_eq!(find_uploaded_media(brain.path(), ID, "uploaded_media_0_4.jpg"), None, "pasta não é arquivo");
        assert_eq!(find_uploaded_media(brain.path(), ID, "../uploaded_media_0_1.jpg"), None);
    }

    #[test]
    fn the_conversation_starts_at_its_first_step() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript_full.jsonl");
        std::fs::write(&path, "{\"step_index\":0,\"created_at\":\"2026-11-29T10:54:55Z\"}\n{\"step_index\":1}\n").unwrap();
        assert_eq!(conversation_started(&path), Some(1_795_949_695.0));
        assert_eq!(conversation_started(&dir.path().join("nada.jsonl")), None);
    }

    #[test]
    fn a_conversation_id_that_is_not_a_uuid_never_becomes_a_path() {
        assert!(Account::default().transcript_path(Path::new("/h"), "../../etc").is_none());
        assert!(!valid_conversation_id("904FD70E-847b-49ed-9999-a13d7a4d9a98"));
        assert!(valid_conversation_id(ID));
    }
}
