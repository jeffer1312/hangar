//! Servidores MCP que um plugin do Claude Code cria com `$.tool.register`. O Claude Code mostra as
//! chamadas deles sozinhas, com o ponto, e dobra as dos outros servidores; o transcript só diz quais
//! são pelo anexo `mcp_instructions_delta`, cujo bloco traz a instrução fixa desses servidores.
use std::fs::{File, Metadata};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use hangar_core::fs::atomic_write;
use hangar_core::ids::sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::capped::Capped;
use super::facts::note;

/// Pasta em `~/.hangar` com a posição de cada conversa (`<session_key>.json`); a poda dos sidecars tira as encerradas.
pub const FOLDER: &str = "plugin-scans";
/// Do formato gravado e do que conta como servidor de plugin: mudou um dos dois, a conversa é relida do começo.
const VERSION: u32 = 1;
/// Quanto a conversa cresce entre duas gravações, e com isso o que se relê dela depois de um reinício.
const SAVE_STEP: u64 = 1 << 20;

const MARK: &[u8] = b"\"mcp_instructions_delta\"";
const PREFIX: &str = "Tools registered by the ";
const SUFFIX: &str = " plugin through $.tool.register.";

/// Bytes do fim do trecho já lido conferidos antes de continuar: o mesmo arquivo reescrito no lugar (mesmo inode)
/// não muda a identidade.
const TAIL: usize = 4096;

#[cfg(unix)]
pub(crate) type Identity = (u64, u64);
#[cfg(not(unix))]
pub(crate) type Identity = Option<std::time::SystemTime>;

/// Quem é o arquivo, estável enquanto ele só cresce: volume e inode no Unix; a data de criação nos outros,
/// porque a de modificação muda a cada linha acrescentada.
pub(crate) fn identity(metadata: &Metadata) -> Identity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (metadata.dev(), metadata.ino())
    }
    #[cfg(not(unix))]
    {
        metadata.created().ok()
    }
}

/// O que da identidade vale depois de religar a máquina: no btrfs o número do volume muda a cada montagem.
fn durable(identity: &Identity) -> String {
    #[cfg(unix)]
    {
        identity.1.to_string()
    }
    #[cfg(not(unix))]
    {
        identity.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map(|at| at.as_nanos().to_string()).unwrap_or_default()
    }
}

/// Os `size` bytes que terminam em `offset`.
fn bytes_before(file: &mut File, offset: u64, size: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; size];
    file.seek(SeekFrom::Start(offset.checked_sub(size as u64)?)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// `saved`: até onde a posição já está no disco.
#[derive(Clone, Default)]
struct Scan { offset: u64, identity: Identity, tail: Vec<u8>, servers: Vec<String>, saved: u64 }

/// O `Scan` no disco; do trecho final vai só o SHA-256, para não copiar texto da conversa.
#[derive(Deserialize, Serialize)]
struct Saved { version: u32, file: String, offset: u64, proof: String, servers: Vec<String> }

fn record(folder: &Path, path: &Path) -> PathBuf {
    folder.join(format!("{}.json", hangar_transcript::location::session_key(&path.to_string_lossy())))
}

impl Scan {
    /// O arquivo ainda é o que foi lido até `offset`: mesma identidade, não encolheu e termina nos mesmos bytes.
    fn continues(&self, file: &mut File, len: u64, identity: &Identity) -> bool {
        self.offset <= len && self.identity == *identity
            && bytes_before(file, self.offset, self.tail.len()).is_some_and(|tail| tail == self.tail)
    }

    /// A leitura de antes do reinício, se o arquivo só cresceu desde ela. Registro ausente, torto ou de outra versão
    /// vale como nenhum.
    fn restore(folder: &Path, path: &Path, file: &mut File, len: u64, identity: &Identity) -> Option<Self> {
        let raw = match std::fs::read(record(folder, path)) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                note("rust.list_plugin_scan", "", format!("unreadable:{:?}", error.kind()), "posição da leitura dos plugins ilegível; a conversa é relida");
                return None;
            }
        };
        let saved: Saved = serde_json::from_slice(&raw).ok()?;
        if saved.version != VERSION || saved.file != durable(identity) || saved.offset > len { return None; }
        let tail = bytes_before(file, saved.offset, saved.offset.min(TAIL as u64) as usize)?;
        (sha256_hex(&tail) == saved.proof).then(|| Self { offset: saved.offset, identity: *identity, tail, servers: saved.servers, saved: saved.offset })
    }

    fn save(&mut self, folder: &Path, path: &Path) {
        // Gravação que falhou espera o próximo passo: insistir seria uma tentativa por tique da lista.
        self.saved = self.offset;
        let saved = Saved { version: VERSION, file: durable(&self.identity), offset: self.offset,
            proof: sha256_hex(&self.tail), servers: self.servers.clone() };
        let written = serde_json::to_vec(&saved).map_err(std::io::Error::from)
            .and_then(|raw| std::fs::create_dir_all(folder).and_then(|()| atomic_write(&record(folder, path), &raw)));
        if let Err(error) = written {
            note("rust.list_plugin_scan", "", format!("unsaved:{:?}", error.kind()), "posição da leitura dos plugins não gravada; um reinício relê a conversa");
        }
    }

    fn remember(&mut self, line: &[u8]) {
        if line.len() >= TAIL {
            self.tail = line[line.len() - TAIL..].to_vec();
        } else {
            self.tail.extend_from_slice(line);
            let excess = self.tail.len().saturating_sub(TAIL);
            self.tail.drain(..excess);
        }
    }
}

