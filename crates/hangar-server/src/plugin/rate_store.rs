//! A velocidade medida no stream de cada vida da sessão, para o plugin e para o canal `rate` do ator.
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::interactions::InteractionBinding;
use super::ServiceError;

/// Medidas exatas de uma vida: as últimas chamadas (tokens, segundos, fim no relógio de parede) e a
/// soma e a contagem das 1ªs respostas (Codex).
struct Life { binding: InteractionBinding, calls: VecDeque<(u64, f64, f64)>, first: (f64, u32) }

/// Medida exata do stream por vida da sessão: plugin (Claude com terminal) e canal `rate` do ator (Claude
/// sem terminal e Codex). Vida nova da mesma chave zera; vida mais velha é recusada.
#[derive(Default)]
pub struct RateStore { samples: Mutex<HashMap<String, Life>> }

impl RateStore {
    fn with_life<T>(&self, binding: &InteractionBinding, change: impl FnOnce(&mut Life) -> T) -> Result<T, ServiceError> {
        let mut samples = self.samples.lock().map_err(|_| ServiceError("plugin_rate_unavailable"))?;
        let entry = samples.entry(binding.key.clone()).or_insert_with(|| Life { binding: binding.clone(), calls: VecDeque::new(), first: (0.0, 0) });
        if entry.binding != *binding {
            if binding.generation <= entry.binding.generation { return Err(ServiceError("plugin_conversation_mismatch")); }
            *entry = Life { binding: binding.clone(), calls: VecDeque::new(), first: (0.0, 0) };
        }
        Ok(change(entry))
    }

    pub fn record(&self, binding: &InteractionBinding, tokens: u64, seconds: f64, finished: f64) -> Result<(), ServiceError> {
        if binding.key.is_empty() || binding.conversation.is_empty() || !seconds.is_finite() || seconds < 0.0 || !finished.is_finite() {
            return Err(ServiceError("plugin_body_invalid"));
        }
        if tokens == 0 || seconds < crate::stats::MIN_GEN_S { return Ok(()); }
        self.with_life(binding, |life| {
            if life.calls.len() == crate::stats::RECENT_CALLS { life.calls.pop_front(); }
            life.calls.push_back((tokens, seconds, finished));
        })
    }

    /// Do início do turno ao 1º texto da resposta (Codex); a faixa mostra a média da vida.
    pub fn record_first_response(&self, binding: &InteractionBinding, seconds: f64) -> Result<(), ServiceError> {
        if binding.key.is_empty() || binding.conversation.is_empty() || !seconds.is_finite() || seconds < 0.0 {
            return Err(ServiceError("plugin_body_invalid"));
        }
        self.with_life(binding, |life| life.first = (life.first.0 + seconds, life.first.1 + 1))
    }

    /// Como o `LiveRate.snapshot` do Python: a 1ª resposta sai sempre que houver; as velocidades somem só
    /// quando o transcript tem resposta mais nova que a última medida mais a folga (quem media parou).
    pub fn snapshot(&self, binding: &InteractionBinding, transcript_call_ts: Option<f64>) -> Map<String, Value> {
        let mut out = Map::new();
        let Ok(samples) = self.samples.lock() else {
            tracing::warn!(code = "plugin_rate_unavailable", "taxa: memória indisponível, não publica medição exata");
            return out;
        };
        let Some(life) = samples.get(&binding.key).filter(|life| life.binding == *binding) else { return out };
        if life.first.1 > 0 {
            out.insert("ttft_ms".into(), ((life.first.0 * 1000.0 / life.first.1 as f64) as i64).into());
        }
        let Some(last) = life.calls.back() else { return out };
        if transcript_call_ts.is_some_and(|ts| ts > last.2 + 30.0) { return out; }
        let calls: Vec<(i64, f64)> = life.calls.iter().map(|(tokens, seconds, _)| (*tokens as i64, *seconds)).collect();
        out.extend(crate::stats::rates(&calls));
        out.insert("tok_s_exact".into(), true.into());
        out
    }

    pub fn forget_binding(&self, binding: &InteractionBinding) {
        if let Ok(mut samples) = self.samples.lock() {
            if samples.get(&binding.key).is_some_and(|life| life.binding == *binding) { samples.remove(&binding.key); }
        } else { tracing::warn!(code = "plugin_rate_unavailable", "taxa: limpeza da vida recusada pela memória"); }
    }
    pub fn forget(&self, key: &str) {
        match self.samples.lock() {
            Ok(mut samples) => { samples.remove(key); },
            Err(_) => tracing::warn!(code = "plugin_rate_unavailable", "taxa: limpeza da chave recusada pela memória"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(generation: u64) -> InteractionBinding {
        InteractionBinding { key: "k".into(), conversation: "sid".into(), generation }
    }

    #[test]
    fn rates_are_kept_without_chat_but_not_between_lives_or_newer_responses() {
        let rates = RateStore::default();
        let first = binding(1);
        rates.record(&first, 100, 2.0, 10.0).unwrap();
        assert_eq!(rates.snapshot(&first, Some(10.0))["tok_s_now"], 50.0);
        assert!(rates.snapshot(&first, Some(41.0)).is_empty());
        assert!(rates.snapshot(&binding(2), Some(10.0)).is_empty());
        // S4 (copiar o Python): sem resposta no transcript ainda, a medida exata vale.
        assert_eq!(rates.snapshot(&first, None)["tok_s_exact"], true);
        rates.record(&first, 100, 0.1, 12.0).unwrap();
        assert_eq!(rates.snapshot(&first, Some(10.0))["tok_s_now"], 50.0);
        rates.forget("k");
        assert!(rates.snapshot(&first, Some(10.0)).is_empty());
    }

    #[test]
    fn old_cleanup_and_old_report_cannot_replace_new_life_rates() {
        let rates = RateStore::default();
        let first = binding(1);
        let second = binding(2);
        rates.record(&first, 100, 2.0, 10.0).unwrap();
        rates.record(&second, 200, 2.0, 12.0).unwrap();
        rates.forget_binding(&first);
        assert!(rates.record(&first, 300, 2.0, 14.0).is_err());
        assert_eq!(rates.snapshot(&second, Some(12.0))["tok_s_now"], 100.0);
    }

    /// ST-35/S7: a média da 1ª resposta do Codex sai mesmo sem velocidade medida, e só da vida atual.
    #[test]
    fn first_response_average_is_per_life_and_shown_without_rates() {
        let rates = RateStore::default();
        rates.record_first_response(&binding(1), 1.0).unwrap();
        rates.record_first_response(&binding(1), 2.0).unwrap();
        let snap = rates.snapshot(&binding(1), None);
        assert_eq!(snap["ttft_ms"], 1500);
        assert!(snap.get("tok_s_exact").is_none());
        assert!(rates.record_first_response(&binding(1), f64::NAN).is_err());
        rates.record_first_response(&binding(2), 4.0).unwrap();
        assert_eq!(rates.snapshot(&binding(2), None)["ttft_ms"], 4000);
        assert!(rates.snapshot(&binding(1), None).is_empty());
    }
}
