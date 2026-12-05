//! Séries em memória da tela Status, que vivem com o produtor: um ponto por rodada que leu sessões,
//! mais antigo primeiro.
use std::collections::{HashMap, VecDeque};

/// 5 min de rodadas de 15 s, por sessão.
pub const SESSION_POINTS: usize = 20;
/// 1 h de rodadas de 15 s, por faixa e por parte do Hangar.
pub const BAND_POINTS: usize = 240;

/// Anel de capacidade fixa: passando dela, o ponto mais velho sai.
#[derive(Clone, Debug)]
pub struct Ring<T> {
    cap: usize,
    items: VecDeque<T>,
}

impl<T: Clone> Ring<T> {
    pub fn new(cap: usize) -> Self { Self { cap, items: VecDeque::with_capacity(cap) } }

    pub fn push(&mut self, value: T) {
        if self.cap == 0 { return; }
        if self.items.len() >= self.cap { self.items.pop_front(); }
        self.items.push_back(value);
    }

    pub fn to_vec(&self) -> Vec<T> { self.items.iter().cloned().collect() }
}

/// Um anel por chave.
#[derive(Clone, Debug)]
pub struct Series {
    cap: usize,
    rings: HashMap<String, Ring<f64>>,
}

impl Series {
    pub fn new(cap: usize) -> Self { Self { cap, rings: HashMap::new() } }

    /// Uma rodada com todas as chaves vivas: a que não veio perde a série (sessão que fechou não volta
    /// com a série velha); a que veio sem leitura fica como estava.
    pub fn round<'a>(&mut self, values: impl IntoIterator<Item = (&'a str, Option<f64>)>) {
        let mut next = HashMap::new();
        for (key, value) in values {
            let mut ring = self.rings.remove(key).unwrap_or_else(|| Ring::new(self.cap));
            if let Some(value) = value { ring.push(value); }
            next.insert(key.to_owned(), ring);
        }
        self.rings = next;
    }

    pub fn get(&self, key: &str) -> Vec<f64> { self.rings.get(key).map(Ring::to_vec).unwrap_or_default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_rounds_give_four_points_in_order_and_the_oldest_leaves_at_capacity() {
        let mut series = Series::new(3);
        for v in [1.0, 2.0, 3.0, 4.0] { series.round([("a", Some(v))]); }
        assert_eq!(series.get("a"), [2.0, 3.0, 4.0]);
        let mut wide = Series::new(SESSION_POINTS);
        for v in [1.0, 2.0, 3.0, 4.0] { wide.round([("a", Some(v))]); }
        assert_eq!(wide.get("a"), [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_key_that_left_does_not_come_back_with_its_old_series() {
        let mut series = Series::new(SESSION_POINTS);
        series.round([("a", Some(1.0)), ("b", Some(9.0))]);
        series.round([("a", None), ("b", Some(8.0))]);
        assert_eq!(series.get("a"), [1.0], "sem leitura na rodada, a série fica");
        series.round([("b", Some(7.0))]);
        series.round([("a", Some(5.0)), ("b", Some(6.0))]);
        assert_eq!(series.get("a"), [5.0]);
        assert_eq!(series.get("b"), [9.0, 8.0, 7.0, 6.0]);
        assert!(series.get("c").is_empty());
    }

    #[test]
    fn ring_keeps_the_last_points() {
        let mut ring = Ring::new(2);
        for v in ["x", "y", "z"] { ring.push(v); }
        assert_eq!(ring.to_vec(), ["y", "z"]);
        let mut none = Ring::new(0);
        none.push(3);
        assert!(none.to_vec().is_empty(), "capacidade zero não guarda nada");
    }
}