type Scans = Mutex<Capped<PathBuf, Scan>>;
static SCANS: LazyLock<Scans> = LazyLock::new(Default::default);

/// O nome como o Claude Code o põe em `mcp__<nome>__<ferramenta>`.
fn tool_name_server(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

fn strings<'a>(attachment: &'a Map<String, Value>, key: &str) -> impl Iterator<Item = &'a str> {
    attachment.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
}

/// O servidor de um bloco `## <nome>\n<instrução>` quando a instrução é a do servidor de um plugin. Só a
/// primeira linha é a fixa: o Claude Code acrescenta parágrafos depois dela (o aviso do modo de permissão).
fn plugin_block(block: &str) -> Option<&str> {
    let (head, body) = block.split_once('\n')?;
    let first = body.trim_start().lines().next()?.trim_end();
    (first.starts_with(PREFIX) && first.ends_with(SUFFIX)).then_some(head.strip_prefix("## ")?)
}

/// Um anexo `mcp_instructions_delta`: o que saiu ou foi trocado deixa de contar; o que entrou conta se for de plugin.
fn apply_delta(servers: &mut Vec<String>, attachment: &Map<String, Value>) {
    for name in strings(attachment, "removedNames").chain(strings(attachment, "addedNames")) {
        let name = tool_name_server(name);
        servers.retain(|s| *s != name);
    }
    for name in strings(attachment, "addedBlocks").filter_map(plugin_block) {
        let name = tool_name_server(name);
        if !servers.contains(&name) { servers.push(name); }
    }
}

/// Só as linhas inteiras novas: a última, ainda sendo escrita, fica para a próxima leitura. Devolve os bytes lidos.
fn read_from(mut file: File, scan: &mut Scan) -> std::io::Result<u64> {
    file.seek(SeekFrom::Start(scan.offset))?;
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut line = Vec::new();
    let mut total = 0;
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        total += read as u64;
        if read == 0 || line.last() != Some(&b'\n') { return Ok(total); }
        scan.offset += read as u64;
        scan.remember(&line);
        if memchr::memmem::find(&line, MARK).is_none() { continue; }
        let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&line) else { continue };
        if let Some(Value::Object(attachment)) = obj.get("attachment")
            && attachment.get("type").and_then(Value::as_str) == Some("mcp_instructions_delta")
        {
            apply_delta(&mut scan.servers, attachment);
        }
    }
}

/// Os servidores de plugin do transcript. A primeira leitura percorre o arquivo inteiro; as seguintes, também depois
/// de um reinício, só o que ele ganhou. Arquivo trocado (outra identidade, menor ou com outro fim no trecho lido) é
/// relido do começo.
pub fn plugin_tool_servers(home: &Path, path: &Path) -> Vec<String> {
    scan_transcript(&SCANS, &home.join(".hangar").join(FOLDER), path).0
}

