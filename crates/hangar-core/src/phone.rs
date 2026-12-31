//! O nono dígito do celular brasileiro nos JIDs do WhatsApp: ele registra as contas antigas sem o dígito, e a pessoa digita com.

const DIRECT: &str = "@s.whatsapp.net";

/// O número sem o nono dígito; o que não é celular brasileiro com ele fica como veio.
pub fn without_ninth_digit(number: &str) -> String {
    match number.as_bytes() {
        [b'5', b'5', _, _, b'9', b'6'..=b'9', ..] if number.len() == 13 => format!("{}{}", &number[..4], &number[5..]),
        _ => number.to_owned(),
    }
}

/// Os dois são a mesma conversa: com ou sem o nono dígito, e com ou sem o sufixo da conversa direta.
pub fn same_jid(a: &str, b: &str) -> bool {
    let number = |jid: &str| without_ninth_digit(jid.strip_suffix(DIRECT).unwrap_or(jid));
    number(a) == number(b)
}

/// A outra forma do JID de um celular brasileiro, sem o nono dígito ou com ele; `None` para o resto.
pub fn other_ninth_digit(jid: &str) -> Option<String> {
    let number = jid.strip_suffix(DIRECT).filter(|number| number.bytes().all(|b| b.is_ascii_digit()))?;
    let short = without_ninth_digit(number);
    if short != number {
        return Some(format!("{short}{DIRECT}"));
    }
    match number.as_bytes() {
        [b'5', b'5', _, _, b'6'..=b'9', ..] if number.len() == 12 => Some(format!("{}9{}{DIRECT}", &number[..4], &number[4..])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brazilian_mobile_matches_with_and_without_the_ninth_digit() {
        let (long, short) = ("5562999990001@s.whatsapp.net", "556299990001@s.whatsapp.net");
        assert!(same_jid(long, short) && same_jid(short, long) && same_jid(long, long));
        assert_eq!(other_ninth_digit(long).as_deref(), Some(short));
        assert_eq!(other_ninth_digit(short).as_deref(), Some(long));
        assert!(same_jid("5562999990001", short), "só os algarismos também valem");
        assert!(!same_jid(long, "5562999990002@s.whatsapp.net") && !same_jid("1203630@g.us", "1203630@s.whatsapp.net"));
        for other in ["556232330001@s.whatsapp.net", "351912345678@s.whatsapp.net", "1203630@g.us", "77@lid"] {
            assert_eq!(other_ninth_digit(other), None, "{other}");
        }
    }
}
