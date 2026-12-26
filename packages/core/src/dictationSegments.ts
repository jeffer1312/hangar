// Que parte do campo veio de cada ditado. Puro: o desktop nativo reimplementa a mesma regra e passa pelos
// mesmos casos (dictationSegments.fixtures.json). Posições em unidades do JS, sempre sobre o texto do campo.
//
// Os trechos não se cruzam e estão na ordem do texto: ditado novo entra sempre no fim.

export interface TextSpan { start: number; end: number }

export interface DictationSegment extends TextSpan {
  id: string;
  /** O que a pessoa digitou, colou ou completou dentro do trecho: nunca sai junto com a fala. */
  typed: TextSpan[];
  /** O espaço logo antes foi posto pelo app para separar do que já havia: sai com o trecho. */
  joined: boolean;
}

export interface FieldPart { kind: 'plain' | 'spoken' | 'typed'; text: string }

const isWord = (ch: string | undefined) => ch !== undefined && /[\p{L}\p{N}]/u.test(ch);
const isHigh = (ch: string | undefined) => ch !== undefined && ch >= '\ud800' && ch <= '\udbff';
const isLow = (ch: string | undefined) => ch !== undefined && ch >= '\udc00' && ch <= '\udfff';

/** O único trecho que mudou: `before[at, removed)` virou `after[at, inserted)`. `borders`: onde começa e acaba cada ditado. */
function changedSpan(before: string, after: string, borders: ReadonlySet<number>): { at: number; removed: number; inserted: number } {
  const shortest = Math.min(before.length, after.length);
  let at = 0;
  while (at < shortest && before[at] === after[at]) at++;
  if (at > 0 && isHigh(before[at - 1])) at--;
  let tail = 0;
  while (tail < shortest - at && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail++;
  if (tail > 0 && isLow(before[before.length - tail])) tail--;
  let removed = before.length - tail;
  let inserted = after.length - tail;
  // Troca: letras iguais por acaso nas pontas da palavra nova não são fala que sobrou.
  if (removed > at && inserted > at) {
    while (at > 0 && isWord(before[at - 1]) && (isWord(before[at]) || isWord(after[at]))) at--;
    while (removed < before.length && isWord(before[removed]) && (isWord(before[removed - 1]) || isWord(after[inserted - 1]))) {
      removed++;
      inserted++;
    }
    return { at, removed, inserted };
  }
  // Só pôs ou só tirou: com letras repetidas em volta ("Oi! Olha" a partir de "Olha"), o mesmo resultado cabe em mais de
  // um lugar. Vale o que cai na borda de um ditado, que não parte a fala de ninguém; sem borda, o começo de palavra mais
  // perto da mudança: o mais longe pode partir a palavra seguinte ("a linda lista" também cabe como "a lind" + "a lista").
  const [whole, size] = inserted > at ? [after, inserted - at] : [before, removed - at];
  const moved = (to: number) => ({ at: to, removed: removed - at + to, inserted: inserted - at + to });
  let wordStart = -1;
  for (let slid = at; ; slid--) {
    if (borders.has(slid) || (removed > at && borders.has(slid + size))) return moved(slid);
    if (wordStart < 0 && !isWord(whole[slid - 1]) && !isLow(whole[slid])) wordStart = slid;
    if (slid === 0 || whole[slid - 1] !== whole[slid + size - 1]) return moved(wordStart < 0 ? at : wordStart);
  }
}

function mergeSpans(spans: TextSpan[]): TextSpan[] {
  const out: TextSpan[] = [];
  for (const span of [...spans].sort((a, b) => a.start - b.start)) {
    const last = out[out.length - 1];
    if (last && span.start <= last.end) last.end = Math.max(last.end, span.end);
    else out.push({ ...span });
  }
  return out;
}

/** Trechos depois de o campo passar de `before` para `after`. O que perdeu toda a fala deixa de existir. */
export function editDictationSegments<S extends DictationSegment>(before: string, after: string, segments: readonly S[]): S[] {
  if (before === after || !segments.length) return [...segments];
  const { at, removed, inserted } = changedSpan(before, after,
    new Set(segments.flatMap((s) => [s.joined ? s.start - 1 : s.start, s.end])));
  const delta = after.length - before.length;
  const start = (x: number) => (x < at ? x : x >= removed ? x + delta : inserted);
  const end = (x: number) => (x <= at ? x : x > removed ? x + delta : at);
  return segments.flatMap((segment) => {
    const { start: from, end: to } = segment;
    const inside = inserted > at && at >= from && removed <= to
      && (removed > at ? removed - at < to - from : at > from && at < to);
    const next = inside ? { start: from, end: to + delta } : { start: start(from), end: end(to) };
    if (next.end <= next.start) return [];
    const typed = mergeSpans([
      ...segment.typed.map((span) => ({ start: start(span.start), end: end(span.end) })).filter((span) => span.end > span.start),
      ...(inside ? [{ start: at, end: inserted }] : []),
    ]);
    const kept: S = { ...segment, ...next, typed,
      joined: segment.joined && !(at < from && removed > from - 1) && !(at === from && removed === from) };
    return dictationParts(after, kept).some((part) => part.kind === 'spoken' && [...part.text].some(isWord)) ? [kept] : [];
  });
}

/** Põe um ditado no fim do campo, como trecho próprio. */
export function appendDictation<S extends DictationSegment>(text: string, segments: readonly S[], spoken: string,
  segment: Omit<S, keyof TextSpan | 'typed' | 'joined'>): { text: string; segments: S[] } {
  const base = text.trim();
  const start = base ? base.length + 1 : 0;
  // Uma ponta por vez: a comparação só enxerga uma mudança.
  const trimmed = editDictationSegments(text, text.trimEnd(), segments);
  const added = { ...segment, start, end: start + spoken.length, typed: [], joined: !!base } as unknown as S;
  return { text: base ? `${base} ${spoken}` : spoken, segments: [...editDictationSegments(text.trimEnd(), base, trimmed), added] };
}

/** O campo inteiro partido pelo que veio deste ditado, para marcar na tela. */
export function dictationParts(text: string, segment: DictationSegment): FieldPart[] {
  const parts: FieldPart[] = [{ kind: 'plain', text: text.slice(0, segment.start) }];
  let from = segment.start;
  for (const span of segment.typed) {
    parts.push({ kind: 'spoken', text: text.slice(from, span.start) }, { kind: 'typed', text: text.slice(span.start, span.end) });
    from = span.end;
  }
  parts.push({ kind: 'spoken', text: text.slice(from, segment.end) }, { kind: 'plain', text: text.slice(segment.end) });
  return parts.filter((part) => part.text);
}

// Fala que saiu entre dois textos que ficam: sem o espaço que ela tinha, as palavras grudariam.
const seam = (left: string, gone: string, right: string) =>
  (left && right && /\s/.test(gone) && !/\s$/.test(left) && !/^\s/.test(right) ? `${left} ${right}` : left + right);

/** Tira do campo só o que veio da fala deste ditado; o digitado dentro dele fica. */
export function removeDictationText<S extends DictationSegment>(text: string, segments: readonly S[], id: string): { text: string; segments: S[] } {
  const segment = segments.find((s) => s.id === id);
  if (!segment) return { text, segments: [...segments] };
  const next = segments.find((s) => s.joined && s.start === segment.end + 1);
  let out = text.slice(0, segment.joined ? segment.start - 1 : segment.start);
  let from = out.length;
  for (const span of segment.typed) {
    out = seam(out, text.slice(from, span.start), text.slice(span.start, span.end));
    from = span.end;
  }
  // O espaço do app antes do ditado seguinte sobra quando nada fica antes dele ou já há um espaço.
  const spare = !!next && (!out || /\s$/.test(out));
  out = seam(out, text.slice(from, segment.end), text.slice(spare ? segment.end + 1 : segment.end));
  const delta = out.length - text.length;
  return { text: out, segments: segments.filter((s) => s !== segment)
    .map((s) => (s.start < segment.end ? s : { ...shiftDictationSegment(s, delta), joined: s.joined && !(spare && s === next) })) };
}

export const shiftDictationSegment = <S extends DictationSegment>(s: S, delta: number): S => ({ ...s, start: s.start + delta, end: s.end + delta,
  typed: s.typed.map((span) => ({ start: span.start + delta, end: span.end + delta })) });

/** Troca o texto deste ditado (outra versão dele). Quem chama confere antes que ninguém mexeu no trecho. */
export function replaceDictationText<S extends DictationSegment>(text: string, segments: readonly S[], id: string, spoken: string): { text: string; segments: S[] } {
  const segment = segments.find((s) => s.id === id);
  if (!segment) return { text, segments: [...segments] };
  const delta = spoken.length - (segment.end - segment.start);
  return { text: text.slice(0, segment.start) + spoken + text.slice(segment.end),
    segments: segments.map((s) => (s === segment ? { ...s, end: s.end + delta, typed: [] } : s.start < segment.end ? s : shiftDictationSegment(s, delta))) };
}
