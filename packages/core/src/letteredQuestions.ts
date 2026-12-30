/**
 * Perguntas com opções em letras (`**A) …**`, `- A) …`, `**A — …**`, `**A.** …`, `- **A:** …`) na resposta do agente: quais perguntas e letras existem, e a
 * resposta curta (`1A 2B`) que o composer recebe. Port de `desktop-native/src/lettered_questions.rs`; os casos
 * ficam em `letteredQuestions.fixtures.json`, lidos pelos dois.
 */
export interface LetteredQuestion {
  number: number | null;
  letters: string[];
}

/** Letras escolhidas por pergunta, em ordem alfabética (`AC`); `null` = pergunta única, sem número. */
export type LetteredPicks = ReadonlyMap<number | null, string>;

const BULLETS = ['- ', '* ', '+ '];
const FENCES = ['```', '~~~'];

/** `N.`, `**N.` ou `**N)`, com N de 1 a 255, o resto da linha depois dele e se o negrito abriu antes do número. */
function questionNumber(line: string): [number, string, boolean] | null {
  const bold = line.startsWith('**');
  const rest = bold ? line.slice(2) : line;
  const digits = /^[0-9]+/.exec(rest)?.[0];
  if (!digits) return null;
  const number = Number(digits);
  if (number < 1 || number > 255) return null;
  const after = rest[digits.length];
  return after === '.' || (after === ')' && bold) ? [number, rest.slice(digits.length + 1), bold] : null;
}

/**
 * Opcional `- `, `* ` ou `+ `, opcional `**`, depois X de A a F seguido de `)`, ou de `.`, `:`, travessão ou
 * ` -` com espaço depois (o negrito pode fechar antes ou depois do separador). Dois-pontos só em negrito: `A: oi` e
 * `B: tudo bem?` em linhas seguidas são um diálogo.
 */
function optionLetter(line: string): string | null {
  const bullet = BULLETS.find((b) => line.startsWith(b));
  let rest = bullet ? line.slice(bullet.length) : line;
  const bold = rest.startsWith('**');
  if (bold) rest = rest.slice(2);
  const m = /^[A-F](?:\)|(\*\*|__)?(?:\.|(:)|\s*[—–]|\s+-)(\*\*|__)?(?:\s|$))/.exec(rest);
  if (!m || (m[2] && !bold && !m[1] && !m[3])) return null;
  return rest[0];
}

/**
 * Letras escritas na própria linha da pergunta (`1. **Tema:** A) …; B) …`): só depois do rótulo (`:`, `?` ou o
 * negrito que fecha) e começando em A, para um relato numerado ("1. Testei A) e B)") não virar pergunta.
 */
function inlineLetters(afterNumber: string, bold: boolean): string[] {
  const closedAtNumber = afterNumber.startsWith('**');
  const rest = afterNumber.replace(/^(?:\*\*)?\s*/, '');
  const labelEnds = [rest.indexOf(':'), rest.indexOf('?')].filter((i) => i >= 0).map((i) => i + 1);
  // O negrito aberto antes do número ("**1. Escolha** A) …") fecha no fim do rótulo.
  const close = bold && !closedAtNumber ? rest.indexOf('**') : rest.startsWith('**') ? rest.indexOf('**', 2) : -1;
  if (close >= 0) labelEnds.push(close + 2);
  if (!labelEnds.length) return [];
  const tail = rest.slice(Math.min(...labelEnds));
  const letters: string[] = [];
  for (const m of tail.matchAll(/(?:^|[\s;,·—–])(?:\*\*)?([A-F])\)(?:\*\*)?(?=\s)/g)) {
    const before = tail.slice(0, (m.index ?? 0) + m[0].lastIndexOf(`${m[1]})`)).replace(/\*\*$/, '').trimEnd();
    // Entre uma opção e a seguinte vem separador de lista ou "ou"; "A) login e B) logout" é relato.
    if (letters.length && !/(?:[;,·—–]|(?:^|\s)(?:ou|or))$/.test(before)) break;
    letters.push(m[1]);
  }
  return letters[0] === 'A' ? letters : [];
}

