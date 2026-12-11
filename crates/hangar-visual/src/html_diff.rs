//! O que mudou entre as cópias em HTML do antes e do depois, pela posição de cada elemento na árvore: os filhos de cada
//! nó são alinhados primeiro pelo texto da subárvore inteira e depois, os que sobraram, pela tag e id em ordem.
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

/// Acima disso num nível, os filhos casam só pela ordem: o alinhamento ótimo é quadrático.
const MAX_ALIGNED: usize = 2_000;

/// Um elemento como a cópia em HTML o descreve (`assets/snapshot.js`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Tree {
    pub n: u32,
    pub tag: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub cls: String,
    /// Texto próprio do elemento (fora o dos filhos).
    #[serde(default)]
    pub text: String,
    /// Hash dos estilos computados que se veem (cor, fundo, fonte, exibição).
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub kids: Vec<Tree>,
}

/// `added`, `changed` e `styled` são `n` do depois; `removed`, do antes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HtmlDiff {
    pub added: Vec<u32>,
    pub changed: Vec<u32>,
    pub styled: Vec<u32>,
    pub removed: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HtmlCounts {
    pub added: u32,
    pub changed: u32,
    pub styled: u32,
    pub removed: u32,
}

impl HtmlDiff {
    pub fn counts(&self) -> HtmlCounts {
        let len = |v: &Vec<u32>| u32::try_from(v.len()).unwrap_or(u32::MAX);
        HtmlCounts { added: len(&self.added), changed: len(&self.changed), styled: len(&self.styled), removed: len(&self.removed) }
    }
}

pub fn diff(before: &Tree, after: &Tree) -> HtmlDiff {
    let mut out = HtmlDiff::default();
    let sigs = (signatures(before), signatures(after));
    compare(before, after, false, &sigs, &mut out);
    out
}

/// Assinatura de cada subárvore (tag, id e todo o texto dentro dela), por `n`: calculada uma vez, de baixo para cima.
type Signatures = HashMap<u32, u64>;

fn signatures(root: &Tree) -> Signatures {
    fn visit(t: &Tree, out: &mut Signatures) -> u64 {
        let mut h = DefaultHasher::new();
        (&t.tag, &t.id, &t.text, t.kids.len()).hash(&mut h);
        for k in &t.kids { visit(k, out).hash(&mut h); }
        let sig = h.finish();
        out.insert(t.n, sig);
        sig
    }
    let mut out = Signatures::new();
    visit(root, &mut out);
    out
}

fn compare(b: &Tree, a: &Tree, parent_styled: bool, sigs: &(Signatures, Signatures), out: &mut HtmlDiff) {
    let styled = b.style != a.style || b.cls != a.cls;
    if b.text != a.text {
        out.changed.push(a.n);
    } else if styled && !parent_styled {
        // Cor herdada do pai muda em todos os filhos: só o pai leva a marca.
        out.styled.push(a.n);
    }
    for (bi, ai) in align(&b.kids, &a.kids, sigs) {
        match (bi, ai) {
            (Some(i), Some(j)) => compare(&b.kids[i], &a.kids[j], styled || parent_styled, sigs, out),
            (None, Some(j)) => out.added.push(a.kids[j].n),
            (Some(i), None) => out.removed.push(b.kids[i].n),
            (None, None) => {}
        }
    }
}

/// Pares (antes, depois) dos filhos, em ordem; `None` de um lado é elemento que só existe no outro.
fn align(b: &[Tree], a: &[Tree], (before, after): &(Signatures, Signatures)) -> Vec<(Option<usize>, Option<usize>)> {
    let anchors = if b.len() > MAX_ALIGNED || a.len() > MAX_ALIGNED {
        Vec::new()
    } else {
        let sb: Vec<u64> = b.iter().map(|t| before[&t.n]).collect();
        let sa: Vec<u64> = a.iter().map(|t| after[&t.n]).collect();
        lcs(&sb, &sa)
    };
    // Entre duas âncoras (subárvores idênticas), os que sobraram casam por tag e id, em ordem.
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (ai, aj) in anchors.into_iter().chain(std::iter::once((b.len(), a.len()))) {
        out.extend(by_key(&b[i..ai], &a[j..aj]).into_iter().map(|(x, y)| (x.map(|x| x + i), y.map(|y| y + j))));
        if ai < b.len() { out.push((Some(ai), Some(aj))); }
        (i, j) = (ai + 1, aj + 1);
    }
    out
}

fn by_key(b: &[Tree], a: &[Tree]) -> Vec<(Option<usize>, Option<usize>)> {
    fn key(t: &Tree) -> (&str, &str) { (t.tag.as_str(), t.id.as_str()) }
    let mut used = vec![false; a.len()];
    let mut out = Vec::new();
    let mut from = 0;
    for (i, bt) in b.iter().enumerate() {
        match (from..a.len()).find(|&j| !used[j] && key(&a[j]) == key(bt)) {
            Some(j) => {
                // Os do depois que ficaram para trás são novos.
                for (k, slot) in used.iter_mut().enumerate().take(j).skip(from) { if !*slot { *slot = true; out.push((None, Some(k))); } }
                used[j] = true;
                out.push((Some(i), Some(j)));
                from = j + 1;
            }
            None => out.push((Some(i), None)),
        }
    }
    out.extend((0..a.len()).filter(|&j| !used[j]).map(|j| (None, Some(j))));
    out
}