/// Os servidores e quantos bytes de linhas foram lidos para chegar a eles.
fn scan_transcript(scans: &Scans, folder: &Path, path: &Path) -> (Vec<String>, u64) {
    let Ok(mut file) = File::open(path) else { return Default::default() };
    let Ok(metadata) = file.metadata() else { return Default::default() };
    let (len, id) = (metadata.len(), identity(&metadata));
    let last = scans.lock().unwrap_or_else(|e| e.into_inner()).get(path).cloned();
    // O registro no disco é mais velho que a memória: arquivo que ela já recusou não volta por ele.
    let restored = if last.is_none() { Scan::restore(folder, path, &mut file, len, &id) } else { None };
    let cached = last.filter(|s| s.continues(&mut file, len, &id));
    let known = cached.is_some();
    let mut scan = cached.or(restored).unwrap_or_else(|| Scan { identity: id, ..Scan::default() });
    let mut read = 0;
    if !known || scan.offset < len {
        // Fora do cadeado: a primeira leitura de um transcript grande não segura as outras linhas. Leitura que
        // falhou no meio aplicou parte dos anexos: vale o que o cache tem, se ainda for deste arquivo.
        read = match read_from(file, &mut scan) {
            Ok(read) => read,
            Err(_) if !known => return Default::default(),
            Err(_) => return (scans.lock().unwrap_or_else(|e| e.into_inner()).get(path).map(|s| s.servers.clone()).unwrap_or_default(), 0),
        };
        if scan.offset - scan.saved >= SAVE_STEP { scan.save(folder, path); }
        scans.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_path_buf(), scan.clone());
    }
    (scan.servers, read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    const PLUGIN: &str = "Tools registered by the pmedico plugin through $.tool.register.";

    fn delta(added: &[(&str, &str)], removed: &[&str]) -> String {
        json!({"parentUuid": null, "isSidechain": false, "attachment": {"type": "mcp_instructions_delta",
            "addedNames": added.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "addedBlocks": added.iter().map(|(name, body)| format!("## {name}\n{body}")).collect::<Vec<_>>(),
            "removedNames": removed}, "type": "attachment", "uuid": "u", "timestamp": "2026-10-14T00:00:00.000Z"}).to_string()
    }

    fn apply(servers: &mut Vec<String>, line: &str) {
        let obj: Value = serde_json::from_str(line).unwrap();
        apply_delta(servers, obj["attachment"].as_object().unwrap());
    }

    #[test]
    fn only_servers_with_the_plugin_instruction_count() {
        let mut servers = Vec::new();
        apply(&mut servers, &delta(&[("ai-memory", "Long-term memory for the current project."), ("pmedico", PLUGIN)], &[]));
        assert_eq!(servers, vec!["pmedico".to_owned()]);
    }

    #[test]
    fn only_the_first_line_of_the_block_is_the_plugin_instruction() {
        let mut servers = Vec::new();
        let extra = format!("{PLUGIN}\n\nWhile bypass permissions mode is active: use Bash.");
        let fake = format!("Servidor comum.\n{PLUGIN}");
        apply(&mut servers, &delta(&[("pmedico", &extra), ("outro", &fake)], &[]));
        assert_eq!(servers, vec!["pmedico".to_owned()], "parágrafo depois conta; instrução no meio de outra não");
    }

    #[test]
    fn a_removed_or_replaced_server_stops_counting() {
        let mut servers = vec!["pmedico".to_owned(), "kit".to_owned()];
        apply(&mut servers, &delta(&[], &["pmedico"]));
        assert_eq!(servers, vec!["kit".to_owned()]);
        apply(&mut servers, &delta(&[("kit", "Servidor comum com o mesmo nome.")], &[]));
        assert!(servers.is_empty());
    }

    #[test]
    fn names_follow_the_tool_name_rule() {
        assert_eq!(tool_name_server("meu plugin.x"), "meu_plugin_x");
        assert_eq!(tool_name_server("hangar-computer-control"), "hangar-computer-control");
        let mut servers = Vec::new();
        apply(&mut servers, &delta(&[("meu plugin", "Tools registered by the meu plugin plugin through $.tool.register.")], &[]));
        assert_eq!(servers, vec!["meu_plugin".to_owned()]);
    }

    #[test]
    fn a_transcript_without_delta_has_no_plugin_servers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        std::fs::write(&path, format!("{}\n", json!({"type": "user", "message": {"content": "oi"}}))).unwrap();
        assert!(plugin_tool_servers(dir.path(), &path).is_empty());
        assert!(plugin_tool_servers(dir.path(), &dir.path().join("ausente.jsonl")).is_empty());
    }

    #[test]
    fn the_scan_reads_only_new_whole_lines_and_restarts_on_a_shorter_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        writeln!(file, "{}", json!({"type": "user", "message": {"content": "oi"}})).unwrap();
        // Linha ainda sem o fim: o Claude Code está escrevendo e ela não conta.
        write!(file, "{}", delta(&[("pmedico", PLUGIN)], &[])).unwrap();
        file.flush().unwrap();
        assert!(plugin_tool_servers(dir.path(), &path).is_empty());
        writeln!(file).unwrap();
        file.flush().unwrap();
        assert_eq!(plugin_tool_servers(dir.path(), &path), vec!["pmedico".to_owned()]);
        writeln!(file, "{}", delta(&[], &["pmedico"])).unwrap();
        file.flush().unwrap();
        assert!(plugin_tool_servers(dir.path(), &path).is_empty());
        // Arquivo trocado por um menor: relido do começo.
        std::fs::write(&path, format!("{}\n", delta(&[("kit", "Tools registered by the kit plugin through $.tool.register.")], &[]))).unwrap();
        assert_eq!(plugin_tool_servers(dir.path(), &path), vec!["kit".to_owned()]);
    }

    #[test]
    fn a_file_replaced_by_one_of_equal_or_greater_size_is_read_from_scratch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        std::fs::write(&path, format!("{}\n", plugin("aaa"))).unwrap();
        assert_eq!(plugin_tool_servers(dir.path(), &path), vec!["aaa".to_owned()]);
        // Outro arquivo, por rename, do mesmo tamanho: sem o delta que removia "aaa", ele não pode sobrar.
        let other = dir.path().join("novo.jsonl");
        std::fs::write(&other, format!("{}\n", plugin("bbb"))).unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert_eq!(plugin_tool_servers(dir.path(), &path), vec!["bbb".to_owned()]);
        // Reescrito no lugar (mesmo inode), maior: também relido do começo.
        std::fs::write(&path, format!("{}\n{}\n", plugin("ccc"), plugin("ddd"))).unwrap();
        assert_eq!(plugin_tool_servers(dir.path(), &path), vec!["ccc".to_owned(), "ddd".to_owned()]);
        // Reescrito no lugar com o mesmo tamanho exato.
        std::fs::write(&path, format!("{}\n{}\n", plugin("eee"), plugin("fff"))).unwrap();
        assert_eq!(plugin_tool_servers(dir.path(), &path), vec!["eee".to_owned(), "fff".to_owned()]);
    }

    /// Linha que sozinha faz a conversa passar do passo de gravação.
    fn padding() -> String { json!({"type": "user", "message": {"content": "x".repeat(SAVE_STEP as usize)}}).to_string() }

    fn plugin(name: &str) -> String {
        delta(&[(name, &format!("Tools registered by the {name} plugin through $.tool.register."))], &[])
    }

    fn append(path: &Path, line: &str) -> u64 {
        writeln!(std::fs::OpenOptions::new().append(true).open(path).unwrap(), "{line}").unwrap();
        line.len() as u64 + 1
    }

    /// A leitura de um servidor recém-iniciado: só o disco lembra das anteriores.
    fn after_restart(folder: &Path, path: &Path) -> (Vec<String>, u64) { scan_transcript(&Scans::default(), folder, path) }

    #[test]
    fn after_a_restart_only_what_the_conversation_gained_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let (path, folder) = (dir.path().join("s.jsonl"), dir.path().join(FOLDER));
        std::fs::write(&path, format!("{}\n{}\n", plugin("aaa"), padding())).unwrap();
        let len = std::fs::metadata(&path).unwrap().len();
        assert_eq!(after_restart(&folder, &path), (vec!["aaa".to_owned()], len));
        assert_eq!(after_restart(&folder, &path), (vec!["aaa".to_owned()], 0));
        let gained = append(&path, &plugin("bbb"));
        assert_eq!(after_restart(&folder, &path), (vec!["aaa".to_owned(), "bbb".to_owned()], gained));
        // A troca de conta move a conversa de pasta sem mexer nela.
        let moved = dir.path().join("conta").join("s.jsonl");
        std::fs::create_dir(moved.parent().unwrap()).unwrap();
        std::fs::rename(&path, &moved).unwrap();
        assert_eq!(after_restart(&folder, &moved), (vec!["aaa".to_owned(), "bbb".to_owned()], gained));
    }

    #[test]
    fn a_file_the_memory_refused_does_not_come_back_from_the_older_record() {
        let dir = tempfile::tempdir().unwrap();
        let (path, folder) = (dir.path().join("s.jsonl"), dir.path().join(FOLDER));
        let scans = Scans::default();
        std::fs::write(&path, format!("{}\n{}\n", plugin("aaa"), padding())).unwrap();
        scan_transcript(&scans, &folder, &path);
        append(&path, &plugin("ccc"));
        scan_transcript(&scans, &folder, &path);
        // Reescrito no lugar: até a posição gravada só o começo muda, e o registro sozinho o aceitaria.
        std::fs::write(&path, format!("{}\n{}\n{}\n", plugin("bbb"), padding(), plugin("ddd"))).unwrap();
        let len = std::fs::metadata(&path).unwrap().len();
        assert_eq!(scan_transcript(&scans, &folder, &path), (vec!["bbb".to_owned(), "ddd".to_owned()], len));
    }

    #[test]
    fn after_a_restart_a_replaced_or_shorter_file_is_read_from_scratch() {
        let dir = tempfile::tempdir().unwrap();
        let (path, folder) = (dir.path().join("s.jsonl"), dir.path().join(FOLDER));
        let saved = format!("{}\n{}\n", plugin("aaa"), padding());
        let rewritten = format!("{}\n{}\n{}\n", padding(), plugin("ccc"), padding());
        let shorter = format!("{}\n", plugin("ddd"));
        std::fs::write(&path, &saved).unwrap();
        after_restart(&folder, &path);
        // Outro arquivo no mesmo caminho, com o mesmo tamanho e o mesmo fim: só a identidade difere. No NTFS o
        // arquivo renomeado pode herdar a data de criação do substituído, e aí só o trecho final distingue.
        #[cfg(unix)]
        {
            let renamed = format!("{}\n{}\n", plugin("bbb"), padding());
            let other = dir.path().join("novo.jsonl");
            std::fs::write(&other, &renamed).unwrap();
            std::fs::rename(&other, &path).unwrap();
            assert_eq!(after_restart(&folder, &path), (vec!["bbb".to_owned()], renamed.len() as u64));
        }
        // Reescrito no lugar: a identidade é a mesma e o trecho final difere.
        std::fs::write(&path, &rewritten).unwrap();
        assert_eq!(after_restart(&folder, &path), (vec!["ccc".to_owned()], rewritten.len() as u64));
        std::fs::write(&path, &shorter).unwrap();
        assert_eq!(after_restart(&folder, &path), (vec!["ddd".to_owned()], shorter.len() as u64));
    }

    #[test]
    fn a_missing_broken_or_other_version_record_is_read_from_scratch() {
        let dir = tempfile::tempdir().unwrap();
        let (path, folder) = (dir.path().join("s.jsonl"), dir.path().join(FOLDER));
        std::fs::write(&path, format!("{}\n{}\n", plugin("aaa"), padding())).unwrap();
        let whole = (vec!["aaa".to_owned()], std::fs::metadata(&path).unwrap().len());
        after_restart(&folder, &path);
        let saved = record(&folder, &path);
        let mut other: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
        other["version"] = json!(VERSION + 1);
        for broken in [other.to_string(), "{".to_owned(), String::new()] {
            std::fs::write(&saved, broken).unwrap();
            assert_eq!(after_restart(&folder, &path), whole);
            assert_eq!(after_restart(&folder, &path), (whole.0.clone(), 0), "a releitura regrava o registro");
        }
        std::fs::remove_file(&saved).unwrap();
        assert_eq!(after_restart(&folder, &path), whole);
    }

    #[test]
    fn the_position_is_saved_once_per_step_and_not_per_line() {
        let dir = tempfile::tempdir().unwrap();
        let (path, folder) = (dir.path().join("s.jsonl"), dir.path().join(FOLDER));
        let scans = Scans::default();
        std::fs::write(&path, format!("{}\n", plugin("aaa"))).unwrap();
        scan_transcript(&scans, &folder, &path);
        assert!(!record(&folder, &path).exists(), "conversa menor que o passo é barata de reler");
        append(&path, &padding());
        scan_transcript(&scans, &folder, &path);
        let saved = std::fs::read(record(&folder, &path)).unwrap();
        append(&path, &plugin("bbb"));
        assert_eq!(scan_transcript(&scans, &folder, &path).0, vec!["aaa".to_owned(), "bbb".to_owned()]);
        assert_eq!(std::fs::read(record(&folder, &path)).unwrap(), saved);
        append(&path, &padding());
        scan_transcript(&scans, &folder, &path);
        assert_ne!(std::fs::read(record(&folder, &path)).unwrap(), saved);
    }
}
