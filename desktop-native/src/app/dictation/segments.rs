//! Que parte do campo veio de cada ditado: a regra de `packages/core/src/dictationSegments.ts`, provada pelos mesmos casos
//! (`dictationSegments.fixtures.json`), porque o nativo não importa o core. Aqui o ditado entra no cursor, não só no fim:
//! um trecho pode ficar dentro de outro, e para o de fora ele é texto que não é seu, como o digitado.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Segment {
    /// Em bytes do texto do campo.
    pub(super) range: Range<usize>,
    /// O que entrou dentro do trecho sem vir desta fala: nunca sai junto com ela.
    pub(super) typed: Vec<Range<usize>>,
    /// O espaço logo antes foi posto pelo app: sai com o trecho.
    joined: bool,
    /// O espaço logo depois foi posto pelo app: sai quando sobra.
    spaced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part { Spoken, Typed }

/// Troca a fazer no campo da tela: o trecho de antes e o texto que fica no lugar dele.
pub(super) type Splice = (Range<usize>, String);

/// `before[at..removed]` virou `after[at..inserted]`.
#[derive(Clone, Copy)]
struct Change { at: usize, removed: usize, inserted: usize }

fn word(ch: Option<char>) -> bool { ch.is_some_and(char::is_alphanumeric) }
fn prev(text: &str, at: usize) -> Option<char> { text[..at].chars().next_back() }
fn next(text: &str, at: usize) -> Option<char> { text[at..].chars().next() }

/// O único trecho que mudou entre os dois textos. `borders`: onde começa e acaba cada ditado.
fn change(before: &str, after: &str, borders: &[usize]) -> Change {
    let shortest = before.len().min(after.len());
    let mut at: usize = before.chars().zip(after.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let mut tail = 0;
    for (a, b) in before.chars().rev().zip(after.chars().rev()) {
        if a != b || at + tail + a.len_utf8() > shortest { break; }
        tail += a.len_utf8();
    }
    let (mut removed, mut inserted) = (before.len() - tail, after.len() - tail);
    // Troca: letras iguais por acaso nas pontas da palavra nova não são fala que sobrou.
    if removed > at && inserted > at {
        while let Some(ch) = prev(before, at).filter(|ch| ch.is_alphanumeric()) {
            if !word(next(before, at)) && !word(next(after, at)) { break; }
            at -= ch.len_utf8();
        }
        while let Some(ch) = next(before, removed).filter(|ch| ch.is_alphanumeric()) {
            if !word(prev(before, removed)) && !word(prev(after, inserted)) { break; }
            removed += ch.len_utf8();
            inserted += ch.len_utf8();
        }
        return Change { at, removed, inserted };
    }
    // Só pôs ou só tirou: com letras repetidas em volta ("Oi! Olha" a partir de "Olha"), o mesmo resultado cabe em mais de
    // um lugar. Vale o que cai na borda de um ditado, que não parte a fala de ninguém; sem borda, o começo de palavra mais
    // perto da mudança: o mais longe pode partir a palavra seguinte ("a linda lista" também cabe como "a lind" + "a lista").
    let (whole, size) = if inserted > at { (after, inserted - at) } else { (before, removed - at) };
    let moved = |to: usize| Change { at: to, removed: removed - at + to, inserted: inserted - at + to };
    let (mut slid, mut word_start) = (at, None);
    loop {
        if borders.contains(&slid) || (removed > at && borders.contains(&(slid + size))) { return moved(slid); }
        let left = prev(whole, slid);
        if word_start.is_none() && !word(left) { word_start = Some(slid); }
        match left {
            Some(ch) if prev(whole, slid + size) == left => slid -= ch.len_utf8(),
            _ => return moved(word_start.unwrap_or(at)),
        }
    }
}

fn merged(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    spans.sort_by_key(|span| span.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => out.push(span),
        }
    }
    out
}

