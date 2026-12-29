import { getHistory, getHistoryPage, parsePeerMessage, UNANCHORED_ID } from '@hangar/core';
import type { ChatEvent, Server } from '@hangar/core';

const FEED_SIZE = 40;
const TAIL = 40;
// Zero é página sem limite: o servidor lê o transcript uma vez só.
const NO_LIMIT = 0;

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

/** O histórico de um membro para `montarFeed`: a cauda, que dá o cursor, e o resto com as ferramentas resumidas. Vai até o começo
 *  porque recado sem hora abre a lista: parar nele deixaria de fora um mais antigo com hora. */
export async function readPairHistory(owner: string, all: string[], signal: AbortSignal, server: Server): Promise<ChatEvent[]> {
  const members = new Set(all);
  const ours = (events: ChatEvent[]) => events.filter((event) => peerMessage(event, owner, members));

  const tail = await getHistory(owner, TAIL, signal, 45_000, server);
  if (tail.length < TAIL) return ours(tail);
  const cursor = tail.find((event) => !UNANCHORED_ID.test(event.id))?.id;
  const page = cursor ? await getHistoryPage(owner, cursor, NO_LIMIT, signal, server) : null;
  if (page === null || page === 'cursor-missing') return getHistory(owner, undefined, signal, 45_000, server);
  // O que ficou antes do cursor volta na página, e do id repetido o histórico inteiro mostra o mais antigo.
  const older = ours(page);
  const ids = new Set(older.map((event) => event.id));
  return [...older, ...ours(tail).filter((event) => !ids.has(event.id))];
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
