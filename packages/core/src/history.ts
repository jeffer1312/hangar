// Costura entre o que JA esta na tela e um historico recem-lido do backend. O Chat carrega em dois
// tempos (cauda primeiro, historico completo em segundo plano), entao duas listas ordenadas viram
// uma — e isso acontece com o SSE entregando eventos no meio do voo. Regra comum as duas funcoes:
// evento que ja esta na tela NUNCA e trocado nem movido; so entra o que falta, do lado certo.
// Consequencia direta: nada que o Chat removeu a mao (a bolha "queued-" aposentada pelo user_msg
// real) volta, porque so acrescentamos ids ausentes — nunca reconstruimos a lista a partir do que
// veio do backend.
import type { ChatEvent } from './types';
import { donoDaLinha } from './covers';

/** Bolha da fila durável que ainda espera a vez: é a que vai atenuada e conta no chip "na fila". */
export function waitsInQueue(e: ChatEvent, provider?: string | null, headless = false): boolean {
  // Codex e Claude sem terminal: a fila é do processo, entregue não conta mais como espera.
  const filaDoProcesso = provider === 'codex' || headless;
  return e.kind === 'user_msg' && e.id.startsWith('queued-') && !e.desistiu && !e.queued_consumed
    && !e.queued_confirmed && !inConversation(e) && (!filaDoProcesso || !e.queued_delivered);
}

/** "Na conversa" só depois de escrita; antes (limite, escrita incerta, adiada) ela espera como a da Fila, no painel. */
function inConversation(e: ChatEvent): boolean {
  return e.queued_conversation === true && e.queued_delivered === true;
}

/** Mandada "Na conversa", escrita e ainda não lida pelo agente: bolha inteira na conversa, com "Em espera". */
export function waitsInConversation(e: ChatEvent): boolean {
  return e.kind === 'user_msg' && e.id.startsWith('queued-') && inConversation(e)
    && !e.queued_confirmed && !e.queued_consumed && !e.desistiu;
}

/** A fila republica ao vivo a entrega que desistiu, mesmo antiga: ela vai para o horário do envio, não para o fim. */
export function givenUpSlot(events: ChatEvent[], ev: ChatEvent): number {
  const sent = ev.desistiu ? ev.queued_ts : null;
  if (sent == null) return events.length;
  let first = -1;
  for (let i = events.length - 1; i >= 0; i--) {
    const ts = events[i].ts;
    if (ts == null) continue;
    if (ts <= sent) return i + 1;
    first = i;
  }
  // Mais velha que tudo que tem horário: antes do primeiro, nunca descartada.
  return first >= 0 ? first : events.length;
}

/** A entrega incerta segura a escrita do terminal. */
export const writeHeld = (problem?: string | null): boolean =>
  problem === 'terminal_input_delivery_unproved' || problem === 'terminal_input_delivery_composer_busy';

/** Entrega da fila que saiu sem prova e segura a fila (aviso "sem prova"). */
export function holdsQueue(e: ChatEvent, problem?: string | null): boolean {
  return writeHeld(problem) && e.id.startsWith('queued-') && e.queued_delivered === true
    && !e.queued_consumed && !e.queued_confirmed && !e.desistiu;
}

/** Descartar não tira o texto do campo do terminal: com texto lá, a pessoa apaga ou envia antes. */
export function discardsHeld(e: ChatEvent, problem?: string | null): boolean {
  return holdsQueue(e, problem) && problem !== 'terminal_input_delivery_composer_busy';
}

/** Mesmo evento com os mesmos campos: chaves iguais, valor idêntico ou objeto de mesmo conteúdo. */
export function sameEvent(a: ChatEvent, b: ChatEvent): boolean {
  const keys = Object.keys(a) as (keyof ChatEvent)[];
  return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && (
    Object.is(a[key], b[key])
    || (typeof a[key] === 'object' && typeof b[key] === 'object' && JSON.stringify(a[key]) === JSON.stringify(b[key]))));
}

export function queuedMessages(events: ChatEvent[], provider?: string | null, headless = false): ChatEvent[] {
  return events.filter(e => waitsInQueue(e, provider, headless));
}

/** Historico COMPLETO recem-buscado + a cauda que ja esta na tela -> lista com os eventos
 *  ANTERIORES a cauda prependados. `null` = nada a fazer (o chamador mantem o que tem):
 *  ou ja temos desde o comeco, ou nao ha um evento em comum pra costurar (transcript trocado por
 *  /clear no meio do voo). Tudo que `full` traz DO ponto de costura em diante e ignorado de
 *  proposito: dali pra frente a tela e a verdade, porque o SSE continuou chegando. */
