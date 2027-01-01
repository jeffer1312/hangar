//! Troca de caminhos entre o checkout da origem e a cópia.
use std::path::{Component, Path};

/// Caminho relativo que não sai da pasta.
pub fn inside(path: &str) -> bool {
    Path::new(path).components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// Troca `from` por `to` só quando o caminho termina ali: `/h/app` não mexe em `/h/app-extra`.
pub fn replace_root(text: &[u8], from: &str, to: &str) -> Vec<u8> {
    let from = from.trim_end_matches('/').as_bytes();
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while !from.is_empty() && at + from.len() <= text.len() {
        let Some(found) = text[at..].windows(from.len()).position(|window| window == from) else { break };
        let (start, end) = (at + found, at + found + from.len());
        let part_of_name = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
        let free = |at: usize| at == 0 || !(part_of_name(&text[at - 1]) || text[at - 1] == b'/');
        // `-L/h/app/lib`: a opção de uma letra vem colada no caminho.
        let starts = free(start) || (start >= 2 && text[start - 2] == b'-' && text[start - 1].is_ascii_alphabetic() && free(start - 2));
        let ends = text.get(end).is_none_or(|b| !part_of_name(b));
        out.extend_from_slice(&text[at..start]);
        out.extend_from_slice(if starts && ends { to.as_bytes() } else { from });
        at = end;
    }
    out.extend_from_slice(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_whole_folder_is_replaced() {
        let swap = |text: &str| String::from_utf8(replace_root(text.as_bytes(), "/h/app", "/c/app.1")).unwrap();
        assert_eq!(swap("--> /h/app/src/a.rs:3 e '/h/app'"), "--> /c/app.1/src/a.rs:3 e '/c/app.1'");
        assert_eq!(swap("/h/app-extra/a /x/h/app/b /h/app2"), "/h/app-extra/a /x/h/app/b /h/app2");
        assert_eq!(swap("-L/h/app/lib -I/h/app2 x-L/h/app"), "-L/c/app.1/lib -I/h/app2 x-L/h/app");
        assert_eq!(swap("nada"), "nada");
    }

    #[test]
    fn a_path_that_climbs_is_outside() {
        assert!(inside("") && inside("crates/a") && inside("./a"));
        assert!(!inside("../a") && !inside("a/../../b") && !inside("/etc"));
    }
}
