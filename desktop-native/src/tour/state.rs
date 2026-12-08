//! O que a pessoa já viu do tour e das dicas, em `tour.json` na pasta de `appearance.json`. O formato é o do
//! `/api/tour-progress` (`crates/hangar-server/src/tour_progress.rs`) e a junção é a mesma: nunca desfaz o que algum
//! aparelho já viu.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Mutex};

/// A ordem das variantes é a da junção: `done` vence `skipped`, e `None` perde para os dois.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome { Skipped, Done }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Switch { pub on: bool, pub at: String }

impl Switch {
    /// Agora, com o fuso local: a comparação é pelo instante, não pelo texto.
    pub fn now(on: bool) -> Self { Self { on, at: chrono::Local::now().to_rfc3339() } }

    fn instant(&self) -> Option<chrono::DateTime<chrono::FixedOffset>> { chrono::DateTime::parse_from_rfc3339(&self.at).ok() }
}

/// Os nomes no JSON são os do arquivo e do `/api/tour-progress`: mudam só com os dois lados.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Seen {
    #[serde(default)] pub tour: Option<Outcome>,
    #[serde(default)] pub tips: BTreeSet<String>,
    #[serde(default, rename = "tips_off")] pub tips_switch: Option<Switch>,
}

impl Seen {
    pub fn merge(&mut self, other: Seen) {
        self.tour = self.tour.max(other.tour);
        self.tips.extend(other.tips);
        if let Some(theirs) = other.tips_switch {
            let newer = match &self.tips_switch {
                Some(ours) => theirs.instant() > ours.instant(),
                None => true,
            };
            if newer { self.tips_switch = Some(theirs); }
        }
    }

    pub fn tips_off(&self) -> bool { self.tips_switch.as_ref().is_some_and(|s| s.on) }

    /// A versão da visão geral já vista: a maior marca `tour-version:N` em `tips` (que é união e nunca desfaz); visto sem
    /// marca é a versão 1, de antes das marcas; nunca visto, 0. A marca mora em `tips` para o servidor não mudar.
    pub fn version(&self) -> u8 {
        let marked = self.tips.iter().filter_map(|tip| tip.strip_prefix(VERSION_MARK)?.parse().ok()).max();
        marked.unwrap_or(u8::from(self.tour.is_some()))
    }
}

const VERSION_MARK: &str = "tour-version:";

pub fn version_mark(version: u8) -> String { format!("{VERSION_MARK}{version}") }

fn path() -> Option<std::path::PathBuf> { crate::appearance::tour_path() }

/// Bloqueante. Sem arquivo, nada visto; ilegível também, com o motivo de volta para o diário.
pub fn load() -> Result<Seen, String> {
    match path() { Some(path) => load_at(&path), None => Ok(Seen::default()) }
}

fn load_at(path: &std::path::Path) -> Result<Seen, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Seen::default()),
        Err(e) => return Err(format!("arquivo ilegível em {}: {e}", path.display())),
    };
    // Corrompido não se conserta sozinho e travaria toda gravação: fica ao lado e o tour recomeça limpo. Sem conseguir
    // tirá-lo do caminho, vale como ilegível: a próxima gravação o apagaria.
    serde_json::from_slice(&bytes).or_else(|e| {
        // Com a hora no nome: uma corrupção nova não apaga a guardada da anterior.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let bad = path.with_file_name(format!("tour.json.bad-{stamp}"));
        std::fs::rename(path, &bad).map_err(|moved| format!("tour.json inválido ({e}) e não movido: {moved}"))?;
        crate::log_line(&format!("tour: tour.json inválido ({e}); {}", bad.display()));
        Ok(Seen::default())
    })
}

