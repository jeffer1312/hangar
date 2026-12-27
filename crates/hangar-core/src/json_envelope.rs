//! Conserva os valores brutos antes de separar o envelope do corpo tipado.
use serde::{Deserialize, Deserializer, de::{self, DeserializeOwned, MapAccess, Visitor}};
use serde_json::value::RawValue;

/// Float que atravessa o buffer do serde (enum com tag, `flatten`): com `arbitrary_precision` o
/// número chega como mapa, que `f64` recusa e `Number` aceita.
pub fn float<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    serde_json::Number::deserialize(deserializer)?
        .as_f64()
        .ok_or_else(|| de::Error::custom("número fora do alcance de f64"))
}

pub fn float32<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    float(deserializer).map(|value| value as f32)
}

pub struct Fields(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = Fields;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("um objeto JSON")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? { fields.push(field); }
                Ok(Fields(fields))
            }
        }
        deserializer.deserialize_map(Object)
    }
}

impl Fields {
    pub fn take<T: DeserializeOwned>(&mut self, name: &str) -> Result<T, String> {
        let mut positions = self.0.iter().enumerate().filter(|(_, (key, _))| key == name);
        let index = positions.next().map(|(index, _)| index).ok_or_else(|| format!("campo ausente: {name}"))?;
        if positions.next().is_some() { return Err(format!("campo duplicado: {name}")); }
        let (_, raw) = self.0.remove(index);
        serde_json::from_str(raw.get()).map_err(|error| error.to_string())
    }

    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        // O Content do serde transforma floats em mapas com arbitrary_precision. Os pares brutos
        // conservam também duplicatas para o desserializador do corpo recusá-las como antes.
        let fields = self.0.iter().map(|(key, raw)| {
            format!("{}:{}", serde_json::to_string(key).expect("chave JSON"), raw.get())
        }).collect::<Vec<_>>().join(",");
        serde_json::from_str(&format!("{{{fields}}}"))
    }
}

pub struct Envelope<T> {
    pub sessao: String,
    pub token: String,
    pub body: T,
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Envelope<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut fields = Fields::deserialize(deserializer)?;
        Ok(Self {
            sessao: fields.take("sessao").map_err(de::Error::custom)?,
            token: fields.take("token").map_err(de::Error::custom)?,
            body: fields.decode().map_err(de::Error::custom)?,
        })
    }
}

/// Emoji cortado no ditado ou na colagem chega como `\ud83d` solto, que o serde recusa: vira U+FFFD e a
/// mensagem sai, como no Python. Par completo e `\\u` literal ficam como estão.
pub fn scrub_lone_surrogates(bytes: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let escape = |at: usize| -> Option<u16> {
        let hex = bytes.get(at..at + 6)?;
        if hex[0] != b'\\' || hex[1] != b'u' { return None; }
        u16::from_str_radix(std::str::from_utf8(&hex[2..]).ok()?, 16).ok()
    };
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' { if let Some(out) = out.as_mut() { out.push(bytes[i]); } i += 1; continue; }
        let step = match escape(i) {
            Some(0xD800..=0xDBFF) if escape(i + 6).is_some_and(|low| (0xDC00..=0xDFFF).contains(&low)) => 12,
            Some(0xD800..=0xDFFF) => {
                let out = out.get_or_insert_with(|| bytes[..i].to_vec());
                out.extend_from_slice(&[b'\\', b'u', b'f', b'f', b'f', b'd']);
                i += 6; continue;
            }
            Some(_) => 6,
            None => 2.min(bytes.len() - i),
        };
        if let Some(out) = out.as_mut() { out.extend_from_slice(&bytes[i..i + step]); }
        i += step;
    }
    out.map_or(std::borrow::Cow::Borrowed(bytes), std::borrow::Cow::Owned)
}
