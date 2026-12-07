//! Provas CLI da orquestração (`skills/orquestrar/scripts/orq`, `vigia.sh` e `provider-info`),
//! portadas das suítes `backend/tests/test_orq_{plano,patch,revisao,storage_cli,readonly,vigia,advance,condutor}.py`.

#[cfg(unix)]
mod advance;
#[cfg(unix)]
mod condutor;
#[cfg(unix)]
mod plano_patch_revisao;
#[cfg(unix)]
mod storage_readonly_vigia;

#[cfg(unix)]
pub(self) mod harness {
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    pub type EnvMap = BTreeMap<String, String>;

    pub struct CmdOut {
        pub code: i32,
        pub stdout: String,
        pub stderr: String,
    }

    pub fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
    }

    pub fn orq_script() -> PathBuf {
        repo_root().join("skills/orquestrar/scripts/orq")
    }

    pub fn vigia_script() -> PathBuf {
        repo_root().join("skills/orquestrar/scripts/vigia.sh")
    }

    pub fn server_bin() -> PathBuf {
        PathBuf::from(env!("CARGO_BIN_EXE_hangar-server"))
    }

    /// Envio falso em `/bin/sh`: registra cada chamada em `$FAKE_LOG`, suporta `$FAKE_FAIL`,
    /// `$HANGAR_SEND_PAINEL=1` e `--new` gravando o sidecar em `$HOME/.hangar/claude-headless`.
    pub const FAKE_SEND_SH: &str = r#"#!/bin/sh
set -u
printf '%s\n' "$*" >> "$FAKE_LOG" || exit 1
if [ -n "${FAKE_FAIL:-}" ] && [ "${1:-}" = "$FAKE_FAIL" ]; then
    exit 1
fi
if [ "${HANGAR_SEND_PAINEL:-}" = "1" ]; then
    printf '%s\n' "${1:-}" >> "${FAKE_LOG}.painel"
fi
if [ "${1:-}" = "--new" ]; then
    name=$2
    shift 2
    provider=claude
    model=""
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --provider) provider=$2; shift 2 ;;
            --model) model=$2; shift 2 ;;
            *) shift ;;
        esac
    done
    if [ -n "${FAKE_BORN_MODEL:-}" ]; then
        model=$FAKE_BORN_MODEL
    fi
    side="$HOME/.hangar/claude-headless"
    mkdir -p "$side"
    if [ -n "$model" ]; then
        model_json="\"$model\""
    else
        model_json="null"
    fi
    printf '{"name":"%s","provider":"%s","key":"fake-%s","model":%s}\n' \
        "$name" "$provider" "$name" "$model_json" > "$side/$name.json"