/** A próxima linha com texto não é uma opção que recomeça as letras (`1. Prazo?` seguido de `- A) hoje` é pergunta). */
function continuesOption(letters: readonly string[], markdown: string, from: number): boolean {
  let next: string | null = null;
  for (let at = from; at < markdown.length;) {
    const nl = markdown.indexOf('\n', at);
    const end = nl < 0 ? markdown.length : nl + 1;
    const line = markdown.slice(at, end).trimStart();
    at = end;
    if (line.trim()) { next = optionLetter(line); break; }
  }
  const last = letters[letters.length - 1];
  return next === null || (last !== undefined && next.charCodeAt(0) === last.charCodeAt(0) + 1);
}

/**
 * Cada pergunta com o fim do trecho dela na fonte: depois da última opção e das linhas que a continuam, até a
 * linha em branco ou a próxima pergunta. A conversa põe as letras ali, logo abaixo da pergunta.
 */
export function letteredCuts(markdown: string): [number, LetteredQuestion][] {
  const groups: LetteredQuestion[] = [];
  // Fim de cada letra de cada grupo, e se a opção ainda continua nas linhas seguintes.
  const ends: number[][] = [];
  // Letras da linha da pergunta e o fim dela; valem só se a pergunta não tiver opção em linha própria.
  const inline: ([string[], number] | null)[] = [];
  let open = false;
  // Passos numerados ("1. Arraste…") logo abaixo da opção de uma pergunta única continuam a opção.
  let sublist = false;
  let fence: string | null = null;
  // Recuo da última opção: a linha mais recuada que ela é um item dela ("  - A) detalhe"), não outra opção.
  let optionIndent = 0;
  let at = 0;
  while (at < markdown.length) {
    const nl = markdown.indexOf('\n', at);
    const end = nl < 0 ? markdown.length : nl + 1;
    const raw = markdown.slice(at, end);
    const line = raw.trimStart();
    const indent = raw.length - line.length;
    at = end;
    const marker = FENCES.find((m) => line.startsWith(m));
    if (fence === null && marker) { fence = marker; continue; }
    if (fence !== null && marker === fence) { fence = null; continue; }
    if (fence !== null) { open = false; continue; }
    let question = questionNumber(line);
    // O passo continua a opção pelo mesmo caminho de qualquer linha que a continua.
    if (question && open && groups[groups.length - 1]?.number === null && (question[0] === 1 || sublist)
      && continuesOption(groups[groups.length - 1].letters, markdown, end)) {
      sublist = true;
      question = null;
    }
    const nested = !!ends[ends.length - 1]?.length && indent >= optionIndent + 2;
    const letter = !question && !nested ? optionLetter(line) : null;
    if (question) {
      const [number, afterNumber, bold] = question;
      groups.push({ number, letters: [] });
      ends.push([]);
      const letters = inlineLetters(afterNumber, bold);
      inline.push(letters.length ? [letters, end] : null);
      // A linha seguinte pode continuar a última opção escrita na linha da pergunta.
      open = letters.length > 0;
    } else if (letter !== null) {
      if (!groups.length) { groups.push({ number: null, letters: [] }); ends.push([]); inline.push(null); }
      sublist = false;
      groups[groups.length - 1].letters.push(letter);
      ends[ends.length - 1].push(end);
      optionIndent = indent;
      open = true;
    } else if (!line.trim()) {
      open = false;
    } else if (open) {
      const last = ends[ends.length - 1];
      const own = inline[inline.length - 1];
      if (last?.length) last[last.length - 1] = end;
      else if (own) own[1] = end;
    }
  }
  // Letras seguidas a partir da primeira, seja qual for (A-B, C-D); uma letra solta não é escolha.
  const out: [number, LetteredQuestion][] = [];
  groups.forEach((group, i) => {
    const own = inline[i];
    // As letras da linha da pergunta valem sozinhas ou quando as de baixo continuam a sequência delas.
    if (own && (!group.letters.length || group.letters[0].charCodeAt(0) === own[0][own[0].length - 1].charCodeAt(0) + 1)) {
      group.letters = [...own[0], ...group.letters];
      ends[i] = [...own[0].map(() => own[1]), ...ends[i]];
    }
    const first = group.letters[0]?.charCodeAt(0) ?? 0;
    let run = 0;
    while (run < group.letters.length && group.letters[run].charCodeAt(0) === first + run) run++;
    if (run >= 2) out.push([ends[i][run - 1], { number: group.number, letters: group.letters.slice(0, run) }]);
  });
  // Uma pergunta só não leva número: o número vinha de uma lista comum antes dela ("1. fiz X").
  if (out.length === 1) out[0][1].number = null;
  return out;
}