export function prependOlder(full: ChatEvent[], current: ChatEvent[]): ChatEvent[] | null {
  if (!current.length) return full.length ? full : null;
  const have = new Set(current.map((e) => e.id));
  const cut = full.findIndex((e) => have.has(e.id));
  if (cut <= 0) return null;
  return [...full.slice(0, cut), ...current];
}

/** Página anterior vinda pelo cursor + o que está na tela: entra só o que ainda não está, antes de tudo. */
export function prependPage(page: ChatEvent[], current: ChatEvent[]): ChatEvent[] {
  const have = new Set(current.map((e) => e.id));
  const older = page.filter((e) => !have.has(e.id));
  return older.length ? [...older, ...current] : current;
}

/** Ha um evento em comum entre o historico recem-lido e o que esta na tela? E o que distingue os
 *  DOIS motivos de `prependOlder` devolver null: sem costura (transcript trocado no meio do voo ->
 *  a conversa fica truncada e o usuario precisa saber) ou "ja temos desde o comeco" (normal, calado).
 *  Lista vazia dos dois lados nao e problema nenhum -> true. */
export function hasSeam(full: ChatEvent[], current: ChatEvent[]): boolean {
  if (!full.length || !current.length) return true;
  const have = new Set(current.map((e) => e.id));
  return full.some((e) => have.has(e.id));
}

/** Cauda recem-lida (volta do segundo plano) -> so o que e NOVO entra no fim; o resto da lista
 *  fica intacto. ASSUME ordem cronologica nos dois lados e que `fresh` e a parte MAIS RECENTE: o
 *  que nao esta em `current` vai pro FIM, sem reordenar (o inverso do corte de prependOlder, que
 *  so aceita o que vem ANTES do ponto de costura). Sem NENHUMA sobreposicao (ficou tempo demais
 *  fora e a cauda pulou o que tinhamos, ou o transcript trocou) a cauda passa a ser a verdade:
 *  melhor uma lista curta e continua do que duas metades sem o meio — o historico antigo volta
 *  logo depois pela carga de fundo. O chamador detecta esse caso comparando o primeiro id
 *  antes/depois. */
export function appendTail(tail: ChatEvent[], current: ChatEvent[]): ChatEvent[] {
  if (!tail.length || !current.length) return tail.length ? tail : current;
  const have = new Set(current.map((e) => e.id));
  const fresh = tail.filter((e) => !have.has(e.id));
  if (fresh.length === tail.length) return tail;
  return fresh.length ? [...current, ...fresh] : current;
}

/** O Antigravity grava o carimbo em segundos inteiros: o eco de uma entrada entregue pode ficar até 1 s antes do
 *  `queued_ts` fracionário. Carimbo com fração e entrada não entregue comparam sem folga. */
const TRUNCATED_TS_SLACK_S = 1;

/** Mensagem real que chegou pelo REST aposenta a bolha da fila dona da linha, como o caminho do SSE
 *  (Chat.svelte). Só reais que não estavam na tela, e só bolhas enfileiradas antes dela; a real cuja
 *  bolha o Chat já aposentou (`retiredBefore`) não leva outra junto. */
function retireQueuedCoveredBy(events: ChatEvent[], fresh: ReadonlySet<string>, retiredBefore: ChatEvent[], eligibleQueued?: ReadonlySet<string>,
  unsureOwners: ChatEvent[] = []): { events: ChatEvent[]; retired: string[] } {
  let out = events;
  const retired: string[] = [];
  let pending = retiredBefore.filter((e) => !!e.text);
  let unsure = unsureOwners.filter((e) => !!e.text);
  const retire = (i: number) => { retired.push(out[i].id); out = [...out.slice(0, i), ...out.slice(i + 1)]; };
  for (const real of events) {
    if (real.kind !== 'user_msg' || !real.text || real.id.startsWith('queued-') || !fresh.has(real.id)) continue;
    const consumed = donoDaLinha(real.text, pending.map((e) => e.text!));
    if (consumed >= 0) { pending = pending.filter((_, i) => i !== consumed); continue; }
    const filas = out.flatMap((e, i) => (e.kind === 'user_msg' && e.id.startsWith('queued-') && e.text
      && (!eligibleQueued || eligibleQueued.has(e.id))
      && (real.ts == null || e.queued_ts == null || real.ts + (e.queued_delivered === true && Number.isInteger(real.ts) ? TRUNCATED_TS_SLACK_S : 0) >= e.queued_ts) ? [{ i, text: e.text }] : []));
    // Com bolha que saiu da tela e pode ser a dona, só a que o servidor diz entregue sai antes dela: a não entregue
    // não produziu esta mensagem enquanto houver outra dona possível.
    const sure = unsure.length ? filas.filter((f) => out[f.i].queued_delivered === true || !!out[f.i].queued_consumed) : filas;
    const dono = donoDaLinha(real.text, sure.map((f) => f.text));
    if (dono >= 0) { retire(sure[dono].i); continue; }
    const own = donoDaLinha(real.text, unsure.map((e) => e.text!));
    if (own >= 0) { unsure = unsure.filter((_, i) => i !== own); continue; }
    const any = sure === filas ? -1 : donoDaLinha(real.text, filas.map((f) => f.text));
    if (any >= 0) retire(filas[any].i);
  }
  return { events: out, retired };
}

