//! Teste isolado: liga no ambiente do processo um contador compartilhado que não abre.
use crate::fake::{OWNER, client, config, spawn_server};

use std::ffi::OsString;

/// R5-03 (`hangar-core/src/auth.rs:177`): contador indisponível é 503 com o código, para quem não é o
/// dono e também para a senha certa. A subida pelo ambiente (`Config::from_env`) já recusa esse
/// contexto; aqui o estado é montado direto, para provar o portão de cada pedido.
#[test]
fn r5_03_unavailable_counter_is_503_from_rust() {
    if crate::run_in_isolated_process(module_path!(), "r5_03_unavailable_counter_is_503_from_rust", "HANGAR_ISOLATED_AUTH_UNAVAILABLE") {
        return;
    }
    struct RestoreAuth(Option<OsString>);
    impl Drop for RestoreAuth {
        fn drop(&mut self) {
            // SAFETY: único teste deste binário, após o encerramento do runtime Tokio.
            unsafe {
                match &self.0 {
                    Some(v) => std::env::set_var("HANGAR_AUTH_CONTEXT", v),
                    None => std::env::remove_var("HANGAR_AUTH_CONTEXT"),
                }
            }
        }
    }
    let _restore = RestoreAuth(std::env::var_os("HANGAR_AUTH_CONTEXT"));
    // SAFETY: único teste deste binário, antes de iniciar o runtime Tokio.
    unsafe { std::env::set_var("HANGAR_AUTH_CONTEXT", "{}") };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let srv = spawn_server(config("127.0.0.1")).await;
        let expected = serde_json::json!({"detail": {"error_code": "auth_store_invalid", "message": "autenticação indisponível"}});
        for token in [None, Some("errado"), Some(OWNER)] {
            let put = client().put(format!("http://{srv}/api/sessions/prewarm")).header("content-type", "application/json").body("{}");
            let put = match token { Some(t) => put.bearer_auth(t), None => put };
            let response = put.send().await.unwrap();
            assert_eq!(response.status().as_u16(), 503, "token {token:?}");
            assert_eq!(response.json::<serde_json::Value>().await.unwrap(), expected, "token {token:?}");
        }
    });
}
