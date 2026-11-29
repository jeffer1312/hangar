//! Inteiros sem a redução de faixa na leitura de valores do Python.
use serde_json::Value;

/// Identidade numérica da Task sem limitar o inteiro que o Python gravou.
#[derive(Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Integer(pub num_bigint::BigInt);
impl std::fmt::Display for Integer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for Integer {
    type Err = num_bigint::ParseBigIntError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}
impl serde::Serialize for Integer {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_string()
            .parse::<serde_json::Number>()
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}
impl PartialEq<i32> for Integer {
    fn eq(&self, other: &i32) -> bool {
        self.0 == num_bigint::BigInt::from(*other)
    }
}
pub fn integer(v: &Value) -> Option<Integer> {
    match v {
        Value::Number(n) => n.to_string().parse().ok(),
        _ => None,
    }
}
/// `int(str)`: sinal e separadores só nas posições aceitas, com algarismos decimais Unicode.
pub fn literal_integer(text: &str) -> Option<Integer> {
    let text = text.trim();
    let (sign, digits) = text
        .strip_prefix('-')
        .map(|s| ("-", s))
        .or_else(|| text.strip_prefix('+').map(|s| ("", s)))
        .unwrap_or(("", text));
    let mut normalized = sign.to_owned();
    let mut previous_digit = false;
    let mut count = 0;
    for c in digits.chars() {
        if c == '_' && previous_digit {
            previous_digit = false;
            continue;
        }
        let digit = super::conductor::decimal(c)?;
        normalized.push(char::from(b'0' + digit));
        previous_digit = true;
        count += 1;
        if count > 4300 {
            return None;
        }
    }
    (previous_digit && count > 0)
        .then(|| normalized.parse().ok())
        .flatten()
}
/// A coerção da linha do tempo e dos rótulos também aceita bool e float finito.
pub fn coerced_integer(value: &Value) -> Option<Integer> {
    match value {
        Value::Bool(v) => Some(Integer(num_bigint::BigInt::from(u8::from(*v)))),
        Value::Number(n) => integer(value).or_else(|| {
            n.as_f64()
                .filter(|n| n.is_finite())
                .and_then(|n| format!("{:.0}", n.trunc()).parse().ok())
        }),
        Value::String(s) => literal_integer(s),
        _ => None,
    }
}