/** Junta a cauda REST com eventos que o SSE já colocou na tela durante a mesma carga. */
export function mergeHistoryWithLive(
  history: ChatEvent[],
  current: ChatEvent[],
  options: {
    preserveNoSeam?: boolean;
    removedIds?: ReadonlySet<string>;
    cachedEvents?: ReadonlySet<ChatEvent>;
    retireQueuedFromCurrent?: boolean;
  } = {},
): ChatEvent[] {
  return mergeHistoryWithLiveRetiring(history, current, options).events;
}

/** Igual ao `mergeHistoryWithLive`, devolvendo também as bolhas da fila aposentadas: quem chama as
 *  soma ao que já retirou, para a reconexão do SSE não devolvê-las. `dropStaleQueued`: na costura, a bolha
 *  da fila de `cachedEvents` que o servidor não devolve mais sai (a fila mudou com a tela fora do ar), e a
 *  que ele devolve vem com os campos dele. */
export function mergeHistoryWithLiveRetiring(
  history: ChatEvent[],
  current: ChatEvent[],
  options: {
    preserveNoSeam?: boolean;
    removedIds?: ReadonlySet<string>;
    cachedEvents?: ReadonlySet<ChatEvent>;
    retireQueuedFromCurrent?: boolean;
    dropStaleQueued?: boolean;
  } = {},
): { events: ChatEvent[]; retired: string[] } {
  const removed = options.removedIds ?? new Set<string>();
  const retiredBefore = current.filter(e => removed.has(e.id) && e.id.startsWith('queued-'));
  const clean = history.filter(e => !removed.has(e.id));
  const onScreen = new Set(current.map(e => e.id));
  const fresh = new Set(clean.filter(e => !onScreen.has(e.id)).map(e => e.id));
  current = current.filter(e => !removed.has(e.id));
  let merged: ChatEvent[];
  let gone: (e: ChatEvent) => boolean = () => false;
  if (!hasSeam(clean, current)) {
    const live = options.preserveNoSeam
      ? current
      : options.cachedEvents
        ? current.filter((e) => !options.cachedEvents!.has(e))
        : [];
    merged = [...clean, ...live];
  } else {
    const historyIds = new Set(clean.map(e => e.id));
    const stale = options.dropStaleQueued ? options.cachedEvents : undefined;
    gone = (e: ChatEvent) => !!stale?.has(e) && e.id.startsWith('queued-') && !historyIds.has(e.id);
    const positions = new Map(current.map((e, i) => [e.id, i]));
    const first = current.findIndex(e => historyIds.has(e.id));
    // A fila também chega por SSE; um eco novo não é parte do histórico anterior à cauda.
    merged = current.slice(0, Math.max(first, 0))
      .filter(e => !e.id.startsWith('queued-') || options.cachedEvents?.has(e));
    const precedingIds = new Set(merged.map(e => e.id));
    let cursor = 0;
    for (const event of clean) {
      const position = positions.get(event.id);
      if (position !== undefined) {
        while (cursor < position) {
          const index = cursor++;
          const preceding = current[index];
          // Antes da costura a cauda do servidor não cobre: a bolha dali fica.
          if (index > first && gone(preceding)) continue;
          if (!historyIds.has(preceding.id) && !precedingIds.has(preceding.id)) merged.push(preceding);
        }
        cursor = Math.max(cursor, position + 1);
      }
      const changed = position !== undefined && stale?.has(current[position]) && event.id.startsWith('queued-')
        && !sameEvent(event, current[position]);
      merged.push(position === undefined || changed ? event : current[position]);
    }
    merged.push(...current.slice(cursor).filter(e => !historyIds.has(e.id) && !gone(e)));
  }
  const events = merged.filter(e => !removed.has(e.id));
  // Filas que vieram no próprio REST podem ser posteriores às mensagens reais dele.
  // A que sumiu da cauda não é aposentada: se ainda estiver na fila, o reenvio do SSE a traz de volta. Ela segue
  // como dona possível da mensagem real de mesmo texto, para não aposentar a outra no lugar dela.
  // Só as que saíram da tela; o estado de entrega delas é de antes do fundo, então ficam como donas possíveis.
  const shownAfter = new Set(events);
  const dropped = current.filter((e) => gone(e) && !shownAfter.has(e));
  return retireQueuedCoveredBy(events, fresh, retiredBefore, options.retireQueuedFromCurrent ? onScreen : undefined, dropped);
}
