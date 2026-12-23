import { isMissingRoute, putHideChildren, type HideChildrenChoice, type Server } from '@hangar/core';
import { useAparencia } from '../../stores/aparencia';

// Um envio por vez: enquanto ele não volta, o que chega dos servidores fica anotado, sem desfazer a troca na tela.

/** O que vale nos servidores; antes de algum responder, o que a tela mostrava antes da primeira troca. */
let confirmed: boolean | null = null;
let stamp = 0;
/** Troca feita aqui que nenhum servidor guardou ainda. */
let wanted: boolean | null = null;
let sending: Promise<void> | null = null;
/** Máquinas que mandaram o evento: a que não manda é antiga e não tem a rota. */
const routes = new Map<string, Server>();

const hidden = () => useAparencia.getState().hideChildSessions;

function settle(): void {
  if (confirmed !== null && hidden() !== confirmed) useAparencia.getState().setHideChildSessions(confirmed);
}

/** Cada máquina manda a que tem, e a que esteve desligada manda uma velha: só a mais nova vale. */
function accept(choice: HideChildrenChoice): void {
  if (choice.stamp > stamp) ({ stamp, enabled: confirmed } = choice);
}

async function drain(preferred?: string, offerTo?: Server): Promise<void> {
  if (offerTo) {
    try {
      accept(await putHideChildren(offerTo, true, { ifAbsent: true }));
    } catch (err) {
      console.warn('[hideChildren] offer failed', offerTo.id, err);
    }
  }
  while (wanted !== null) {
    const server = (preferred && routes.get(preferred)) || routes.values().next().value;
    // Sem máquina com a rota, a troca vale só neste aparelho e espera a primeira que aparecer.
    if (!server) return;
    const enabled: boolean = wanted;
    try {
      accept(await putHideChildren(server, enabled, { known: stamp }));
      if (wanted === enabled) wanted = null;
    } catch (err) {
      if (isMissingRoute(err)) routes.delete(server.id);
      else if (wanted === enabled) {
        wanted = null;
        settle();
        throw err;
      }
    }
  }
  settle();
}

function send(preferred?: string, offerTo?: Server): Promise<void> {
  sending ??= drain(preferred, offerTo).finally(() => { sending = null; });
  return sending;
}

/** Escolha que veio de `server`. Sem escolha em lugar nenhum, a deste aparelho sobe. */
export function receiveHideChildren(server: Server, choice: HideChildrenChoice): void {
  routes.set(server.id, server);
  if (choice.configured) accept(choice);
  if (sending) return;
  const offer = !choice.configured && stamp === 0 && wanted === null && hidden();
  if (offer || wanted !== null) {
    void send(server.id, offer ? server : undefined).catch((err) => console.warn('[hideChildren] save failed', server.id, err));
  } else settle();
}

/** Troca feita nesta tela: uma máquina a guarda (`preferred` antes) e repassa às outras. Recusada, a chave volta ao que era. */
export function chooseHideChildren(enabled: boolean, preferred?: string): Promise<void> {
  confirmed ??= hidden();
  wanted = enabled;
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
