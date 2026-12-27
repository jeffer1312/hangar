//! Os casos que as capturas não cobrem: o token e o nome do Tailscale torto.
use hangar_install_setup::{tailscale, token};

#[test]
fn the_token_is_48_lowercase_hex_digits() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(token::run(&[], &mut out, &mut err), 0);
    let text = String::from_utf8(out).unwrap();
    let line = text.strip_suffix('\n').unwrap();
    assert!(line.len() == 48 && line.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{text:?}");
    assert!(err.is_empty());
    assert_ne!(token::generate().unwrap(), token::generate().unwrap());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(token::run(&["x".to_owned()], &mut out, &mut err), 2);
    assert!(out.is_empty() && !err.is_empty());
}

#[test]
fn the_tailscale_name_needs_a_text_dns_name() {
    let name = |text: &str| tailscale::dns_name(text.as_bytes());
    assert_eq!(name(r#"{"Self": {"DNSName": "m.ts.net.."}}"#).as_deref(), Some("m.ts.net"));
    assert_eq!(name(r#"{"Self": {"DNSName": "..."}}"#), None);
    assert_eq!(name(r#"{"Self": {"DNSName": 3}}"#), None);
    assert_eq!(name(r#"{"Self": []}"#), None);
    assert_eq!(name("\u{feff}{\"Self\": {\"DNSName\": \"m\"}}"), None);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(tailscale::run(&["--json".to_owned()], b"{}", &mut out, &mut err), 2);
    assert!(out.is_empty() && !err.is_empty());
}
