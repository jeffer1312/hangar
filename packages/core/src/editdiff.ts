import type { PatchHunk } from './types';

// Diff linha-a-linha pro card de Edit/MultiEdit do chat (o "diff estilo Pi": old a esquerda, new a
// direita). Fonte = old_string/new_string do tool_input — NAO e um unified diff de arquivo, entao os
// numeros de linha sao relativos ao TRECHO editado (1-based), nao ao arquivo inteiro.
//
// Myers O(ND) com trace pra backtrack. Acima de um teto de tamanho cai no fallback prefixo/sufixo
// (diff valido, so nao-minimo) pra nunca travar a UI num pathologico gigante.

export type EditOp = 'ctx' | 'del' | 'add';
export interface OpLine { op: EditOp; text: string }

export interface SplitCell { num: number; text: string }
export interface SplitRow {
  left: SplitCell | null;    // null = lado vazio (o app desenha o hachurado)
  right: SplitCell | null;
}

export interface EditDiff {
  ops: OpLine[];             // visao unificada (celular): ctx/del/add na ordem
  rows: SplitRow[];          // visao lado a lado (desktop): del[i] pareado com add[i]
  add: number;               // linhas adicionadas
  del: number;               // linhas removidas
}

// Abaixo disto vai no Myers completo; acima, so trim de prefixo/sufixo (meio vira del+add em bloco).
// O teto e na SOMA: o Myers guarda D copias de 2(n+m)+1 inteiros, e D chega a n+m. Um teto no produto
// deixava passar arquivo novo (n=0, produto 0) de dezenas de milhares de linhas.
const MYERS_MAX_LINES = 2000;

function splitLines(s: string): string[] {
  if (s === '') return [];
  const t = s.endsWith('\n') ? s.slice(0, -1) : s;
  return t.split('\n');
}

function myers(a: string[], b: string[]): OpLine[] {
  const n = a.length, m = b.length;
  const max = n + m;
  const off = max;
  const v = new Int32Array(2 * max + 1);
  const trace: Int32Array[] = [];
  let found = 0;

  outer: for (let d = 0; d <= max; d++) {
    for (let k = -d; k <= d; k += 2) {
      let x: number;
      if (k === -d || (k !== d && v[k - 1 + off] < v[k + 1 + off])) x = v[k + 1 + off];
      else x = v[k - 1 + off] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) { x++; y++; }
      v[k + off] = x;
      if (x >= n && y >= m) { found = d; break outer; }
    }
    trace.push(v.slice());
  }

  // Backtrack do fim pro inicio, remontando as operacoes.
  const ops: OpLine[] = [];
  let x = n, y = m;
  for (let d = found; d > 0; d--) {
    const vPrev = trace[d - 1];
    const k = x - y;
    const prevK = (k === -d || (k !== d && vPrev[k - 1 + off] < vPrev[k + 1 + off])) ? k + 1 : k - 1;
    const prevX = vPrev[prevK + off];
    const prevY = prevX - prevK;
    while (x > prevX && y > prevY) { ops.push({ op: 'ctx', text: a[--x] }); y--; }
    if (x === prevX) ops.push({ op: 'add', text: b[--y] });
    else ops.push({ op: 'del', text: a[--x] });
  }
  while (x > 0 && y > 0) { ops.push({ op: 'ctx', text: a[--x] }); y--; }
  while (x > 0) ops.push({ op: 'del', text: a[--x] });
  while (y > 0) ops.push({ op: 'add', text: b[--y] });
  return ops.reverse();
}

function prefixSuffixFallback(a: string[], b: string[]): OpLine[] {
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const ops: OpLine[] = [];
  for (let i = 0; i < pre; i++) ops.push({ op: 'ctx', text: a[i] });
  for (let i = pre; i < a.length - suf; i++) ops.push({ op: 'del', text: a[i] });
  for (let i = pre; i < b.length - suf; i++) ops.push({ op: 'add', text: b[i] });
  for (let i = a.length - suf; i < a.length; i++) ops.push({ op: 'ctx', text: a[i] });
  return ops;
}

