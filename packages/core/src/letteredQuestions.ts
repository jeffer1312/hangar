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

export function composeLettered(picks: LetteredPicks): string {
  return [...picks].sort(([a], [b]) => (a ?? 0) - (b ?? 0))
    .map(([number, letters]) => `${number ?? ''}${letters}`).join(' ');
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

const edge = (c: string | undefined) => c === undefined || /\s/.test(c);

/**
 * Onde `word` aparece como palavra inteira: no fim do texto, onde o toque a põe, senão a primeira. Uma frase que começa
 * com "A" antes da resposta `A` não é tomada por ela.
 */
function wordAt(text: string, word: string): number | null {
  const last = text.trimEnd().length - word.length;
  if (word && last >= 0 && text.startsWith(word, last) && edge(text[last - 1])) return last;
  for (let at = word ? text.indexOf(word) : -1; at >= 0; at = text.indexOf(word, at + word.length)) {
    if (edge(text[at - 1]) && edge(text[at + word.length])) return at;
  }
  return null;
}

const joinAround = (head: string, tail: string) => [head.trimEnd(), tail.trimStart()].filter(Boolean).join(' ');

const questionOf = (answer: string) => /^[0-9]*/.exec(answer)![0];

/** Onde está a resposta `answer` no rascunho, ou o que a pessoa deixou dela (`1AC` que virou `1A`). */
function answerAt(text: string, answer: string): [number, number] | null {
  const at = wordAt(text, answer);
  if (at !== null) return [at, at + answer.length];
  const number = questionOf(answer);
  const left = number ? text.split(/\s+/).find((word) => questionOf(word) === number && /^[A-F]+$/.test(word.slice(number.length))) : undefined;
  const leftAt = left ? wordAt(text, left) : null;
  return left && leftAt !== null ? [leftAt, leftAt + left.length] : null;
}

/**
 * O rascunho com as respostas de `next`: a pergunta que já tinha resposta em `previous` a troca onde ela estiver, e a
 * que ainda não tinha entra no fim, depois do que a pessoa escreveu.
 */
export function mergeLettered(draft: string, previous: string, next: string): string {
  const pending = new Map(next.split(' ').filter(Boolean).map((answer) => [questionOf(answer), answer]));
  let text = draft.trim() ? draft : '';
  for (const old of previous.split(' ').filter(Boolean)) {
    const found = answerAt(text, old);
    if (!found) continue;
    const [head, tail] = [text.slice(0, found[0]), text.slice(found[1])];
    const answer = pending.get(questionOf(old));
    // Troca só o trecho da resposta: as quebras de linha que a pessoa pôs em volta ficam.
    text = answer ? head + answer + tail : joinAround(head, tail);
    pending.delete(questionOf(old));
  }
  for (const answer of pending.values()) text += edge(text.at(-1)) ? answer : ` ${answer}`;
  return text;
}