/** Intervalos na fonte do corte, para desenhar a pergunta sem alterar o Markdown nem a resposta. */
type Span = [number, number];
export interface LetteredPresentation {
  prompt: Span;
  options: { letter: Span; title: Span; recommendation: Span | null; explanation: Span }[];
}

const recommendationTag = /^\((recomendad[oa]|recommended)\)$/i;

/** No histórico, a definição de um link pode vir só depois da última pergunta. */
export function hasMarkdownDefinitions(markdown: string): boolean {
  return /^[ \t]*\[[^\r\n]+\]:/m.test(markdown);
}

/** O marcador é texto do agente, no idioma e na grafia que ele usou. */
export function splitRecommendation(label: string): { title: string; recommendation: string } | null {
  const suffix = label.trimEnd().split(/\s+/).at(-1) ?? '';
  const recommendation = recommendationTag.exec(suffix)?.[1];
  const title = label.trimEnd().slice(0, -suffix.length).trimEnd();
  return title && recommendation ? { title, recommendation } : null;
}

/** Só aceita a forma inequívoca, com enunciado e uma opção por linha. Os botões vêm sempre de letteredCuts. */
export function letteredPresentation(markdown: string, from: number, end: number, question: LetteredQuestion): LetteredPresentation | null {
  if (from < 0 || end > markdown.length) return null;
  let prompt: Span | null = null;
  const starts: number[] = [];
  for (let at = from; at < end;) {
    const nl = markdown.indexOf('\n', at);
    const next = nl < 0 || nl >= end ? end : nl + 1;
    const raw = markdown.slice(at, next);
    const line = raw.trim();
    const start = at + raw.length - raw.trimStart().length;
    at = next;
    if (!line) continue;
    // Código que atravessa linhas e links por referência precisam do Markdown inteiro.
    if (/^(?: {4}| *\t)/.test(raw) || line.startsWith('~~~') || line.includes('``') || line.split('`').length % 2 === 0
      || line.split('**').length % 2 === 0 || !completeLinks(line)) return null;
    const letter = optionLetter(line);
    if (letter) {
      if (letter !== question.letters[starts.length]) return null;
      starts.push(start);
    } else if (!starts.length) {
      prompt = [start, start + line.length];
    }
  }
  if (!prompt || !starts.length || starts.length !== question.letters.length) return null;
  const label = markdown.slice(...prompt);
  if (!/\?(?:\*\*)?$/.test(label) || (question.number !== null && questionNumber(label)?.[0] !== question.number)) return null;
  const options: LetteredPresentation['options'] = [];
  for (const [i, start] of starts.entries()) {
    const option = optionPresentation(markdown, start, starts[i + 1] ?? end);
    if (!option) return null;
    options.push(option);
  }
  return { prompt, options };
}