/** Pareia as ops em linhas lado a lado: bloco del+add vira linhas "alteradas" (1 a 1 pelo indice);
 * o que sobra de um lado fica com o outro lado vazio. Numeros relativos ao trecho (1-based). */
export function pairRows(ops: OpLine[]): SplitRow[] {
  const rows: SplitRow[] = [];
  let oldNum = 1, newNum = 1, i = 0;
  while (i < ops.length) {
    if (ops[i].op === 'ctx') {
      rows.push({ left: { num: oldNum++, text: ops[i].text }, right: { num: newNum++, text: ops[i].text } });
      i++;
      continue;
    }
    const dels: string[] = [], adds: string[] = [];
    while (i < ops.length && ops[i].op !== 'ctx') {
      (ops[i].op === 'del' ? dels : adds).push(ops[i].text);
      i++;
    }
    const paired = Math.min(dels.length, adds.length);
    for (let j = 0; j < paired; j++) rows.push({ left: { num: oldNum++, text: dels[j] }, right: { num: newNum++, text: adds[j] } });
    for (let j = paired; j < dels.length; j++) rows.push({ left: { num: oldNum++, text: dels[j] }, right: null });
    for (let j = paired; j < adds.length; j++) rows.push({ left: null, right: { num: newNum++, text: adds[j] } });
  }
  return rows;
}

/** Diff de um par old_string/new_string. Identicos -> tudo ctx (replace no-op, raro mas valido). */
export function computeEditDiff(oldText: string, newText: string): EditDiff {
  const a = splitLines(oldText);
  const b = splitLines(newText);
  const ops = a.length + b.length > MYERS_MAX_LINES ? prefixSuffixFallback(a, b) : myers(a, b);
  let add = 0, del = 0;
  for (const o of ops) { if (o.op === 'add') add++; else if (o.op === 'del') del++; }
  return { ops, rows: pairRows(ops), add, del };
}

// Dois dialetos no transcript: Claude Code (Edit/MultiEdit com file_path + old_string/new_string)
// e Pi (edit com path + edits[] de oldText/newText — sempre em lista, mesmo edit unico).
function normEdit(e: unknown): { oldText: string; newText: string } | null {
  if (!e || typeof e !== 'object') return null;
  const r = e as Record<string, unknown>;
  const oldText = typeof r.old_string === 'string' ? r.old_string : typeof r.oldText === 'string' ? r.oldText : null;
  const newText = typeof r.new_string === 'string' ? r.new_string : typeof r.newText === 'string' ? r.newText : null;
  return oldText !== null && newText !== null ? { oldText, newText } : null;
}

/** Edições de um patch do Codex (`apply_patch`), que chega como texto e não como campos.
 *
 * O formato nomeia cada arquivo numa linha `*** <verbo> File: <path>` e daí em diante usa as marcas
 * de diff de sempre: ` ` contexto, `-` saiu, `+` entrou. Aqui os dois lados são RECONSTRUÍDOS — o
 * lado velho é contexto + removidas, o novo é contexto + adicionadas — e o EditDiff recalcula o
 * diff a partir deles, então o cartão sai igual ao de uma edição do Claude.
 *
 * Um bloco por arquivo, e não um só com tudo junto: dois arquivos concatenados virariam um diff
 * onde o fim de um e o começo do outro parecem a mesma mudança.
 */
// Os marcadores são reconhecidos pela FORMA INTEIRA, não pelo prefixo `*** `: uma linha de conteúdo
// que comece assim (um divisor de markdown sendo editado, por exemplo) fecharia o bloco do arquivo
// no meio e o resto do diff sumiria do cartão, calado.
const MARCA_ARQUIVO = /^\*\*\* (?:Add|Update|Delete|Move) File: /;
const MARCA_PATCH = /^\*\*\* (?:Begin|End) Patch\s*$/;
// `*** Move to: <path>` é o renomear, e vem DENTRO de um bloco `Update File:` — não abre bloco novo
// nem é conteúdo do arquivo. Sem esta linha ele caía no ramo de contexto e aparecia nos dois lados
// do diff, como se fosse texto do arquivo.
const MARCA_MOVE = /^\*\*\* Move to: /;

interface PatchBlock { path: string; oldText: string; newText: string }

