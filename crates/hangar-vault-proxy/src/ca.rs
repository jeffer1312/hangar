//! A autoridade de um comando: assina o certificado que o proxy apresenta no lugar do site.
use std::{collections::HashMap, io::{self, Write}, path::PathBuf, sync::{Arc, Mutex}};

use base64::Engine;
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, date_time_ymd};
use rustls::{ServerConfig, pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer}};

pub(crate) struct Authority {
    issuer: CertifiedIssuer<'static, KeyPair>,
    /// Um certificado por host: o comando abre várias conexões ao mesmo site.
    hosts: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

fn params(names: Vec<String>, common: &str) -> Result<CertificateParams, rcgen::Error> {
    let mut params = CertificateParams::new(names)?;
    params.distinguished_name.push(DnType::CommonName, common);
    // A chave some com o comando: a validade não protege nada, e datas fixas não dependem do relógio. Depois de 2049 o
    // formato da data muda, e há verificador que o recusa.
    params.not_before = date_time_ymd(2020, 1, 1);
    params.not_after = date_time_ymd(2049, 12, 31);
    Ok(params)
}

impl Authority {
    pub(crate) fn new() -> Result<Self, rcgen::Error> {
        let mut ca = params(Vec::new(), "Hangar")?;
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        Ok(Self { issuer: CertifiedIssuer::self_signed(ca, KeyPair::generate()?)?, hosts: Mutex::default() })
    }

    pub(crate) fn pem(&self) -> String { pem(self.issuer.der()) }

    pub(crate) fn server_config(&self, host: &str) -> Result<Arc<ServerConfig>, Box<dyn std::error::Error + Send + Sync>> {
        let mut hosts = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(config) = hosts.get(host) { return Ok(config.clone()); }
        let mut leaf = params(vec![host.to_owned()], host)?;
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        // O Python 3.13 recusa a cadeia sem o identificador da autoridade.
        leaf.use_authority_key_identifier_extension = true;
        let key = KeyPair::generate()?;
        let cert = leaf.signed_by(&key, &self.issuer)?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions()?.with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())))?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);
        hosts.insert(host.to_owned(), config.clone());
        Ok(config)
    }
}

fn pem(der: &[u8]) -> String {
    let body = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = body.as_bytes().chunks(64).filter_map(|line| std::str::from_utf8(line).ok()).collect();
    format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
}

/// O arquivo de certificados do comando; sai do disco com quem o segura.
pub(crate) struct Bundle(pub(crate) PathBuf);

impl Drop for Bundle {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.0) {
            tracing::warn!(kind = ?error.kind(), "cofre: o arquivo de certificados do proxy não saiu");
        }
    }
}

/// A autoridade daqui mais as raízes do sistema e as do ambiente: os outros sites passam direto, com o certificado deles,
/// e a maioria dos programas troca a lista do sistema pela deste arquivo.
pub(crate) fn write_bundle(own: &str, extra_roots: &[PathBuf]) -> io::Result<Bundle> {
    let mut text = own.to_owned();
    let system = rustls_native_certs::load_native_certs();
    if system.certs.is_empty() { tracing::warn!(errors = system.errors.len(), "cofre: as raízes do sistema não foram lidas"); }
    for cert in &system.certs { text.push_str(&pem(cert)); }
    for path in extra_roots {
        match std::fs::read(path) {
            Ok(roots) => { text.push('\n'); text.push_str(&String::from_utf8_lossy(&roots)); text.push('\n'); }
            Err(error) => tracing::warn!(kind = ?error.kind(), "cofre: arquivo de certificados do ambiente não foi lido"),
        }
    }
    let path = std::env::temp_dir().join(format!("hangar-ca-{}.pem", crate::placeholder::random(24)?));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path)?;
    let bundle = Bundle(path);
    file.write_all(text.as_bytes())?;
    Ok(bundle)
}
