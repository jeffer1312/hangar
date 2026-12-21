//! Tela 5: com o Connect ligado o celular entra pela conta (`by_account`) e o QR vira a opção do mesmo Wi-Fi; nos outros
//! casos, o QR do pareamento, pedido ao backend como o diálogo de pareamento já faz (`machines/pair.rs`). A escolha do
//! endereço segue o acesso escolhido: só com a Tailscale o QR leva o endereço dela (o celular sem Tailscale não abriria);
//! senão, o Wi-Fi. E a conferência da conta Tailscale pelo `tailscale status`, para a tela 4 marcar a conta sem esperar o
//! script.
use super::*;
use super::super::machines::{parse_reach, Kind, Reach, Status};
use super::run::Access;
#[cfg(test)]
use super::super::machines::Address;
use std::process::Command;

pub(crate) struct Pairing { pub url: String, pub tailscale: bool, pub svg: Vec<u8> }

/// `pairing: None`: nenhum endereço respondeu para o celular.
pub(crate) struct Offer { pub pairing: Option<Pairing>, pub connect: bool }

/// O que a tela 5 mostra. A imagem é feita na thread da janela, uma vez, e reaproveitada a cada quadro.
pub(crate) enum Qr { Idle, Loading, Shown { url: String, tailscale: bool, image: Arc<Image>, connect: bool }, NoAddress { connect: bool }, Failed(String) }

/// Quem testa o endereço é o PC, não o celular: a Tailscale só entra no QR de quem a escolheu.
pub(crate) fn pick(reach: &Reach, access: Access) -> Option<Kind> {
    let answered = |kind: Kind| reach.addresses.iter().any(|a| a.kind == kind && a.status == Status::Ok);
    let order: &[Kind] = if access == Access::Tailscale { &[Kind::Tailscale, Kind::Lan] } else { &[Kind::Lan] };
    order.iter().copied().find(|kind| answered(*kind))
}

/// Máquina ligada ao Connect: o celular entra pela conta, de qualquer rede.
pub(crate) fn offers_connect(reach: &Reach) -> bool { reach.connect.is_some() }

/// Quem escolheu o Connect e o ligou entra pela conta, e o QR vira a opção do mesmo Wi-Fi; Connect adiado, Wi-Fi de casa
/// ou Tailscale seguem com o QR.
pub(crate) fn by_account(access: Access, connect_ready: bool) -> bool { access == Access::Connect && connect_ready }

pub(crate) async fn load(api: Api, access: Access) -> Result<Offer, String> {
    let value = api.server_read(&["alcance"], &[], 30).await.map_err(|e| Hangar::failure(&e))?;
    let reach = parse_reach(&value).ok_or_else(|| tr("invalid_response"))?;
    let connect = offers_connect(&reach);
    let Some(kind) = pick(&reach, access) else { return Ok(Offer { pairing: None, connect }) };
    let value = api.server_read(&["alcance", "pareamento"], &[("endereco", kind.raw())], 15).await.map_err(|e| Hangar::failure(&e))?;
    match (value.get("url").and_then(Value::as_str), value.get("qr_svg").and_then(Value::as_str)) {
        (Some(url), Some(svg)) => Ok(Offer { pairing: Some(Pairing { url: url.to_owned(), tailscale: kind == Kind::Tailscale, svg: svg.as_bytes().to_vec() }), connect }),
        _ => Err(tr("invalid_response")),
    }
}

/// O `tailscale status` preso deixaria a conferência da conta marcada como em andamento para sempre.
const STATUS_LIMIT: Duration = Duration::from_secs(15);

pub(crate) fn tailscale_running(json: &str) -> bool {
    serde_json::from_str::<Value>(json).ok().and_then(|v| v.get("BackendState")?.as_str().map(|state| state == "Running")).unwrap_or(false)
}

pub(crate) fn tailscale_status() -> bool {
    let path = super::system::refreshed_path();
    let Some(program) = super::system::find_program("tailscale", &path) else { return false };
    super::system::output_within(super::system::hidden(&mut Command::new(program)).args(["status", "--json"]).env("PATH", &path), STATUS_LIMIT)
        .is_ok_and(|out| tailscale_running(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob da gpui_kit (via `use super::*`) traz um `test` que colide com o atributo padrão.
    use core::prelude::v1::test;

    fn reach(list: &[(Kind, Status)]) -> Reach {
        Reach { loopback: false, bind: String::new(), connect: None,
            addresses: list.iter().map(|&(kind, status)| Address { kind, url: format!("https://{kind:?}"), status, ms: Some(10) }).collect() }
    }

    #[test]
    fn tailscale_wins_only_for_who_chose_it() {
        let both = reach(&[(Kind::Lan, Status::Ok), (Kind::Tailscale, Status::Ok)]);
        assert_eq!(pick(&both, Access::Tailscale), Some(Kind::Tailscale));
        assert_eq!(pick(&reach(&[(Kind::Lan, Status::Ok), (Kind::Tailscale, Status::Failed)]), Access::Tailscale), Some(Kind::Lan));
        // Wi-Fi de casa e Connect: o QR é o da rede local, mesmo com um `tailscale serve` antigo respondendo.
        assert_eq!(pick(&both, Access::Home), Some(Kind::Lan));
        assert_eq!(pick(&both, Access::Connect), Some(Kind::Lan));
        assert_eq!(Kind::Lan.raw(), "rede_local");
        assert_eq!(pick(&reach(&[(Kind::Tailscale, Status::Ok)]), Access::Connect), None);
        assert_eq!(pick(&reach(&[(Kind::Here, Status::Ok), (Kind::Public, Status::Ok), (Kind::Lan, Status::Unset)]), Access::Tailscale), None);
    }

    #[test]
    fn phone_setup_offers_connect_when_linked() {
        let linked = parse_reach(&serde_json::json!({"enderecos": [{"tipo": "rede_local", "url": "http://10.0.0.2:8765", "estado": "ok"}],
            "connect": "https://mesa.conta.connect.hangar.dev.br"})).expect("formato do /api/alcance");
        assert!(offers_connect(&linked));
        assert_eq!(pick(&linked, Access::Connect), Some(Kind::Lan), "o Connect não mexe nos endereços");
        let unlinked = parse_reach(&serde_json::json!({"enderecos": [], "connect": null})).expect("formato do /api/alcance");
        assert!(!offers_connect(&unlinked));
    }

    #[test]
    fn phone_goes_by_account_only_with_connect_on() {
        assert!(by_account(Access::Connect, true));
        // "Fazer depois" ou ligação que não terminou: o QR de sempre.
        assert!(!by_account(Access::Connect, false));
        // A máquina já ligada ao Connect por outro caminho não muda o QR de quem escolheu outro acesso.
        assert!(!by_account(Access::Home, true));
        assert!(!by_account(Access::Tailscale, true));
    }

    #[test]
    fn tailscale_status_needs_running_backend() {
        assert!(tailscale_running(r#"{"BackendState":"Running","Self":{}}"#));
        assert!(!tailscale_running(r#"{"BackendState":"NeedsLogin"}"#));
        assert!(!tailscale_running("não é json"));
    }
}
