//! Pareamento impresso no boot e no CLI, sem iniciar o serviço.
use super::dotenv::{SettingsEnvironment, SettingsSnapshot};
use crate::share::tunnel::{self, Tailscale};
use std::io::{IsTerminal, Write};

pub struct Settings {
    pub public_url: String,
    pub bind: String,
    pub token: String,
    pub port: String,
    pub front_port: String,
}
/// A porta de um proxy na frente do servidor, por onde o aparelho novo entra. A 5173 sobrou do serviço antigo da
/// tela: quem a atende é o próprio servidor, e o firewall só libera a `CP_PORT`.
pub(crate) fn proxy_port(front_port: &str) -> Option<u16> {
    front_port.parse::<u16>().ok().filter(|port| !matches!(*port, 0 | crate::routes::VITE_PORT))
}
impl Settings {
    pub fn from_snapshot(snapshot: &SettingsSnapshot) -> Result<Self, String> {
        let value = |key, default: &str| snapshot.value(key).map(|value|value.unwrap_or_else(||default.into())).map_err(|_|format!("pairing_config_invalid: {key}"));
        let port = |key, default, empty| -> Result<String,String> {
            let raw = value(key,default)?;
            let raw = if empty && raw.trim().is_empty() { "0".into() } else { raw };
            crate::value_coercion::integer(&serde_json::Value::String(raw))
                .map(|value|value.to_string()).ok_or_else(||format!("pairing_config_invalid: {key}"))
        };
        Ok(Self {
            public_url: value("CP_PUBLIC_URL", "")?,
            bind: value("CP_LAN_BIND_IP", "127.0.0.1")?,
            token: value("CP_AUTH_TOKEN", "change-me")?,
            port: port("CP_PORT", "8765", false)?,
            front_port: port("CP_FRONT_PORT", "0", true)?,
        })
    }
    pub fn urls(&self, lan_ip: &str) -> (String,String) {
        let (front, api) = self.addresses(lan_ip);
        let pwa = format!("{front}/?token={}",token_query(&self.token));
        let native = if self.public_url.is_empty() {format!("{api}/?token={}",token_query(&self.token))} else {format!("{pwa}&api={api}")};
        (pwa,native)
    }
    /// Os endereços do front e da API, sem o token: é o que pode ir ao journal e ao log.
    pub fn addresses(&self, lan_ip: &str) -> (String,String) {
        let host = if ["127.0.0.1","localhost","::1","0.0.0.0","auto"].contains(&self.bind.as_str()) {lan_ip} else {&self.bind};
        let api = format!("http://{host}:{}",self.port);
        let front_port = proxy_port(&self.front_port).map_or_else(||self.port.clone(),|port|port.to_string());
        let front = if self.public_url.is_empty() {format!("http://{host}:{front_port}")} else {self.public_url.trim_end_matches('/').into()};
        (front,api)
    }
}

/// O endereço é do Tailscale e ele saiu desta máquina. Ainda subindo, parado ou sem resposta não é ter saído.
pub(super) async fn left_by_tailscale(tailscale: &dyn Tailscale, url: &str) -> bool {
    let on_tailnet = reqwest::Url::parse(url.trim()).is_ok_and(|url| url.host_str().is_some_and(|host| host.ends_with(".ts.net")));
    if !on_tailnet { return false; }
    match tokio::time::timeout(std::time::Duration::from_secs(2), tailscale.run(&["status", "--json"])).await {
        Ok(Err(fix)) => tunnel::confirmed_absent(&fix),
        Ok(Ok(output)) => serde_json::from_str::<serde_json::Value>(&output.stdout).is_ok_and(|status| status["BackendState"] == "NeedsLogin"),
        Err(_) => false,
    }
}

/// O endereço público do `.env`, ou vazio quando o Tailscale saiu e ele não atende. O `tailscale` fora do PATH do serviço também
/// parece ausência: endereço que atende fica.
pub(crate) async fn live_public_url(url: String) -> String {
    let dead = left_by_tailscale(&tunnel::Real, &url).await && super::network::probe(url.trim_end_matches('/')).await["estado"] != "ok";
    if dead { String::new() } else { url }
}

/// `live_public_url` para quem roda fora do servidor, pela linha de comando.
pub(super) fn drop_dead_public_url(mut settings: Settings) -> Result<Settings, String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string())?;
    settings.public_url = runtime.block_on(live_public_url(settings.public_url));
    Ok(settings)
}