function patchBlocks(patch: string): PatchBlock[] | null {
  const out: PatchBlock[] = [];
  let caminho = '';
  let velho: string[] | null = null;
  let novo: string[] = [];
  const fecha = () => {
    if (velho === null) return;
    // Bloco sem nenhuma linha (`*** Delete File:` sozinho, arquivo vazio) não vira cartão de diff:
    // "sem mudança" seria mentira, e o <pre> com o texto do patch diz mais.
    if (velho.length || novo.length) out.push({ path: caminho, oldText: velho.join('\n'), newText: novo.join('\n') });
    velho = null;
    novo = [];
  };
  for (const linha of patch.split('\n')) {
    if (MARCA_ARQUIVO.test(linha)) { fecha(); velho = []; novo = []; caminho = linha.replace(MARCA_ARQUIVO, '').trim(); continue; }
    if (MARCA_PATCH.test(linha)) { fecha(); continue; }    // Begin/End Patch
    if (velho === null) continue;
    if (MARCA_MOVE.test(linha)) continue;                  // renomear: metadado, não conteúdo
    if (linha.startsWith('@@')) continue;                  // cabeçalho de trecho: não é conteúdo
    // `\ No newline at end of file` é NOTA do diff, não linha do arquivo — entrando nos dois lados
    // ela apareceria como contexto no cartão, texto que não existe em arquivo nenhum.
    if (linha.startsWith('\\')) continue;
    if (linha.startsWith('-')) velho.push(linha.slice(1));
    else if (linha.startsWith('+')) novo.push(linha.slice(1));
    else { const ctx = linha.startsWith(' ') ? linha.slice(1) : linha; velho.push(ctx); novo.push(ctx); }
  }
  fecha();
  return out.length ? out : null;
}

/** Analisador único: cada edição com o arquivo dela. `extractEdits` e `extractEditPaths` são projeções daqui, então
 * o alinhamento entre os dois é estrutural. Fora do patch o arquivo é o da entrada, igual para todas. */
function extractEditBlocks(toolName: string | null | undefined, input: unknown): PatchBlock[] | null {
  if (!input || typeof input !== 'object') return null;
  const name = (toolName ?? '').toLowerCase();
  const rec = input as Record<string, unknown>;
  if (name === 'apply_patch') {
    // O `apply_patch` é a edição de arquivo do Codex. O backend entrega o patch já limpo em
    // `patch` (nas versões novas ele chega escapado dentro de uma string JS); `code` é o que ficou
    // do invólucro. Sem este caso a edição caía no <pre> cru, enquanto a mesma edição feita pelo
    // Claude ganhava cartão de diff.
    const patch = typeof rec.patch === 'string' ? rec.patch : rec.code;
    return typeof patch === 'string' ? patchBlocks(patch) : null;
  }
  const edits = inputEdits(name, rec);
  if (!edits) return null;
  const path = extractFilePath(input);
  return edits.map((e) => ({ path, ...e }));
}

/** As edições escritas nos campos da entrada (tudo, menos o patch do Codex). */
function inputEdits(name: string, rec: Record<string, unknown>): { oldText: string; newText: string }[] | null {
  if (name === 'write') {
    // Os tres providers escrevem arquivo com `content`, mudando so o nome do caminho (medido
    // 24/08/2026 nos transcripts desta maquina: Claude `file_path`+`content`, Pi `path`+`content`,
    // Kimi `path`+`content` e as vezes `mode: overwrite|append`). Quem le o caminho e o
    // extractFilePath, entao aqui basta o conteudo.
    //
    // `mode: append` NAO ganha tratamento proprio: o diff mostra as linhas que ENTRARAM no arquivo,
    // e no append e exatamente isso que elas sao — mais literal que no overwrite, onde nao temos o
    // conteudo anterior pra comparar e "tudo adicao" ja e a aproximacao aceita. Conferido num append
    // real (24/08/2026): o `content` tinha 27.004 bytes comecando em "### Task 0", enquanto o
    // arquivo final ficou com 40.291 comecando no titulo — ou seja, o campo traz SO o trecho
    // acrescentado. Se um dia vier o arquivo inteiro, o diff infla e este caso precisa de dono.
    //
    // Conteudo vazio (arquivo zerado) volta null de proposito: o diff diria "sem mudanca", enquanto
    // o <pre> com o tool_result ainda diz "File created successfully".
    return typeof rec.content === 'string' && rec.content !== ''
      ? [{ oldText: '', newText: rec.content }]
      : null;
  }
  if (name !== 'edit' && name !== 'multiedit') return null;
  const single = normEdit(rec);
  if (single) return [single];
  if (Array.isArray(rec.edits)) {
    const out: { oldText: string; newText: string }[] = [];
    for (const e of rec.edits) {
      const ne = normEdit(e);
      if (!ne) return null;
      out.push(ne);
    }
    return out.length ? out : null;
  }
  return null;
}

