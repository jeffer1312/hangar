import { getHistory, getHistoryPage, parsePeerMessage, UNANCHORED_ID } from '@hangar/core';
import type { ChatEvent, Server } from '@hangar/core';

const FEED_SIZE = 40;
const TAIL = 40;
// O servidor não limita a página: uma só vai até o começo, e cada pedido a mais releria o transcript do fim.
const WHOLE = 1_000_000;

export interface PeerMsg {
  from: string;
  to: string;
  text: string;
  ts: number;
}

export interface PairHistory {
  ok: boolean;
  h: ChatEvent[];
}

export interface PairFeed {
  feed: PeerMsg[];
  failed: string[];
}

function peerMessage(event: ChatEvent, owner: string, members: Set<string>) {
  if (event.kind !== 'user_msg' || !event.text) return null;
  const peer = parsePeerMessage(event.text);
  return peer && peer.from !== owner && members.has(peer.from) ? peer : null;
}

/** O histórico de um membro até onde `montarFeed` precisa: a cauda e, faltando recado, o resto com as ferramentas resumidas. */
export async function readPairHistory(owner: string, all: string[], signal: AbortSignal, server: Server): Promise<ChatEvent[]> {
  const members = new Set(all);
  const ours = (events: ChatEvent[]) => events.filter((event) => peerMessage(event, owner, members));

  const tail = await getHistory(owner, TAIL, signal, 45_000, server);
  const kept = ours(tail);
  // Recado sem hora vai para o começo da lista: só os com hora provam que nada mais antigo entraria nela.
  if (tail.length < TAIL || kept.filter((event) => event.ts).length >= FEED_SIZE) return kept;
  const cursor = tail.find((event) => !UNANCHORED_ID.test(event.id))?.id;
  const page = cursor ? await getHistoryPage(owner, cursor, WHOLE, signal, server) : null;
  if (page === null || page === 'cursor-missing') return getHistory(owner, undefined, signal, 45_000, server);
  // O que ficou antes do cursor volta na página, e do id repetido o histórico inteiro mostra o mais antigo.
  const older = ours(page);
  const ids = new Set(older.map((event) => event.id));
  return [...older, ...kept.filter((event) => !ids.has(event.id))];
}

export function montarFeed(all: string[], historicos: PairHistory[]): PairFeed {
  const members = new Set(all);
  const failed = all.filter((_, index) => !historicos[index]?.ok);
  const feed: PeerMsg[] = [];

  historicos.forEach((history, index) => {
    const owner = all[index];
    if (!owner || !history?.ok) return;

    for (const event of history.h) {
      const peer = peerMessage(event, owner, members);
      if (peer) feed.push({ from: peer.from, to: owner, text: peer.text, ts: event.ts ?? 0 });
    }
  });

  feed.sort((a, b) => a.ts - b.ts);
  return { feed: feed.slice(-FEED_SIZE), failed };
}
