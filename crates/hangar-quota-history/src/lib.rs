//! As leituras da cota de 7 dias guardadas ao longo da semana, para a tela desenhar a curva do uso. O arquivo fica
//! ao lado do cache de cotas: `{"<id da linha de cota>": [[ts, pct, reset_ts], ...]}`. As semanas já renovadas ficam
//! por mais `PAST_WEEKS`, uma leitura por hora, para comparar a semana atual com elas no mesmo ponto.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub const WEEK_SECS: f64 = 7.0 * 86400.0;
/// Quantas semanas renovadas a comparação alcança.
pub const PAST_WEEKS: usize = 4;
/// Uma leitura por intervalo do cache de cotas na semana em curso e uma por hora nas renovadas.
const MAX_POINTS: usize = 2016 + PAST_WEEKS * 168;
/// O `reset_ts` do Codex sai de "segundos até renovar" e varia alguns segundos entre leituras da mesma janela.
const SAME_WINDOW_SECS: f64 = 3600.0;

type Doc = BTreeMap<String, Vec<[f64; 3]>>;

pub fn path(quota_cache: &Path) -> PathBuf {
    quota_cache.with_file_name("quota-history.json")
}

/// A janela de 7 dias da conta inteira numa linha de cota: `(pct, reset_ts)`. A janela por modelo fica de fora.
pub fn week_window(row: &Value) -> Option<(f64, f64)> {
    let week = row["janelas"].as_array()?.iter()
        .find(|w| w["rotulo"] == "7d" && !w["por_modelo"].as_bool().unwrap_or(false))?;
    Some((week["pct"].as_f64()?, week["reset_ts"].as_f64()?)).filter(|(pct, reset)| pct.is_finite() && reset.is_finite())
}

/// Arquivo ausente é histórico vazio; conteúdo que não decodifica é `InvalidData`, falha de leitura é o erro dela.
fn load(path: &Path) -> io::Result<Doc> {
    match hangar_core::fs::read_replaced(path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Doc::new()),
        Err(error) => Err(error),
    }
}

/// O histórico lido uma vez, para várias contas.
pub struct History(Doc);

impl History {
    pub fn load(path: &Path) -> io::Result<Self> { load(path).map(Self) }

    /// As leituras `(ts, pct)` da janela que renova em `reset_ts`, juntando as linhas de cota da mesma conta (duas
    /// pastas logadas nela), em ordem e sem repetir o instante.
    pub fn series(&self, ids: &[String], reset_ts: f64) -> Vec<(f64, f64)> {
        let mut points: Vec<(f64, f64)> = ids.iter().filter_map(|id| self.0.get(id)).flatten()
            .filter(|p| (p[2] - reset_ts).abs() < SAME_WINDOW_SECS && p[0] >= reset_ts - WEEK_SECS)
            .map(|p| (p[0], p[1]))
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        points.dedup_by(|a, b| a.0 == b.0);
        points
    }

    /// As renovações guardadas das janelas anteriores à que renova em `reset_ts`, da mais recente para trás. A janela
    /// do Codex recomeça quando volta a ser usada e a da Anthropic às vezes se desloca: a semana anterior é a que de
    /// fato renovou, não a de 7 dias antes.
    pub fn past_resets(&self, ids: &[String], reset_ts: f64) -> Vec<f64> {
        let mut resets: Vec<f64> = ids.iter().filter_map(|id| self.0.get(id)).flatten()
            .map(|p| p[2]).filter(|r| *r < reset_ts - SAME_WINDOW_SECS).collect();
        resets.sort_by(|a, b| b.total_cmp(a));
        resets.dedup_by(|a, b| (*b - *a).abs() < SAME_WINDOW_SECS);
        resets.truncate(PAST_WEEKS);
        resets
    }
}