/// Maior subsequência comum: os índices casados, em ordem.
fn lcs(b: &[u64], a: &[u64]) -> Vec<(usize, usize)> {
    let (m, n) = (b.len(), a.len());
    let mut len = vec![0u16; (m + 1) * (n + 1)];
    let at = |i: usize, j: usize| i * (n + 1) + j;
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            len[at(i, j)] = if b[i] == a[j] { len[at(i + 1, j + 1)] + 1 } else { len[at(i + 1, j)].max(len[at(i, j + 1)]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < m && j < n {
        if b[i] == a[j] { out.push((i, j)); i += 1; j += 1; }
        else if len[at(i + 1, j)] >= len[at(i, j + 1)] { i += 1; }
        else { j += 1; }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(n: u32, tag: &str, text: &str, kids: Vec<Tree>) -> Tree {
        Tree { n, tag: tag.into(), text: text.into(), style: "s".into(), kids, ..Tree::default() }
    }

    fn row(n: u32, name: &str, state: &str) -> Tree { el(n, "tr", "", vec![el(n + 1, "td", name, vec![]), el(n + 2, "td", state, vec![])]) }

    #[test]
    fn a_row_inserted_in_the_middle_does_not_mark_the_rows_below() {
        let before = el(0, "tbody", "", vec![row(10, "a", "ativa"), row(20, "b", "ativa"), row(30, "c", "ativa")]);
        let after = el(0, "tbody", "", vec![row(10, "a", "ativa"), row(40, "x", "ativa"), row(20, "b", "ativa"), row(30, "c", "ativa")]);
        assert_eq!(diff(&before, &after), HtmlDiff { added: vec![40], ..HtmlDiff::default() });
    }

    #[test]
    fn a_state_that_exists_in_other_rows_still_marks_the_right_row() {
        let before = el(0, "tbody", "", vec![row(10, "a", "ativa"), row(20, "b", "parada"), row(30, "c", "ativa")]);
        let after = el(0, "tbody", "", vec![row(10, "a", "ativa"), row(20, "b", "parada"), row(30, "c", "parada")]);
        assert_eq!(diff(&before, &after), HtmlDiff { changed: vec![32], ..HtmlDiff::default() });
    }

    #[test]
    fn a_class_or_color_change_alone_is_styled() {
        let before = el(0, "div", "", vec![el(1, "span", "ok", vec![])]);
        let mut after = before.clone();
        after.kids[0].cls = "verde".into();
        assert_eq!(diff(&before, &after), HtmlDiff { styled: vec![1], ..HtmlDiff::default() });
        let mut after = before.clone();
        after.kids[0].style = "outra".into();
        assert_eq!(diff(&before, &after), HtmlDiff { styled: vec![1], ..HtmlDiff::default() });
    }

    #[test]
    fn a_color_inherited_from_the_parent_is_marked_once() {
        let before = el(0, "div", "", vec![el(1, "p", "", vec![el(2, "span", "um", vec![]), el(3, "span", "dois", vec![])])]);
        let mut after = before.clone();
        after.kids[0].style = "laranja".into();
        for k in &mut after.kids[0].kids { k.style = "laranja".into(); }
        assert_eq!(diff(&before, &after), HtmlDiff { styled: vec![1], ..HtmlDiff::default() });
    }

    #[test]
    fn a_node_only_in_the_before_is_removed() {
        let before = el(0, "ul", "", vec![el(1, "li", "um", vec![]), el(2, "li", "dois", vec![])]);
        let after = el(0, "ul", "", vec![el(1, "li", "um", vec![])]);
        assert_eq!(diff(&before, &after), HtmlDiff { removed: vec![2], ..HtmlDiff::default() });
    }

    /// Árvores tiradas da página de teste (`tests/fixtures/pagina`) pelo `snapshot.js` num Chrome.
    #[test]
    fn the_test_page_marks_exactly_what_changed() {
        let load = |side: &str| -> Tree {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/pagina/{side}.tree.json"));
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        let (before, after) = (load("before"), load("after"));
        let mut texts = std::collections::HashMap::new();
        fn index<'a>(t: &'a Tree, out: &mut std::collections::HashMap<u32, &'a Tree>) { out.insert(t.n, t); for k in &t.kids { index(k, out); } }
        index(&after, &mut texts);
        let d = diff(&before, &after);
        let text = |n: &u32| texts[n].text.clone();
        let mut changed: Vec<String> = d.changed.iter().map(text).collect();
        changed.sort();
        assert_eq!(changed, ["0.1.0.14320", "9", "Aceite e recusa da telemetria", "Falhas mais frequentes", "Máquinas por versão e estado",
            "● atualizando", "● parada"]);
        assert_eq!(d.added.iter().map(text).collect::<Vec<_>>(), ["3 máquinas pararam de mandar pacote nas últimas 24 h."]);
        assert_eq!(d.styled.len(), 1, "só o ícone do cartão de mensagens mudou de cor");
        assert!(d.removed.is_empty());
    }
}
