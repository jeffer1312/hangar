import { isMissingRoute, putHideChildren, type HideChildrenChoice, type Server } from '@hangar/core';
import { useAparencia } from '../../stores/aparencia';
import { ownServers, useServers } from '../../stores/servers';

// Um envio por vez: enquanto ele não volta, o que chega dos servidores fica anotado, sem desfazer a troca na tela.

/** `seen`: o maior carimbo conhecido, sem o que esta própria tela gravou antes, que pode vir de um relógio adiantado. */
interface Change { enabled: boolean; at: number; seen: number }

/** O que vale nos servidores; antes de algum responder, o que a tela mostrava antes da primeira troca. */
let confirmed: boolean | null = null;
let stamp = 0;
/** Troca feita aqui que nenhum servidor guardou ainda. */
let wanted: Change | null = null;
let sending: Promise<void> | null = null;
/** Máquinas que mandaram o evento: a que não manda é antiga e não tem a rota. */
const routes = new Set<string>();

const hidden = () => useAparencia.getState().hideChildSessions;

function settle(): void {
  if (confirmed !== null && hidden() !== confirmed) useAparencia.getState().setHideChildSessions(confirmed);
}

/** Cada máquina manda a que tem, e a que esteve desligada manda uma velha: só a mais nova vale. */
function accept(choice: HideChildrenChoice): void {
  if (choice.stamp > stamp) ({ stamp, enabled: confirmed } = choice);
}

function pick(preferred: string | undefined, failed: Set<string>): Server | undefined {
  const able = ownServers(useServers.getState().servers).filter((s) => routes.has(s.id) && !failed.has(s.id));
  return able.find((s) => s.id === preferred) ?? able[0];
}

async function drain(preferred?: string, offerTo?: Server): Promise<void> {
  if (offerTo) {
    try {
      accept(await putHideChildren(offerTo, true, { ifAbsent: true }));
    } catch (err) {
      console.warn('[hideChildren] offer failed', offerTo.id, err);
    }
  }
  const failed = new Set<string>();
  while (wanted) {
    const change: Change = wanted;
    // A troca ainda não gravada perde para a escolha feita depois dela em outro aparelho.
    if (stamp > Math.max(change.at, change.seen)) {
      wanted = null;
      break;
    }
    const server = pick(preferred, failed);
    // Sem máquina com a rota, a troca vale só neste aparelho e espera a primeira que aparecer.
    if (!server) return;
    try {
      accept(await putHideChildren(server, change.enabled, { known: stamp }));
      if (wanted === change) wanted = null;
      else if (wanted) wanted.seen = stamp;
    } catch (err) {
      if (isMissingRoute(err)) {
        routes.delete(server.id);
        continue;
      }
      // Já há outra troca: ela tenta todas de novo.
      if (wanted !== change) {
        failed.clear();
        continue;
      }
      failed.add(server.id);
      if (pick(preferred, failed)) continue;
      wanted = null;
      settle();
      throw err;
    }
  }
  settle();
}

function send(preferred?: string, offerTo?: Server): Promise<void> {
  sending ??= drain(preferred, offerTo).finally(() => { sending = null; });
  return sending;
}

/** Escolha que veio de `server`. Sem escolha em lugar nenhum, a deste aparelho sobe. `refused`: a troca que esperava uma
 *  máquina não foi gravada, e a chave voltou. */
export function receiveHideChildren(server: Server, choice: HideChildrenChoice, refused?: (err: unknown) => void): void {
  routes.add(server.id);
  accept(choice);
  if (sending) return;
  const offer = stamp === 0 && !wanted && hidden();
  if (offer || wanted) {
    void send(server.id, offer ? server : undefined).catch((err) => {
      console.warn('[hideChildren] save failed', server.id, err);
      refused?.(err);
    });
  } else settle();
}

/** Troca feita nesta tela: uma máquina a guarda (`preferred` antes) e repassa às outras. Recusada, a chave volta ao que era. */
export function chooseHideChildren(enabled: boolean, preferred?: string): Promise<void> {
  confirmed ??= hidden();
  wanted = { enabled, at: Date.now(), seen: stamp };
  useAparencia.getState().setHideChildSessions(enabled);
  return send(preferred);
}

/** Só para testes: volta ao aparelho que nunca recebeu escolha. */
export function _resetHideChildrenForTests(): void {
  confirmed = null;
  stamp = 0;
  wanted = null;
  sending = null;
  routes.clear();
}
