// Costura entre o que JA esta na tela e um historico recem-lido do backend. O Chat carrega em dois
// tempos (cauda primeiro, historico completo em segundo plano), entao duas listas ordenadas viram
// uma — e isso acontece com o SSE entregando eventos no meio do voo. Regra comum as duas funcoes:
// evento que ja esta na tela NUNCA e trocado nem movido; so entra o que falta, do lado certo.
// Consequencia direta: nada que o Chat removeu a mao (a bolha "queued-" aposentada pelo user_msg
// real) volta, porque so acrescentamos ids ausentes — nunca reconstruimos a lista a partir do que
// veio do backend.
import type { ChatEvent } from './types';
import { donoDaLinha } from './covers';
import { directChat } from './sessionOptions';

/** Bolha da fila durável que ainda espera a vez: é a que vai atenuada e conta no chip "na fila". */
export function waitsInQueue(e: ChatEvent, provider?: string | null, headless = false): boolean {
  // Codex, OpenCode e Claude sem terminal: a fila é do processo, entregue não conta mais como espera.
  const filaDoProcesso = provider === 'codex' || directChat(provider, headless);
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

/** Os eventos cortados (`lite`) trocados pelo inteiro de mesmo id, quando `whole` o tem. Sem troca, volta a mesma lista. */
export function fillCut(events: ChatEvent[], whole: readonly ChatEvent[]): ChatEvent[] {
  if (!whole.length || !events.some((e) => e.lite)) return events;
  const byId = new Map(whole.filter((e) => !e.lite).map((e) => [e.id, e]));
  let filled = false;
  const out = events.map((e) => {
    const found = e.lite ? byId.get(e.id) : undefined;
    if (found) filled = true;
    return found ?? e;
  });
  return filled ? out : events;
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

/** Ids que não marcam posição no transcript: a fila e a nota local não são dele, e os outros ele repete em linhas
 *  novas (`is_dedup_id` no servidor). */
export const UNANCHORED_ID = /^(queued-|local-|held:|delivery:|repl-eval:)/;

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
    // Bolha que saiu da tela com o mesmo texto deixa a dona incerta: nenhuma da cauda sai por adivinhação. A
    // confirmação do servidor (`queued_confirmed`) tira depois a que de fato virou esta mensagem.
    const own = donoDaLinha(real.text, unsure.map((e) => e.text!));
    if (own >= 0) { unsure = unsure.filter((_, i) => i !== own); continue; }
    const dono = donoDaLinha(real.text, filas.map((f) => f.text));
    if (dono >= 0) retire(filas[dono].i);
  }
  return { events: out, retired };
}

/** Junta a cauda REST com eventos que o SSE já colocou na tela durante a mesma carga, devolvendo também as
 *  bolhas da fila aposentadas: quem chama as soma ao que já retirou, para a reconexão do SSE não devolvê-las. `dropStaleQueued`: na costura, a bolha
 *  da fila de `cachedEvents` que o servidor não devolve mais sai (a fila mudou com a tela fora do ar), e o
 *  evento dali que ele devolve diferente vem com os campos dele. */
export function mergeHistoryWithLiveRetiring(
  history: ChatEvent[],
  current: ChatEvent[],
  options: {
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
    const live = options.cachedEvents ? current.filter((e) => !options.cachedEvents!.has(e)) : [];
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
      const shown = position === undefined ? undefined : current[position];
      // O inteiro toma o lugar do cortado, e o cortado nunca o do inteiro.
      const changed = shown && (!shown.lite === !event.lite ? stale?.has(shown) && !sameEvent(event, shown) : !event.lite);
      merged.push(!shown || changed ? event : shown);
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