/** Extrai a lista de edicoes do tool_input (Edit/MultiEdit do Claude, edit do Pi — case-insensitive).
 * Write entra como edicao de oldText vazio (tudo adicao), que e como o proprio Claude Code desenha.
 * null = shape desconhecido (provider mudou o formato) -> o card cai no <pre> cru de sempre. */
export function extractEdits(toolName: string | null | undefined, input: unknown): { oldText: string; newText: string }[] | null {
  return extractEditBlocks(toolName, input)?.map(({ oldText, newText }) => ({ oldText, newText })) ?? null;
}

/** O arquivo de cada edição que `extractEdits` devolve, na mesma ordem e quantidade. Só a pele Terminal usa,
 * para separar os arquivos de um patch do Codex; fica fora do `extractEdits` para não mudar a assinatura dele. */
export function extractEditPaths(toolName: string | null | undefined, input: unknown): string[] | null {
  return extractEditBlocks(toolName, input)?.map((b) => b.path) ?? null;
}

/** file_path (Claude) ou path (Pi) do arquivo que a ferramenta toca (Edit, Read) — usado pra detectar a linguagem do highlight. */
export function extractFilePath(input: unknown): string {
  if (!input || typeof input !== 'object') return '';
  const rec = input as Record<string, unknown>;
  const bruto = rec.file_path ?? rec.path ?? '';
  // Um patch do Codex toca N arquivos, então `file_path` chega como LISTA. `String(['/a','/b'])`
  // daria "/a,/b", que não é caminho nenhum — quem lê isto quer UM caminho (é daí que sai a
  // linguagem do realce), e o primeiro é o que o cartão está mostrando no topo.
  if (Array.isArray(bruto)) return bruto.length ? String(bruto[0]) : '';
  return String(bruto);
}

export type Span = [number, number];
export interface NumberedLine { op: EditOp; oldNum: number | null; newNum: number | null; text: string; spans: Span[] }
/** `clipped`: alguma linha passou do teto e foi cortada.
 * `paths`: o arquivo de cada trecho, quando a origem sabe (edições da entrada); o patch do resultado não traz. */
export interface NumberedDiff { hunks: NumberedLine[][]; add: number; del: number; clipped?: boolean; paths?: string[] }

// Palavra, espaço ou UM símbolo: `+` e `'` soltos são justamente o que muda numa troca de concatenação.
const TOKEN_RE = /[\p{L}\p{N}_]+|\s+|[^\p{L}\p{N}_\s]/gu;
// Myers no nível de tokens pode ficar muito caro (memória e tempo crescem com o quadrado do número de tokens).
// Uma linha minificada ou um blob JSON podem ter milhares de tokens; acima deste teto não vale a pena.
const WORD_DIFF_MAX_TOKENS = 600;

/** Trechos trocados dentro de um par de linhas. null = pouco em comum; marcar quase tudo não diz nada. */
export function wordSpans(oldLine: string, newLine: string): { del: Span[]; add: Span[] } | null {
  const a = oldLine.match(TOKEN_RE) ?? [];
  const b = newLine.match(TOKEN_RE) ?? [];
  if (!a.length || !b.length) return null;
  if (a.length + b.length > WORD_DIFF_MAX_TOKENS) return null;
  const del: Span[] = [], add: Span[] = [];
  const push = (list: Span[], from: number, to: number) => {
    const last = list[list.length - 1];
    if (last && last[1] === from) last[1] = to; else list.push([from, to]);
  };
  let x = 0, y = 0, same = 0;
  for (const o of myers(a, b)) {
    const len = o.text.length;
    if (o.op === 'ctx') { same += len; x += len; y += len; }
    else if (o.op === 'del') { push(del, x, x + len); x += len; }
    else { push(add, y, y + len); y += len; }
  }
  return same * 10 >= Math.max(oldLine.length, newLine.length) * 4 ? { del, add } : null;
}