function optionPresentation(markdown: string, start: number, end: number): LetteredPresentation['options'][number] | null {
  const source = markdown.slice(start, end).trimEnd();
  const first = source.split('\n', 1)[0].trimEnd();
  const match = /^(?:[-*+] )?(\*\*)?([A-F])\)[ \t]+/.exec(first);
  if (!match) return null;
  const letter = start + match[0].indexOf(match[2]);
  let body = first.slice(match[0].length);
  const bold = !!match[1] || body.startsWith('**');
  if (!match[1] && bold) body = body.slice(2);
  const titleStart = start + first.length - body.length;
  // O hífen também pode ser uma subtração. Nesse caso, deixe a opção como veio.
  if (body.includes(' - ')) return null;
  const split = bold ? body.indexOf('**') : body.search(/ [—–] /);
  if (bold && split < 0) return null;
  const label = (split < 0 ? body : body.slice(0, split)).trimEnd();
  const inside = splitRecommendation(label);
  const title = inside?.title ?? label;
  // Não parta uma ligação ou código que contenha o próprio separador.
  if (!title || recommendationTag.test(title) || title.includes('**') || title.split('`').length % 2 === 0 || !completeLinks(title)) return null;
  let rest = split < 0 ? '' : body.slice(split + (bold ? 2 : 0)).trimStart();
  const outside = recommendationTag.exec(rest.split(/\s+/, 1)[0]);
  if (inside && outside) return null;
  let recommendation: Span | null = null;
  if (inside) {
    const close = titleStart + label.length - 1;
    recommendation = [close - inside.recommendation.length, close];
  } else if (outside) {
    const open = start + first.length - rest.length + 1;
    recommendation = [open, open + outside[1].length];
    rest = rest.slice(outside[0].length).trimStart();
  }
  rest = rest.replace(/^[—–]\s+/, '');
  const finish = start + source.length;
  const explanation = source.slice(first.length - rest.length).trimStart();
  // Dar um título ao trecho não pode deixar a ênfase aberta de um lado e fechada do outro.
  if (['*', '_', '~'].some((m) => title.includes(m) && explanation.includes(m))) return null;
  return {
    letter: [letter, letter + 1], title: [titleStart, titleStart + title.length], recommendation,
    explanation: [finish - explanation.length, finish],
  };
}

function completeLinks(text: string): boolean {
  return !/[\[\]]/.test(text) || (text.split('[').length === text.split(']').length
    && !/\](?!\()/.test(text) && text.indexOf(')', text.lastIndexOf('](') + 2) !== -1);
}

export function composeLettered(picks: LetteredPicks): string {
  return [...picks].sort(([a], [b]) => (a ?? 0) - (b ?? 0))
    .map(([number, letters]) => answerOf(number, letters)).join(' ');
}

/** Toda pergunta da resposta tem letra marcada: só então as respostas saem juntas. */
export function letteredComplete(questions: readonly LetteredQuestion[], picks: LetteredPicks | undefined): boolean {
  return questions.length > 0 && !!picks && questions.every((q) => picks.has(q.number));
}

/** Marca a letra junto das outras da mesma pergunta, ou a desmarca quando já estava marcada. */
export function toggleLettered(picks: LetteredPicks, number: number | null, letter: string): Map<number | null, string> {
  const next = new Map(picks);
  const before = next.get(number) ?? '';
  const letters = before.includes(letter) ? before.replace(letter, '') : [...before, letter].sort().join('');
  if (letters) next.set(number, letters);
  else next.delete(number);
  return next;
}

/** Letras marcadas na última resposta de uma conversa e o que elas puseram no rascunho. */
export interface LetteredEntry {
  message: string;
  picks: LetteredPicks;
  /** Onde ficou a resposta da pergunta sem número: a letra sozinha se confunde com uma palavra do comentário. */
  at?: number;
  /** O rascunho de antes de a pergunta ficar sem letra: a próxima letra dela entra no mesmo lugar. */
  undone?: { number: number | null; text: string; draft: string; picks: LetteredPicks; at?: number };
}

