//! Teste isolado: esvazia o PATH do processo para o `git` não iniciar.
use crate::fake::{OWNER, client};
use crate::workspace_fixture::{self, refusal};

use std::ffi::OsString;

#[test]
fn unavailable_answers_503_with_reason() {
    if crate::run_in_isolated_process(module_path!(), "unavailable_answers_503_with_reason", "HANGAR_ISOLATED_WORKSPACE_UNAVAILABLE") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    struct RestorePath(Option<OsString>);
    impl Drop for RestorePath {
        fn drop(&mut self) {
            // SAFETY: único teste deste binário, após o encerramento do runtime Tokio.
            unsafe {
                match &self.0 {
                    Some(v) => std::env::set_var("PATH", v),
                    None => std::env::remove_var("PATH"),
                }
            }
        }
    }
    let _restore = RestorePath(std::env::var_os("PATH"));
    // SAFETY: único teste deste binário, antes de iniciar o runtime Tokio.
    unsafe { std::env::set_var("PATH", empty.path()) };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let f = workspace_fixture::fixture(dir.path()).await;
        let response = client()
            .get(format!("http://{}/api/sessions/fixture/branches", f.addr))
            .bearer_auth(OWNER)
            .send()
            .await
            .unwrap();
        let body = refusal(response, "workspace_unavailable").await;
        assert!(body["detail"]["params"]["motivo"].as_str().is_some_and(|m| m.contains("git")), "{body}");
        assert_eq!(f.diag("rust.workspace_failed").await["codigo"], "workspace_unavailable");
    });
}