// Dentro de um bloco alterado, a i-ésima removida faz par com a i-ésima adicionada.
function markWords(lines: NumberedLine[]): void {
  let i = 0;
  while (i < lines.length) {
    if (lines[i].op !== 'del') { i++; continue; }
    let dels = 0;
    while (i + dels < lines.length && lines[i + dels].op === 'del') dels++;
    let adds = 0;
    while (i + dels + adds < lines.length && lines[i + dels + adds].op === 'add') adds++;
    for (let k = 0; k < Math.min(dels, adds); k++) {
      const s = wordSpans(lines[i + k].text, lines[i + dels + k].text);
      if (s) { lines[i + k].spans = s.del; lines[i + dels + k].spans = s.add; }
    }
    i += dels + adds;
  }
}

/** Arquivo minificado ou JSON cabe numa linha só: desenhar centenas de milhares de letras num texto trava a tela. */
export const LINE_MAX_CHARS = 2000;
/** Onde se abre a chamada para ler o texto completo: teto maior, só para a tela não travar. */
export const DETAIL_LINE_MAX_CHARS = 20_000;
// Letras iguais que ficam à vista antes da mudança, quando o corte não começa no início da linha.
const LINE_CONTEXT = 200;

/** Pedaço da linha que vai para a tela, a partir de `from`, sem partir um emoji ao meio. */
function lineWindow(text: string, max: number, from: number): [number, number] {
  if (text.length <= max) return [0, text.length];
  const splits = (i: number) => i > 0 && i < text.length && text.charCodeAt(i - 1) >= 0xd800 && text.charCodeAt(i - 1) <= 0xdbff;
  const start = splits(from) ? from - 1 : from;
  const end = Math.min(start + max, text.length);
  return [start, splits(end) ? end - 1 : end];
}

export function clipLine(text: string, max = LINE_MAX_CHARS, from = 0): string {
  const [start, end] = lineWindow(text, max, from);
  return `${start > 0 ? '…' : ''}${text.slice(start, end)}${end < text.length ? '…' : ''}`;
}

/** De onde cortar cada linha: no par removida/adicionada (o mesmo do `pairRows`), perto do que mudou; senão, do início. */
function clipStarts(lines: readonly OpLine[], max: number): number[] {
  const starts = lines.map(() => 0);
  // Numa janela pequena o contexto não pode ocupar o lugar da própria mudança.
  const context = Math.min(LINE_CONTEXT, Math.floor(max / 2));
  let dels: number[] = [], adds: number[] = [];
  const pair = () => {
    for (let k = 0; k < Math.min(dels.length, adds.length); k++) {
      const a = lines[dels[k]].text, b = lines[adds[k]].text;
      if (a.length <= max && b.length <= max) continue;
      let same = 0;
      while (same < a.length && same < b.length && a[same] === b[same]) same++;
      if (same + context >= max) starts[dels[k]] = starts[adds[k]] = same - context;
    }
    dels = []; adds = [];
  };
  lines.forEach((l, i) => { if (l.op === 'ctx') pair(); else (l.op === 'del' ? dels : adds).push(i); });
  pair();
  return starts;
}

/** O diff pronto para desenhar: linhas gigantes cortadas em volta do que mudou. As contagens não mudam. */
export function clipDiff(diff: EditDiff, max = DETAIL_LINE_MAX_CHARS): EditDiff {
  if (!diff.ops.some((o) => o.text.length > max)) return diff;
  const starts = clipStarts(diff.ops, max);
  const ops = diff.ops.map((o, i) => ({ ...o, text: clipLine(o.text, max, starts[i]) }));
  return { ...diff, ops, rows: pairRows(ops) };
}