impl Segment {
    /// O trecho partido no que veio da fala e no que entrou nele depois.
    pub(super) fn parts(&self) -> Vec<(Part, Range<usize>)> {
        let mut parts = Vec::with_capacity(self.typed.len() * 2 + 1);
        let mut from = self.range.start;
        for span in &self.typed {
            parts.push((Part::Spoken, from..span.start));
            parts.push((Part::Typed, span.clone()));
            from = span.end;
        }
        parts.push((Part::Spoken, from..self.range.end));
        parts.retain(|(_, range)| !range.is_empty());
        parts
    }

    /// O trecho depois da mudança; `None` quando não sobra palavra da fala.
    fn follow(&self, after: &str, Change { at, removed, inserted }: Change) -> Option<Self> {
        let Range { start: from, end: to } = self.range;
        let shift = |p: usize| p - removed + inserted;
        let start = |p: usize| if p < at { p } else if p >= removed { shift(p) } else { inserted };
        let end = |p: usize| if p <= at { p } else if p > removed { shift(p) } else { at };
        let inside = inserted > at && at >= from && removed <= to
            && if removed > at { removed - at < to - from } else { at > from && at < to };
        let range = if inside { from..shift(to) } else { start(from)..end(to) };
        if range.is_empty() { return None; }
        let typed = merged(self.typed.iter().map(|span| start(span.start)..end(span.end)).filter(|span| !span.is_empty())
            .chain(inside.then_some(at..inserted)).collect());
        // O espaço do app deixa de ser dele quando a mudança passa por ele ou entra entre ele e o trecho.
        let intact = |space: usize, edge: usize| !(at <= space && removed > space) && !(at == edge && removed == edge);
        let next = Self { range, typed, joined: self.joined && intact(from - 1, from), spaced: self.spaced && intact(to, to) };
        next.parts().iter().any(|(part, range)| *part == Part::Spoken && after[range.clone()].contains(char::is_alphanumeric)).then_some(next)
    }
}

/// O texto do campo e o trecho de cada ditado que ainda se localiza nele.
#[derive(Clone, Debug, Default)]
pub(super) struct Field { pub(super) text: String, segments: Vec<(u64, Segment)> }

impl Field {
    pub(super) fn segment(&self, id: u64) -> Option<&Segment> { self.segments.iter().find(|(own, _)| *own == id).map(|(_, segment)| segment) }

    /// O campo passou a ser `after` por fora do ditado (teclado, colar, menção, comando). Diz se mudou.
    pub(super) fn edit(&mut self, after: &str) -> bool {
        if self.text == after { return false; }
        let borders: Vec<usize> = self.segments.iter()
            .flat_map(|(_, segment)| [segment.range.start - usize::from(segment.joined), segment.range.end]).collect();
        let change = change(&self.text, after, &borders);
        self.follow(after.to_owned(), change);
        true
    }

    /// O texto do campo passou a ser um pedaço de `text`, a partir de `at`.
    pub(super) fn place(&mut self, text: &str, at: usize) {
        for (_, segment) in &mut self.segments {
            for span in std::iter::once(&mut segment.range).chain(&mut segment.typed) { *span = span.start + at..span.end + at; }
        }
        self.text = text.to_owned();
    }

    fn follow(&mut self, after: String, change: Change) {
        self.segments = self.segments.drain(..).filter_map(|(id, segment)| Some((id, segment.follow(&after, change)?))).collect();
        self.text = after;
    }

    /// Põe um ditado no lugar de `at`, com um espaço de cada lado que tiver texto colado.
    pub(super) fn insert(&mut self, id: u64, at: Range<usize>, spoken: &str) -> Splice {
        let new = super::dictation_insert(&self.text, at.clone(), spoken);
        let lead = new.len() - new.trim_start().len();
        let start = at.start + lead;
        let mut after = self.text.clone();
        after.replace_range(at.clone(), &new);
        self.follow(after, Change { at: at.start, removed: at.end, inserted: at.start + new.len() });
        self.segments.push((id, Segment { range: start..start + spoken.len(), typed: Vec::new(), joined: lead > 0, spaced: new.len() > lead + spoken.len() }));
        (at, new)
    }