/// A senha no QR vai codificada: `+`, `&`, `%` ou `#` crus quebram a leitura no celular.
pub(crate) fn token_query(token: &str) -> String {
    const SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~');
    percent_encoding::utf8_percent_encode(token, SET).to_string()
}
pub(crate) fn qr_text(url:&str)->Result<String,String> {
    let qr=qrcode::QrCode::new(url.as_bytes()).map_err(|_|"pairing_qr_invalid".to_owned())?;
    let width=qr.width();
    let mut result=String::new();
    for y in (0..width+2).step_by(2) {
        for x in 0..width+2 {
            let white=|y| y==0||x==0||y>width||x>width||qr[(x-1,y-1)]!=qrcode::Color::Dark;
            result.push(match (white(y),white(y+1)){(true,true)=>'█',(true,false)=>'▀',(false,true)=>'▄',_=>'\u{a0}'});
        }
        result.push('\n');
    }
    Ok(result)
}
/// O que o `hangar-server pairing` imprime: quem pediu leva o token, também por pipe.
pub fn print(settings:&Settings,lan_ip:&str,tty:bool,writer:&mut impl Write)->Result<(),String> {
    let (pwa,api)=settings.urls(lan_ip);
    let mut emit=|text:String| -> Result<(),String> {
        writer.write_all(text.as_bytes()).and_then(|_|writer.flush()).map_err(|e|e.to_string())
    };
    if tty {
        emit(format!("{}\n",qr_text(&pwa)?))?;
        emit(format!("  Scan with the Hangar phone app: {pwa}\n\n"))?;
        emit(format!("{}\n",qr_text(&api)?))?;
    } else {
        emit(format!("  Pareamento (leia com o app do celular): {pwa}\n\n"))?;
    }
    emit(format!("  App nativo: {api}\n\n"))
}

/// A linha automática da subida. Sem terminal ela vai ao journal ou ao log, que não podem guardar
/// o token: só os endereços, e o caminho para ver o QR.
pub fn print_boot(settings:&Settings,lan_ip:&str,tty:bool,writer:&mut impl Write)->Result<(),String> {
    if tty { return print(settings,lan_ip,tty,writer); }
    let (front,api)=settings.addresses(lan_ip);
    let text=format!("  Pareamento (leia com o app do celular): {front}/ (o QR com a senha: scripts/show-qr.sh num terminal)\n\n  App nativo: {api}/\n\n");
    writer.write_all(text.as_bytes()).and_then(|_|writer.flush()).map_err(|e|e.to_string())
}
pub fn cli(args:&[String])->std::process::ExitCode {
    let backend=match args { []=>crate::session_open::cli::backend_dir(), [flag,path] if flag=="--backend"=>Some(std::path::PathBuf::from(path)), _=>{eprintln!("uso: hangar-server pairing [--backend <pasta>]");return 2.into();} };
    let environment=SettingsEnvironment::capture();
    let home=std::env::home_dir().unwrap_or_default();
    let result=SettingsSnapshot::capture(&home,backend.as_deref(),environment)
        .map_err(|error|format!("pairing_config_unavailable: {error}"))
        .and_then(|snapshot|Settings::from_snapshot(&snapshot))
        .and_then(drop_dead_public_url)
        .and_then(|settings|print(&settings,&super::network::lan_ip(),std::io::stdout().is_terminal(),&mut std::io::stdout().lock()));
    match result {Ok(())=>0.into(),Err(error)=>{eprintln!("{error}");1.into()}}
}

#[cfg(test)]
mod tests {
    use super::{Settings, left_by_tailscale};
    use crate::share::tunnel::{Output, Tailscale};
    use futures_util::future::BoxFuture;

    struct Answer(Result<&'static str, &'static str>);
    impl Tailscale for Answer {
        fn run<'a>(&'a self, _: &'a [&'a str]) -> BoxFuture<'a, Result<Output, String>> {
            let reply = self.0.map(|text| Output { success: true, stdout: text.into(), stderr: String::new() }).map_err(str::to_owned);
            Box::pin(async move { reply })
        }
    }

    #[tokio::test]
    async fn only_tailscale_itself_says_it_left() {
        let left = async |answer, url: &str| left_by_tailscale(&Answer(answer), url).await;
        let old = "https://casa.tail1.ts.net/";
        for gone in [Err("tailscale nao encontrado"), Ok(r#"{"BackendState": "NeedsLogin", "Self": {"DNSName": ""}}"#)] {
            assert!(left(gone, old).await, "{gone:?}");
            assert!(!left(gone, "https://hangar.exemplo.com").await, "endereço próprio não depende do Tailscale");
        }
        for kept in [Err("tailscale timeout"), Ok(""), Ok(r#"{"BackendState": "Starting", "Self": {"DNSName": ""}}"#),
            Ok(r#"{"BackendState": "Running", "Self": {"DNSName": "casa.tail1.ts.net."}}"#)] {
            assert!(!left(kept, old).await, "{kept:?}");
        }
    }

    #[test]
    fn pairing_urls_encode_the_password() {
        let local = Settings { public_url: String::new(), bind: "10.0.0.5".into(), token: "a+b&c%d#".into(), port: "8765".into(), front_port: "8080".into() };
        assert_eq!(local.urls("ignored"), ("http://10.0.0.5:8080/?token=a%2Bb%26c%25d%23".into(), "http://10.0.0.5:8765/?token=a%2Bb%26c%25d%23".into()));
        let public = Settings { public_url: "https://casa.ts.net/".into(), ..local };
        assert_eq!(public.urls("ignored").1, "https://casa.ts.net/?token=a%2Bb%26c%25d%23&api=http://10.0.0.5:8765");
    }

    #[test]
    fn pairing_skips_the_port_left_by_the_old_web_service() {
        assert_eq!(["8080", "5173", "0", ""].map(super::proxy_port), [Some(8080), None, None, None]);
        let left = Settings { public_url: String::new(), bind: "10.0.0.5".into(), token: "t".into(), port: "8765".into(), front_port: "5173".into() };
        assert_eq!(left.addresses("ignored"), ("http://10.0.0.5:8765".into(), "http://10.0.0.5:8765".into()));
    }
}