/** O mesmo corte em cada linha de um texto inteiro (saída de comando, JSON da entrada). */
export function clipLongLines(text: string, max = LINE_MAX_CHARS): string {
  // Quase nenhum texto tem linha comprida: só reparte o que tem.
  for (let from = 0; text.length - from > max;) {
    const end = text.indexOf('\n', from);
    if (end < 0 || end - from > max) return text.split('\n').map((line) => clipLine(line, max)).join('\n');
    from = end + 1;
  }
  return text;
}

function clipNumbered(l: NumberedLine, from: number): void {
  const [start, end] = lineWindow(l.text, LINE_MAX_CHARS, from);
  const shift = start > 0 ? 1 - start : 0;
  l.spans = l.spans.filter(([a, b]) => b > start && a < end).map(([a, b]) => [Math.max(a, start) + shift, Math.min(b, end) + shift]);
  l.text = clipLine(l.text, LINE_MAX_CHARS, from);
}

function finish(hunks: NumberedLine[][]): NumberedDiff {
  let add = 0, del = 0, clipped = false;
  for (const h of hunks) for (const l of h) {
    if (l.op === 'add') add++; else if (l.op === 'del') del++;
    clipped ||= l.text.length > LINE_MAX_CHARS;
  }
  if (!clipped) return { hunks, add, del };
  for (const h of hunks) {
    const starts = clipStarts(h, LINE_MAX_CHARS);
    h.forEach((l, i) => { if (l.text.length > LINE_MAX_CHARS) clipNumbered(l, starts[i]); });
  }
  return { hunks, add, del, clipped };
}

/** Linhas numeradas pela posição real no arquivo, a partir dos trechos gravados pelo Claude Code. */
export function diffFromPatch(patch: PatchHunk[]): NumberedDiff {
  const hunks: NumberedLine[][] = [];
  for (const h of patch) {
    let o = h.old_start, n = h.new_start;
    const lines: NumberedLine[] = [];
    for (const raw of h.lines) {
      if (raw.startsWith('\\')) continue;      // `\ No newline at end of file`: nota do diff
      const text = raw.slice(1);
      if (raw[0] === '-') lines.push({ op: 'del', oldNum: o++, newNum: null, text, spans: [] });
      else if (raw[0] === '+') lines.push({ op: 'add', oldNum: null, newNum: n++, text, spans: [] });
      else lines.push({ op: 'ctx', oldNum: o++, newNum: n++, text, spans: [] });
    }
    if (!lines.length) continue;
    markWords(lines);
    hunks.push(lines);
  }
  return finish(hunks);
}

/** O mesmo formato a partir de old/new: numeração relativa ao trecho, um bloco por edição. */
export function diffFromEdits(edits: { oldText: string; newText: string }[], paths?: string[]): NumberedDiff {
  const hunks: NumberedLine[][] = [];
  const kept: string[] = [];
  edits.forEach((e, i) => {
    let o = 1, n = 1;
    const lines = computeEditDiff(e.oldText, e.newText).ops.map<NumberedLine>((op) =>
      op.op === 'del' ? { op: 'del', oldNum: o++, newNum: null, text: op.text, spans: [] }
        : op.op === 'add' ? { op: 'add', oldNum: null, newNum: n++, text: op.text, spans: [] }
          : { op: 'ctx', oldNum: o++, newNum: n++, text: op.text, spans: [] });
    markWords(lines);
    // Edição sem linha nenhuma não vira trecho, e o caminho dela sai junto.
    if (!lines.length) return;
    hunks.push(lines);
    if (paths) kept.push(paths[i]);
  });
  const out = finish(hunks);
  // Só vale quando há um caminho para cada edição; senão o desenho não sabe de quem é o trecho.
  if (paths && paths.length === edits.length) out.paths = kept;
  return out;
}

/** Patch quando o resultado trouxe; senão, as edições da entrada. */
export function numberedDiff(patch: PatchHunk[] | null | undefined, edits: { oldText: string; newText: string }[], paths?: string[]): NumberedDiff {
  const fromPatch = patch?.length ? diffFromPatch(patch) : null;
  return fromPatch && fromPatch.hunks.length ? fromPatch : diffFromEdits(edits, paths);
}