    /// Tira só o que veio da fala deste ditado; o que entrou dentro dele fica.
    pub(super) fn remove(&mut self, id: u64) -> Option<Splice> {
        let gone = self.segments.remove(self.segments.iter().position(|(own, _)| *own == id)?).1;
        let text = std::mem::take(&mut self.text);
        let end = gone.range.end;
        let head = gone.range.start - usize::from(gone.joined);
        // O que fica do texto de antes, e onde cai no novo.
        let mut out = text[..head].to_owned();
        let mut kept = vec![(0..head, 0)];
        let mut keep = |out: &mut String, from: usize, until: usize, range: Range<usize>| {
            let right = &text[range.clone()];
            // Sem o espaço que a fala tinha, as palavras que ficam grudariam.
            if !out.is_empty() && !right.is_empty() && text[from..until].contains(char::is_whitespace)
                && !out.ends_with(char::is_whitespace) && !right.starts_with(char::is_whitespace) { out.push(' '); }
            kept.push((range, out.len()));
            out.push_str(right);
        };
        let mut from = head;
        for span in &gone.typed {
            keep(&mut out, from, span.start, span.clone());
            from = span.end;
        }
        let after = |segment: &Segment| segment.joined && segment.range.start == end + 1;
        // O espaço do app depois do trecho sobra quando nada fica antes dele ou já há um espaço.
        let spare = (gone.spaced || self.segments.iter().any(|(_, segment)| after(segment)))
            && (out.is_empty() || out.ends_with(char::is_whitespace));
        let tail = end + usize::from(spare);
        keep(&mut out, from, end, tail..text.len());
        let start = |p: usize| kept.iter().find(|(range, _)| p < range.end).map_or(out.len(), |(range, at)| at + p.max(range.start) - range.start);
        let stop = |p: usize| kept.iter().rev().find(|(range, _)| p > range.start).map_or(0, |(range, at)| at + p.min(range.end) - range.start);
        for (_, segment) in &mut self.segments {
            segment.joined &= !(spare && after(segment));
            segment.range = start(segment.range.start)..stop(segment.range.end);
            for span in &mut segment.typed { *span = start(span.start)..stop(span.end); }
            segment.typed.retain(|span| !span.is_empty());
            segment.spaced &= out[segment.range.end..].starts_with(' ');
        }
        let splice = (head..tail, out[head..out.len() - (text.len() - tail)].to_owned());
        self.text = out;
        Some(splice)
    }

    /// Troca o texto deste ditado por outra versão dele. Quem chama confere antes que ninguém mexeu no trecho.
    pub(super) fn replace(&mut self, id: u64, spoken: &str) -> Option<Splice> {
        let old = self.segment(id)?.range.clone();
        let shift = |p: usize| if p >= old.end { p - old.len() + spoken.len() } else { p };
        for (own, segment) in &mut self.segments {
            segment.range = shift(segment.range.start)..shift(segment.range.end);
            if *own == id { segment.typed.clear(); }
            for span in &mut segment.typed { *span = shift(span.start)..shift(span.end); }
        }
        self.text.replace_range(old.clone(), spoken);
        Some((old, spoken.to_owned()))
    }

    /// O trecho deixa de ser deste ditado; o texto fica.
    pub(super) fn forget(&mut self, id: u64) { self.segments.retain(|(own, _)| *own != id); }

    /// Junta os trechos de outro campo com o mesmo texto.
    pub(super) fn join(&mut self, other: Self) {
        debug_assert_eq!(self.text, other.text);
        self.segments.extend(other.segments);
    }