/// A % no instante `ts` da janela que começou em `start`, na reta entre as leituras vizinhas (na renovação ela é zero).
/// Vizinhas muito longe uma da outra (máquina desligada) ou nenhuma leitura depois de `ts` não dizem o valor.
pub fn pct_at(series: &[(f64, f64)], start: f64, ts: f64) -> Option<f64> {
    const GAP: f64 = 12.0 * 3600.0;
    let next = series.iter().position(|p| p.0 >= ts);
    let Some(next) = next else { return series.last().filter(|p| ts - p.0 <= 2.0 * 3600.0).map(|p| p.1) };
    let (t1, p1) = series[next];
    let (t0, p0) = if next == 0 { (start, 0.0) } else { series[next - 1] };
    if t1 - t0 > GAP { return None; }
    Some(if t1 > t0 { p0 + (p1 - p0) * (ts - t0) / (t1 - t0) } else { p1 })
}

/// Queda até esta entre duas leituras é oscilação.
const RESET_DROP: f64 = 3.0;

/// A cota zerada no meio da semana (um reset dado): a % cai para menos da metade. A primeira leitura pode já trazer uso
/// novo, se a máquina estava desligada; queda menor é o provedor corrigindo o número.
fn zeroed(before: f64, now: f64) -> bool { before - now > RESET_DROP && now < before / 2.0 }

/// Os resets dados no meio da semana: `(instante da primeira leitura já zerada, % de antes dela, % nela)`.
pub fn resets(series: &[(f64, f64)]) -> Vec<(f64, f64, f64)> {
    series.windows(2).filter(|p| zeroed(p[0].1, p[1].1)).map(|p| (p[1].0, p[0].1, p[1].1)).collect()
}

/// A curva do que a semana gastou, somando o de antes de cada reset dado: com reset, passa de 100%.
pub fn spent(series: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let given = resets(series);
    series.iter().map(|&(ts, pct)| (ts, pct + given.iter().filter(|r| r.0 <= ts).map(|r| r.1).sum::<f64>())).collect()
}

/// Semana renovada fica com a primeira leitura de cada hora, com a primeira de 100% de cada trecho entre resets dados, que
/// marca quando a conta travou, e com a última antes de um reset e a que o mostra, senão a soma perderia o fim do trecho.
fn thin(points: &mut Vec<[f64; 3]>, now: f64) {
    let mut last: Option<(f64, f64)> = None;
    let mut hit: Option<f64> = None;
    let given: Vec<(f64, f64)> = points.windows(2)
        .filter(|p| (p[0][2] - p[1][2]).abs() < SAME_WINDOW_SECS && zeroed(p[0][1], p[1][1]))
        .map(|p| (p[0][0], p[1][0])).collect();
    points.retain(|p| {
        if p[2] > now { return true; }
        if given.iter().any(|g| g.1 == p[0]) { hit = None; }
        let edge = given.iter().any(|g| g.0 == p[0] || g.1 == p[0]);
        let first_hit = p[1] >= 100.0 && !hit.is_some_and(|w| (w - p[2]).abs() < SAME_WINDOW_SECS);
        if first_hit { hit = Some(p[2]); }
        let slot = (p[2], (p[0] / 3600.0).floor());
        if !first_hit && !edge && last.is_some_and(|l| (l.0 - slot.0).abs() < SAME_WINDOW_SECS && l.1 == slot.1) { return false; }
        last = Some(slot);
        true
    });
}