fi
"#;

    pub fn base_env(root: &Path, orq_dir: &Path) -> (EnvMap, PathBuf) {
        let log = root.join("sent.log");
        let fake = root.join("fake-send");
        crate::write_executable(&fake, FAKE_SEND_SH);
        let nt = root.join("nt-bin");
        std::fs::create_dir_all(&nt).unwrap();
        crate::write_executable(&nt.join("tmux"), "#!/bin/sh\nexit 1\n");

        let mut env: EnvMap = std::env::vars().collect();
        let path_now = env.get("PATH").cloned().unwrap_or_default();
        env.insert("PATH".into(), format!("{}:{path_now}", nt.display()));
        env.insert("CP_RUST_SERVER_BIN".into(), server_bin().display().to_string());
        env.insert("ORQ_DIR".into(), orq_dir.display().to_string());
        env.insert("ORQ_SEND".into(), fake.display().to_string());
        env.insert("FAKE_LOG".into(), log.display().to_string());
        env.insert("ORQ_JEV".into(), "off".into());
        env.insert("HOME".into(), root.display().to_string());
        env.insert("USERPROFILE".into(), root.display().to_string());
        env.insert("CLAUDE_CONFIG_DIR".into(), root.join(".claude").display().to_string());
        env.insert("ORQ_WHOAMI".into(), "false".into());
        env.insert("TYPESAFE_API_KEY".into(), String::new());
        env.insert("ORQ_JEV_URL".into(), String::new());
        env.insert("JEV_ENDPOINT".into(), String::new());
        env.insert("JEV_MODEL".into(), String::new());
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.remove("HANGAR_SEND_PAINEL");
        env.remove("FAKE_FAIL");
        env.remove("FAKE_BORN_MODEL");
        (env, log)
    }

    pub fn with_env(env: &EnvMap, extra: &[(&str, &str)]) -> EnvMap {
        let mut next = env.clone();
        for (k, v) in extra {
            next.insert((*k).into(), (*v).into());
        }
        next
    }

    pub fn run_orq(env: &EnvMap, args: &[&str]) -> CmdOut {
        let out = Command::new(orq_script())
            .args(args)
            .env_clear()
            .envs(env)
            .output()
            .expect("falha ao executar skills/orquestrar/scripts/orq");
        CmdOut {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    pub fn run_orq_ok(env: &EnvMap, args: &[&str]) -> String {
        let r = run_orq(env, args);
        assert_eq!(r.code, 0, "orq {args:?} falhou (rc={}):\nstdout: {}\nstderr: {}", r.code, r.stdout, r.stderr);
        r.stdout
    }

    pub fn write_whoami(dir: &Path, name: &str, aviso: bool) -> String {
        let f = dir.join(format!("whoami-{name}"));
        let extra = if aviso {
            "echo \"aviso: sessão sem CP_SESSION_NAME válido\" >&2\n"
        } else {
            ""
        };
        crate::write_executable(&f, format!("#!/bin/sh\n[ \"$1\" = \"--whoami\" ] || exit 9\n{extra}echo \"{name}\"\n"));
        f.display().to_string()
    }

    pub fn write_failing_send(dir: &Path, stderr_msg: Option<&str>) -> String {
        let f = dir.join("send-falho");
        let body = match stderr_msg {
            Some(msg) => format!("#!/bin/sh\necho '{msg}' >&2\nexit 3\n"),
            None => "#!/bin/sh\nexit 3\n".to_string(),
        };
        crate::write_executable(&f, body);
        f.display().to_string()
    }

    pub fn git(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("falha ao executar git");
        assert!(
            out.status.success(),
            "git {:?} falhou em {}:\nstdout: {}\nstderr: {}",
            args,
            repo.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    pub fn init_git_repo(dir: &Path, branch: Option<&str>) {
        std::fs::create_dir_all(dir).unwrap();
        match branch {
            Some(b) => git(dir, &["init", "-q", "-b", b]),
            None => git(dir, &["init", "-q"]),
        };
        git(dir, &["config", "user.email", "t@t"]);
        git(dir, &["config", "user.name", "t"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
    }

    pub fn freeze_stash(repo: &Path, file: &str, content: &str) -> String {
        std::fs::write(repo.join(file), content).unwrap();
        git(repo, &["add", file]);
        let h = git(repo, &["stash", "create"]);
        git(repo, &["stash", "store", "-m", "round", &h]);
        h
    }

    pub fn branch_commit(repo: &Path, name: &str, file: &str, content: &str) -> String {
        git(repo, &["checkout", "-q", "-b", name, "main"]);
        std::fs::write(repo.join(file), content).unwrap();
        git(repo, &["add", file]);
        git(repo, &["commit", "-qm", name]);
        let h = git(repo, &["rev-parse", "HEAD"]);
        git(repo, &["checkout", "-q", "main"]);
        h
    }

    pub fn install_failing_hook(repo: &Path, name: &str) {
        let hooks = repo.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        crate::write_executable(&hooks.join(name), "#!/bin/sh\nexit 1\n");
        git(repo, &["config", "core.hooksPath", &hooks.display().to_string()]);
    }

    pub fn sent_lines(log: &Path) -> Vec<String> {
        if !log.exists() {
            return Vec::new();
        }
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    pub fn read_jsonl(path: &Path) -> Vec<Value> {
        if !path.exists() {
            return Vec::new();
        }
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    pub fn read_json(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    pub fn timeline_lines(dir: &Path) -> Vec<Value> {
        let name = dir.file_name().unwrap().to_string_lossy();
        read_jsonl(&dir.join(format!("timeline-{name}.jsonl")))
    }

    pub fn registro_bodies(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("registro.md"))
            .unwrap()
            .lines()
            .filter_map(|l| l.split_once(" · ").map(|(_, body)| body.to_owned()))
            .collect()
    }

    pub fn wait_until(mut pred: impl FnMut() -> bool) -> bool {
        let (_tx, rx) = mpsc::channel::<()>();
        for _ in 0..300 {
            if pred() {
                return true;
            }
            let _ = rx.recv_timeout(Duration::from_millis(50));
        }
        pred()
    }

    /// Jev HTTP falso em loopback, sem Python nem runtime assíncrono pesado.
    pub struct JevState {
        pub status: u16,
        pub resp: Value,
        pub cut: bool,
        pub body: Option<Value>,
        pub auth: Option<String>,
    }

    pub struct FakeJev {
        pub url: String,
        pub state: Arc<Mutex<JevState>>,
        stop: Arc<AtomicBool>,
        addr: std::net::SocketAddr,
    }

    impl FakeJev {
        pub fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let state = Arc::new(Mutex::new(JevState {
                status: 200,
                resp: json!({}),
                cut: false,
                body: None,
                auth: None,
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let st = state.clone();
            let flag = stop.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(mut stream) = stream else { break };
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        match stream.read(&mut tmp) {
                            Ok(0) | Err(_) => break None,
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break Some(pos + 4);
                                }
                            }
                        }
                    };
                    let Some(hend) = header_end else { continue };
                    let header_text = String::from_utf8_lossy(&buf[..hend]);
                    let mut content_len = 0usize;
                    let mut auth = None;
                    for line in header_text.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            let kl = k.trim().to_ascii_lowercase();
                            if kl == "content-length" {
                                content_len = v.trim().parse().unwrap_or(0);
                            } else if kl == "authorization" {
                                auth = Some(v.trim().to_owned());
                            }
                        }
                    }
                    while buf.len() < hend + content_len {
                        match stream.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let body_bytes = &buf[hend..buf.len().min(hend + content_len)];
                    let parsed_body = serde_json::from_slice::<Value>(body_bytes).ok();

                    let (status, out_bytes, cut) = {
                        let mut guard = st.lock().unwrap();
                        guard.body = parsed_body;
                        guard.auth = auth;
                        let payload = json!({"answers": guard.resp}).to_string().into_bytes();
                        (guard.status, payload, guard.cut)
                    };
                    let advertised_len = if cut { out_bytes.len() + 100 } else { out_bytes.len() };
                    let resp_head = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {advertised_len}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp_head.as_bytes());
                    let _ = stream.write_all(&out_bytes);
                    let _ = stream.flush();
                }
            });
            Self {
                url: format!("http://127.0.0.1:{}/v1/systemone", addr.port()),
                state,
                stop,
                addr,
            }
        }

        pub fn set_resp(&self, resp: Value) {
            self.state.lock().unwrap().resp = resp;
        }

        pub fn set_status(&self, status: u16) {
            self.state.lock().unwrap().status = status;
        }

        pub fn set_cut(&self, cut: bool) {
            self.state.lock().unwrap().cut = cut;
        }

        pub fn last_body(&self) -> Option<Value> {
            self.state.lock().unwrap().body.clone()
        }

        pub fn last_auth(&self) -> Option<String> {
            self.state.lock().unwrap().auth.clone()
        }

        pub fn env(&self, base: &EnvMap, mode: &str) -> EnvMap {
            with_env(base, &[("ORQ_JEV", mode), ("ORQ_JEV_URL", &self.url), ("TYPESAFE_API_KEY", "k")])
        }
    }

    impl Drop for FakeJev {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = std::net::TcpStream::connect(self.addr);
        }
    }

    pub fn jev_answers(choice: &str, p: f64, veto: f64, overrides: &[(&str, f64)]) -> Value {
        let mut map = serde_json::Map::new();
        map.insert(
            "kind".into(),
            json!({"choice": choice, "probabilities": { choice: p }}),
        );
        for k in ["context", "user", "problem", "deviation"] {
            let v = overrides.iter().find(|(ok, _)| *ok == k).map(|(_, ov)| *ov).unwrap_or(veto);
            map.insert(k.into(), json!({"noul": v}));
        }
        Value::Object(map)
    }
}