    /// A troca que leva `from` ao texto do campo.
    pub(super) fn splice_from(&self, from: &str) -> Splice {
        let Change { at, removed, inserted } = change(from, &self.text, &[]);
        (at..removed, self.text[at..inserted].to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, Part};
    use serde_json::{Value, json};

    /// O campo inteiro partido pelo que veio de cada ditado, no formato dos casos.
    fn parts(field: &Field) -> Value {
        Value::Object(field.segments.iter().map(|(id, segment)| {
            let whole = std::iter::once(("plain", 0..segment.range.start))
                .chain(segment.parts().into_iter().map(|(part, range)| (if part == Part::Spoken { "spoken" } else { "typed" }, range)))
                .chain(std::iter::once(("plain", segment.range.end..field.text.len())));
            (id.to_string(), whole.filter(|(_, range)| !range.is_empty()).map(|(kind, range)| json!([kind, &field.text[range]])).collect())
        }).collect())
    }

    #[test]
    fn segments_follow_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../../../packages/core/src/dictationSegments.fixtures.json")).unwrap();
        let id = |value: &Value| value.as_str().unwrap().parse::<u64>().unwrap();
        for case in fixtures["cases"].as_array().unwrap() {
            let mut field = Field { text: case["start"].as_str().unwrap().into(), ..Default::default() };
            for step in case["steps"].as_array().unwrap() {
                if let Some(append) = step.get("append") {
                    // No fim, com as bordas do campo aparadas uma por vez, como o core faz.
                    field.edit(&field.text.trim_end().to_owned());
                    field.edit(&field.text.trim_start().to_owned());
                    let end = field.text.len();
                    field.insert(id(&append[0]), end..end, append[1].as_str().unwrap());
                } else if let Some(after) = step.get("edit") { field.edit(after.as_str().unwrap()); }
                else if let Some(gone) = step.get("remove") { field.remove(id(gone)); }
                else { field.replace(id(&step["replace"][0]), step["replace"][1].as_str().unwrap()); }
            }
            assert_eq!(field.text, case["field"].as_str().unwrap(), "{}", case["name"]);
            assert_eq!(parts(&field), case["parts"], "{}", case["name"]);
        }
    }

    #[test]
    fn repeated_letters_around_an_edit_never_split_the_speech() {
        for (spoken, edited, left) in [("Olha a lista.", "Oi! Olha a lista.", "Oi! "), ("É isso.", "É. É isso.", "É. ")] {
            let mut field = Field::default();
            field.insert(1, 0..0, spoken);
            field.edit(edited);
            field.remove(1);
            assert_eq!(field.text, left);
        }
    }

    /// O campo da tela recebe a troca devolvida, não o texto pronto: os dois têm de dar no mesmo.
    #[test]
    fn every_splice_takes_the_screen_to_the_same_text() {
        let mut screen = "antes depois".to_owned();
        let mut field = Field { text: screen.clone(), ..Default::default() };
        let mut apply = |field: &Field, (range, text): super::Splice| {
            screen.replace_range(range, &text);
            assert_eq!(screen, field.text);
        };
        let splice = field.insert(1, 5..5, "olha a ação");
        apply(&field, splice);
        assert_eq!(field.text, "antes olha a ação depois");
        let splice = field.replace(1, "olha").unwrap();
        apply(&field, splice);
        let before = field.clone();
        let splice = field.remove(1).unwrap();
        apply(&field, splice);
        assert_eq!(field.text, "antes depois");
        apply(&before, before.splice_from("antes depois"));
    }

    #[test]
    fn dictation_at_the_start_takes_its_space_back() {
        let mut field = Field { text: "depois".into(), ..Default::default() };
        field.insert(1, 0..0, "fala");
        assert_eq!(field.text, "fala depois");
        field.remove(1);
        assert_eq!(field.text, "depois");
    }

    #[test]
    fn dictation_inside_another_stays_when_the_outer_one_leaves() {
        let mut field = Field::default();
        field.insert(1, 0..0, "olha a lista");
        field.insert(2, 6..6, "bem agora");
        assert_eq!(field.text, "olha a bem agora lista");
        assert_eq!(parts(&field)["2"], json!([["plain", "olha a "], ["spoken", "bem agora"], ["plain", " lista"]]));
        let mut outer = field.clone();
        outer.remove(1);
        assert_eq!(outer.text.trim(), "bem agora");
        assert_eq!(&outer.text[outer.segment(2).unwrap().range.clone()], "bem agora");
        field.remove(2);
        assert_eq!(field.text, "olha a lista");
        assert_eq!(parts(&field), json!({"1": [["spoken", "olha a lista"]]}));
    }
}