const NONE: LetteredPicks = new Map();
const LETTERS = 'ABCDEF';
const answerOf = (number: number | null, letters: string) => `${number ?? ''}${letters}`;
const joinAround = (head: string, tail: string) => [head.trimEnd(), tail.trimStart()].filter(Boolean).join(' ');

/**
 * Onde está a resposta da pergunta no rascunho, ou como a pessoa a deixou (`1AC` que virou `1A` ou `1ABC`). Sem número,
 * vale a mais perto de `near`, e o que sobrou só no próprio lugar.
 */
function answerAt(text: string, number: number | null, letters: string, near = 0): [number, number] | null {
  const answer = answerOf(number, letters);
  const words = [...text.matchAll(/[^\s,.;:!?()…—–]+/g)].map((m) => ({ at: m.index, word: m[0] }));
  const distance = (at: number) => (number === null ? Math.abs(at - near) : at);
  const left = new RegExp(`^${number ?? ''}(?=.)${[...(number === null ? letters : LETTERS)].map((letter) => `${letter}?`).join('')}$`);
  const found = words.filter(({ word }) => word === answer).sort((a, b) => distance(a.at) - distance(b.at))[0]
    ?? words.find(({ at, word }) => left.test(word) && (number !== null || at === near));
  return found ? [found.at, found.at + found.word.length] : null;
}

/**
 * O rascunho com as letras de `after`: a pergunta que já tinha resposta em `before` a troca onde ela estiver, e a que
 * ainda não tinha entra no fim, depois do que a pessoa escreveu. Um texto por pergunta, na ordem: quem acompanha os
 * trechos ditados só enxerga uma mudança por vez.
 */
function mergeLettered(draft: string, before: LetteredPicks, after: LetteredPicks, near?: number): { steps: string[]; at?: number } {
  let text = draft.trim() ? draft : '';
  let at: number | undefined;
  const steps: string[] = [];
  // As que saem vêm antes: a posição guardada da resposta sem número já conta com elas fora.
  for (const number of [...[...before.keys()].filter((n) => !after.has(n)), ...[...after.keys()].sort((a, b) => (a ?? 0) - (b ?? 0))]) {
    const [old, letters] = [before.get(number), after.get(number)];
    const answer = letters && answerOf(number, letters);
    const found = old ? answerAt(text, number, old, near) : null;
    if (found) {
      const [head, tail] = [text.slice(0, found[0]), text.slice(found[1])];
      // Troca só o trecho da resposta: as quebras de linha que a pessoa pôs em volta ficam.
      text = answer ? head + answer + tail : joinAround(head, tail);
    } else if (answer) {
      text += !text || /\s$/.test(text) ? answer : ` ${answer}`;
    }
    if (number === null && answer) at = found ? found[0] : text.length - answer.length;
    steps.push(text);
  }
  return { steps, at };
}

/** Marca ou desmarca a letra e leva a resposta ao rascunho; `steps` termina no texto novo. */
export function pickLettered(entry: LetteredEntry | undefined, message: string, number: number | null, letter: string, draft: string): { entry: LetteredEntry; steps: string[] } {
  // Resposta nova recomeça a escolha; as letras que a anterior pôs no rascunho seguem conhecidas, para serem trocadas.
  const same = entry?.message === message ? entry : undefined;
  const picks = toggleLettered(same?.picks ?? NONE, number, letter);
  const undone = same?.undone?.number === number && same.undone.text === draft ? same.undone : undefined;
  const from = undone ?? { draft, picks: entry?.picks ?? NONE, at: entry?.at };
  const { steps, at } = mergeLettered(from.draft, from.picks, picks, from.at);
  if (undone) steps.unshift(undone.draft);
  return { steps, entry: { message, picks, at, undone: picks.has(number) ? undefined : { ...from, number, text: steps.at(-1)! } } };
}