/// Bloqueante. Só a geração mais nova grava: gravações que terminam fora de ordem deixam no arquivo a última.
pub fn save(seen: &Seen, generation: u64) -> std::io::Result<()> {
    static WRITTEN: Mutex<u64> = Mutex::new(0);
    crate::appearance::save_json(path(), generation, &WRITTEN, seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(tour: Option<Outcome>) -> Seen { Seen { tour, ..Default::default() } }

    #[test]
    fn a_corrupted_file_is_set_aside_and_the_tour_starts_clean() {
        let dir = std::env::temp_dir().join(format!("hangar-tour-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tour.json");
        std::fs::write(&file, b"{nao e json").unwrap();
        let set_aside = || std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("tour.json.bad-")).count();
        assert_eq!(load_at(&file).unwrap(), Seen::default());
        assert!(!file.exists() && set_aside() == 1, "o arquivo ruim fica ao lado, fora do caminho");
        assert_eq!(load_at(&file).unwrap(), Seen::default(), "sem arquivo, nada visto");
        std::fs::write(&file, b"{outro").unwrap();
        assert_eq!(load_at(&file).unwrap(), Seen::default());
        assert_eq!(set_aside(), 2, "a segunda corrupção não apaga a primeira");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn switch(on: bool, at: &str) -> Option<Switch> { Some(Switch { on, at: at.to_owned() }) }

    #[test]
    fn done_beats_skipped_and_skipped_beats_nothing() {
        let mut a = seen(Some(Outcome::Done));
        a.merge(seen(Some(Outcome::Skipped)));
        assert_eq!(a.tour, Some(Outcome::Done));
        let mut b = seen(Some(Outcome::Skipped));
        b.merge(seen(Some(Outcome::Done)));
        assert_eq!(b.tour, Some(Outcome::Done));
        let mut c = seen(None);
        c.merge(seen(Some(Outcome::Skipped)));
        assert_eq!(c.tour, Some(Outcome::Skipped));
        let mut d = seen(Some(Outcome::Skipped));
        d.merge(seen(None));
        assert_eq!(d.tour, Some(Outcome::Skipped));
    }

    #[test]
    fn version_is_the_highest_mark_and_one_for_a_tour_seen_before_the_marks() {
        assert_eq!(Seen::default().version(), 0);
        assert_eq!(seen(Some(Outcome::Skipped)).version(), 1);
        let mut a = Seen { tour: Some(Outcome::Done), tips: [version_mark(2)].into(), ..Default::default() };
        a.merge(Seen { tips: [version_mark(3), "tour-version:x".to_owned()].into(), ..Default::default() });
        assert_eq!(a.version(), 3, "a junção de dois aparelhos fica com a maior");
    }

    #[test]
    fn tips_are_the_union() {
        let mut a = Seen { tips: ["fila".to_owned(), "citar".to_owned()].into(), ..Default::default() };
        a.merge(Seen { tips: ["citar".to_owned(), "abas".to_owned()].into(), ..Default::default() });
        assert_eq!(a.tips, ["abas".to_owned(), "citar".to_owned(), "fila".to_owned()].into());
    }

    #[test]
    fn newest_tips_switch_wins_comparing_the_instant_across_zones() {
        // 12:00 em São Paulo é 15:00 UTC: depois das 14:30 UTC, apesar de o texto ser "menor".
        let mut a = Seen { tips_switch: switch(false, "2026-10-30T14:30:00+00:00"), ..Default::default() };
        a.merge(Seen { tips_switch: switch(true, "2026-10-30T12:00:00-03:00"), ..Default::default() });
        assert_eq!(a.tips_switch, switch(true, "2026-10-30T12:00:00-03:00"));
        let mut b = Seen { tips_switch: switch(true, "2026-10-30T12:00:00-03:00"), ..Default::default() };
        b.merge(Seen { tips_switch: switch(false, "2026-10-30T14:30:00+00:00"), ..Default::default() });
        assert_eq!(b.tips_switch, switch(true, "2026-10-30T12:00:00-03:00"));
        let mut c = Seen::default();
        c.merge(Seen { tips_switch: switch(true, "2026-10-30T12:00:00-03:00"), ..Default::default() });
        assert!(c.tips_off());
    }

    #[test]
    fn json_keeps_the_file_and_server_names() {
        let seen = Seen { tour: Some(Outcome::Skipped), tips: ["fila".to_owned()].into(), tips_switch: switch(true, "2026-10-30T12:00:00Z") };
        let json = serde_json::json!({"tour": "skipped", "tips": ["fila"], "tips_off": {"on": true, "at": "2026-10-30T12:00:00Z"}});
        assert_eq!(serde_json::to_value(&seen).unwrap(), json);
        assert_eq!(serde_json::from_value::<Seen>(json).unwrap(), seen);
        assert_eq!(serde_json::to_value(Outcome::Done).unwrap(), "done");
    }

    #[test]
    fn empty_fields_parse_back_to_nothing_seen_and_old_devices_are_ignored() {
        let old: Seen = serde_json::from_value(serde_json::json!({"tour": "done", "devices": ["ios:abc"]})).unwrap();
        assert_eq!(old, Seen { tour: Some(Outcome::Done), ..Default::default() });
        let back: Seen = serde_json::from_value(serde_json::json!({"tour": null, "tips": [], "tips_off": null})).unwrap();
        assert_eq!(back, Seen::default());
    }
}