/// Acrescenta as leituras novas (`(id, ts, pct, reset_ts)`) e afina ou tira as das janelas que já renovaram. Leitura com o
/// mesmo `ts` da última é a mesma leitura guardada no cache e não entra de novo. Um arquivo que não decodifica vai
/// para `.bad` e a gravação recomeça do zero, devolvendo o erro para o log: senão o gráfico ficaria preso para sempre.
// ponytail: sem trava de arquivo, o único escritor é o servidor com a trava do cache de cotas.
pub fn record(path: &Path, readings: &[(String, f64, f64, f64)], now: f64) -> io::Result<()> {
    let (mut doc, broken) = match load(path) {
        Ok(doc) => (doc, None),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            hangar_core::fs::replace(path, &path.with_extension("json.bad"))?;
            (Doc::new(), Some(error))
        }
        Err(error) => return Err(error),
    };
    let mut changed = false;
    for (id, ts, pct, reset_ts) in readings {
        if ![*ts, *pct, *reset_ts].iter().all(|v| v.is_finite()) { continue; }
        let points = doc.entry(id.clone()).or_default();
        if points.last().is_some_and(|last| last[0] >= *ts) { continue; }
        points.push([*ts, *pct, *reset_ts]);
        changed = true;
    }
    for points in doc.values_mut() {
        let before = points.len();
        points.retain(|p| p[2] > now - PAST_WEEKS as f64 * WEEK_SECS);
        thin(points, now);
        if points.len() > MAX_POINTS { points.drain(..points.len() - MAX_POINTS); }
        changed |= points.len() != before;
    }
    let before = doc.len();
    doc.retain(|_, points| !points.is_empty());
    changed |= doc.len() != before;
    if changed {
        let bytes = serde_json::to_vec(&doc).map_err(io::Error::other)?;
        hangar_core::fs::atomic_write(path, &bytes)?;
    }
    broken.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_each_reading_once_and_drops_windows_older_than_the_comparison() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        let old = 100.0 - PAST_WEEKS as f64 * WEEK_SECS;
        record(&file, &[("claude:/a".into(), 100.0, 10.0, 1000.0), ("claude:/b".into(), 90.0, 5.0, old), ("claude:/c".into(), 100.0, 7.0, 150.0)], 120.0).unwrap();
        record(&file, &[("claude:/a".into(), 100.0, 10.0, 1000.0), ("claude:/a".into(), 200.0, 12.0, 1000.5)], 160.0).unwrap();
        let history = History::load(&file).unwrap();
        let a = |reset: f64| history.series(&["claude:/a".into()], reset);
        assert_eq!(a(1000.0), vec![(100.0, 10.0), (200.0, 12.0)]);
        assert!(history.series(&["claude:/b".into()], old).is_empty(), "/b renovou antes das semanas comparadas");
        assert_eq!(history.series(&["claude:/c".into()], 150.0), vec![(100.0, 7.0)], "/c renovou há pouco e fica para comparar");
        assert!(a(1000.0 + WEEK_SECS).is_empty(), "outra janela não mistura");
    }

    #[test]
    fn a_renewed_week_keeps_one_reading_per_hour() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        let readings: Vec<_> = (0..6).map(|i| ("claude:/a".to_owned(), i as f64 * 1200.0, i as f64, 9000.0)).collect();
        record(&file, &readings, 9001.0).unwrap();
        assert_eq!(History::load(&file).unwrap().series(&["claude:/a".into()], 9000.0), vec![(0.0, 0.0), (3600.0, 3.0)]);
    }

    #[test]
    fn the_past_resets_come_from_the_history_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        let reset = 10.0 * WEEK_SECS;
        let shifted = reset - WEEK_SECS - 5.0 * 3600.0;
        record(&file, &[("claude:/a".into(), shifted - 7200.0, 50.0, shifted), ("claude:/a".into(), shifted - 3600.0, 60.0, shifted + 1.0),
            ("claude:/a".into(), reset - 3600.0, 10.0, reset)], reset - 1800.0).unwrap();
        assert_eq!(History::load(&file).unwrap().past_resets(&["claude:/a".into()], reset), vec![shifted + 1.0],
            "a mesma renovação lida com um segundo de diferença conta uma vez, e a janela atual fica de fora");
    }

    #[test]
    fn a_renewed_week_keeps_the_first_reading_at_100_inside_the_hour() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        let readings: Vec<_> = [(0.0, 0.0), (1200.0, 40.0), (2400.0, 100.0), (3000.0, 100.0)].iter()
            .map(|&(ts, pct)| ("claude:/a".to_owned(), ts, pct, 9000.0)).collect();
        record(&file, &readings, 9001.0).unwrap();
        assert_eq!(History::load(&file).unwrap().series(&["claude:/a".into()], 9000.0), vec![(0.0, 0.0), (2400.0, 100.0)],
            "a leitura de 100% marca quando a conta travou, mesmo sem ser a primeira da hora");
    }

    #[test]
    fn a_given_reset_adds_what_was_spent_before_it() {
        let series = [(0.0, 60.0), (10.0, 99.0), (20.0, 0.0), (30.0, 20.0)];
        assert_eq!(resets(&series), vec![(20.0, 99.0, 0.0)]);
        assert_eq!(resets(&[(0.0, 99.0), (10.0, 15.0)]), vec![(10.0, 99.0, 15.0)], "a primeira leitura depois do reset já traz uso novo");
        assert_eq!(spent(&series), vec![(0.0, 60.0), (10.0, 99.0), (20.0, 99.0), (30.0, 119.0)]);
        let fixed = [(0.0, 60.0), (10.0, 50.0), (20.0, 48.0), (30.0, 44.0)];
        assert_eq!(spent(&fixed), fixed.to_vec(), "correção do provedor e oscilação não são reset");
    }

    #[test]
    fn a_renewed_week_keeps_both_sides_of_a_given_reset() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        let readings: Vec<_> = [(0.0, 80.0), (1200.0, 90.0), (2400.0, 100.0), (3000.0, 0.0), (3300.0, 1.0), (7200.0, 98.0), (7800.0, 100.0), (8400.0, 100.0)].iter()
            .map(|&(ts, pct)| ("claude:/a".to_owned(), ts, pct, 9000.0)).collect();
        record(&file, &readings, 9001.0).unwrap();
        let kept = vec![(0.0, 80.0), (2400.0, 100.0), (3000.0, 0.0), (7200.0, 98.0), (7800.0, 100.0)];
        let series = || History::load(&file).unwrap().series(&["claude:/a".into()], 9000.0);
        assert_eq!(series(), kept);
        record(&file, &[], 9002.0).unwrap();
        assert_eq!(series(), kept, "afinar de novo não tira mais nada");
    }

    #[test]
    fn the_pct_at_a_moment_comes_from_the_neighbour_readings() {
        let series = [(3600.0, 10.0), (7200.0, 20.0)];
        assert_eq!(pct_at(&series, 0.0, 1800.0), Some(5.0), "da renovação, que é zero, até a primeira leitura");
        assert_eq!(pct_at(&series, 0.0, 5400.0), Some(15.0));
        assert_eq!(pct_at(&series, 0.0, 7200.0 + 3600.0), Some(20.0), "logo depois da última leitura vale ela");
        assert_eq!(pct_at(&series, 0.0, 7200.0 + 3.0 * 3600.0), None);
        assert_eq!(pct_at(&[(100_000.0, 30.0)], 0.0, 50_000.0), None, "máquina desligada no meio: não se sabe");
    }

    #[test]
    fn two_folders_of_the_same_account_make_one_curve() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        record(&file, &[("claude:/a".into(), 300.0, 30.0, 1000.0), ("claude:/b".into(), 100.0, 10.0, 1000.0), ("claude:/b".into(), 300.0, 30.0, 1000.0)], 0.0).unwrap();
        let ids = ["claude:/a".to_owned(), "claude:/b".to_owned()];
        assert_eq!(History::load(&file).unwrap().series(&ids, 1000.0), vec![(100.0, 10.0), (300.0, 30.0)]);
    }

    #[test]
    fn an_unreadable_file_is_set_aside_and_the_history_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("quota-history.json");
        std::fs::write(&file, b"{").unwrap();
        assert!(History::load(&file).is_err());
        assert!(record(&file, &[("x".into(), 1.0, 1.0, 9.0)], 0.0).is_err(), "o erro ainda vai para o log");
        assert_eq!(std::fs::read(file.with_extension("json.bad")).unwrap(), b"{");
        assert_eq!(History::load(&file).unwrap().series(&["x".into()], 9.0), vec![(1.0, 1.0)]);
    }

    #[test]
    fn picks_the_whole_account_week() {
        let row = json!({"janelas": [{"rotulo":"7d","pct":40.0,"reset_ts":9.0,"por_modelo":true}, {"rotulo":"5h","pct":1.0,"reset_ts":2.0}, {"rotulo":"7d","pct":30.0,"reset_ts":9.0}]});
        assert_eq!(week_window(&row), Some((30.0, 9.0)));
    }
}
