import { create } from 'zustand';
import {
  assistantSettingsBody, formataErro, getAssistant, getAssistantWhatsapp, getZap, getZapAllowed, getZapChats, putAssistantSettings, putAssistantWatched,
  putZapAllowed, unignoreAssistantContact, withWatched, zapView,
  type AssistantSettings, type AssistantSettingsInput, type Server, type WatchedContact, type WhatsappNumber, type WhatsappOverview,
  type ZapAllowed, type ZapDisconnect, type ZapPairingCode, type ZapState,
} from '@hangar/core';
import { serverScope } from './keptState';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

// Configurações › WhatsApp, número de agente: o estado vive fora da tela, pela chave do servidor, como o store de
// plugins. Sair e voltar mostra a ação em curso, o resultado e o erro; trocar de servidor zera.

export type ZapAct = 'install' | 'account' | 'pair' | 'update' | 'pause' | 'resume' | 'disconnect' | 'uninstall' | 'hang_up';

const ERR: Record<string, () => string> = {
  zap_off: m.whatsapp_agent_err_off,
  zap_busy: m.whatsapp_agent_err_busy,
  zap_unreachable: m.whatsapp_agent_err_unreachable,
  zap_no_account: m.whatsapp_agent_err_no_account,
  zap_not_installed: m.whatsapp_agent_err_not_installed,
  zap_assistant_elsewhere: m.whatsapp_agent_err_elsewhere,
  zap_paused: m.whatsapp_agent_err_paused,
  zap_unsupported: m.whatsapp_agent_err_unsupported,
  zap_accept_required: m.whatsapp_agent_err_accept_required,
  zap_owner_only: m.whatsapp_agent_err_owner_only,
  zap_no_call: m.whatsapp_agent_err_no_call,
};

const codeOf = (e: unknown) => {
  const code = (e as { code?: unknown } | null)?.code;
  return typeof code === 'string' ? code : undefined;
};
const statusOf = (e: unknown) => (e as { status?: unknown } | null)?.status;

/** Relê em cadeia: a próxima leitura sai `wait` ms depois de a anterior terminar, tenha dado certo ou não. A leitura
 *  lenta não é atropelada pela seguinte, que o `zapSeq` a faria descartar. Devolve o parar. */
export function chainZapReads(read: () => Promise<unknown>, wait: number): () => void {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const arm = () => {
    timer = setTimeout(() => { void read().finally(() => { if (!stopped) arm(); }); }, wait);
  };
  arm();
  return () => { stopped = true; clearTimeout(timer); };
}

/** A frase do código `zap_*` conhecido; a recusa do próprio zap (`zap_refused`, `zap_disconnect_refused`) chega com a
 *  frase dele no envelope; o resto (rede, prazo) fica com a mensagem do pedido. */
export function zapErrorText(e: unknown): string {
  const code = codeOf(e);
  if (code && ERR[code]) return ERR[code]();
  const envelope = (e as { envelope?: unknown } | null)?.envelope;
  return formataErro(envelope) ?? (e instanceof Error && e.message ? e.message : m.erro_desconhecido());
}

interface ZapStore {
  serverKey: string;
  /** O perfil escolhido no seletor "Número". */
  number: WhatsappNumber;
  zap: ZapState | null;
  zapError: string;
  /** Servidor sem as rotas `/api/zap` (404): a página fica como era, só com o pessoal. */
  zapMissing: boolean;
  overview: WhatsappOverview | null;
  overviewError: string;
  allowed: ZapAllowed | null;
  allowedError: string;
  /** Nomes de contatos e grupos do número de agente vistos nesta visita, por JID: a lista de quem pode falar guarda só o JID. */
  names: Record<string, string>;
  settings: AssistantSettings | null;
  settingsError: string;
  busy: ZapAct | null;
  actionError: string;
  /** Desconectou sem a confirmação do WhatsApp: a faixa fica até a próxima ação. */
  unconfirmed: boolean;
  /** Falha de gravação de lista ou opção; fica até a próxima gravação. */
  saveError: string;
  accepted: boolean;
  ownerDraft: string;
  pairPhone: string;
  pairMode: 'qr' | 'code';
  /** O código que a última pedida devolveu, antes de o estado relido trazê-lo. */
  pairCode: ZapPairingCode | null;
  reset: (s: Server) => void;
  select: (s: Server, number: WhatsappNumber) => void;
  load: (s: Server) => Promise<void>;
  loadZap: (s: Server) => Promise<void>;
  pollZap: (s: Server) => Promise<void>;
  act: <T>(s: Server, kind: ZapAct, run: (s: Server) => Promise<T>) => Promise<T | null>;
  saveAllowed: (s: Server, next: ZapAllowed) => Promise<void>;
  saveWatched: (s: Server, number: WhatsappNumber, mine: WatchedContact[]) => Promise<void>;
  unignore: (s: Server, jid: string) => Promise<void>;
  saveSettings: (s: Server, patch: AssistantSettingsInput) => Promise<void>;
  rememberNames: (found: readonly { jid: string; name: string }[]) => void;
  patch: (fields: Partial<Pick<ZapStore, 'accepted' | 'ownerDraft' | 'pairPhone' | 'pairMode' | 'pairCode' | 'actionError'>>) => void;
}

const blank = (s: Server) => ({
  serverKey: serverScope(s), number: 'personal' as WhatsappNumber, zap: null, zapError: '', zapMissing: false, overview: null,
  overviewError: '', allowed: null, allowedError: '', names: {} as Record<string, string>, settings: null, settingsError: '', busy: null, actionError: '', unconfirmed: false, saveError: '',
  accepted: false, ownerDraft: '', pairPhone: '', pairMode: 'qr' as const, pairCode: null,
});

export const useZapStore = create<ZapStore>((set, get) => {
  const same = (s: Server) => get().serverKey === serverScope(s);
  // Só a leitura mais nova pinta: o poll, a volta do app e a releitura do fim da ação se sobrepõem.
  let zapSeq = 0;
  let allowedSeq = 0;
  // Releituras de fundo seguidas que falharam com o zap na tela: uma é soluço; repetidas, a falha aparece.
  let pollMisses = 0;
  const POLL_MISSES = 3;
  // Gravações em fila: a resposta de uma não desfaz a que veio depois.
  let queue: Promise<unknown> = Promise.resolve();
  const enqueue = (run: () => Promise<void>) => {
    const next = queue.then(run, run);
    queue = next;
    return next;
  };
  const saveFailed = (e: unknown) => {
    haptic.error();
    set({ saveError: m.assistant_page_save_failed({ error: zapErrorText(e) }) });
  };

  const loadAllowed = async (s: Server) => {
    const n = ++allowedSeq;
    try {
      const allowed = await getZapAllowed(s);
      if (same(s) && n === allowedSeq) set({ allowed, allowedError: '' });
    } catch (e) {
      // Pausado ou fora do ar, a lista não se lê: fica a última que a tela tem.
      if (same(s) && n === allowedSeq) set({ allowedError: zapErrorText(e) });
    }
  };

  // Só o nome nos chips: sem a lista, o chip mostra o número, e a folha de escolher mostra a falha ao abrir.
  const loadNames = (s: Server) => {
    void getZapChats(s).then((r) => { if (same(s)) get().rememberNames(r.chats); }, () => undefined);
  };

  // Com o número conectado e sem a lista, `follow` (a pessoa, a volta do app) busca os nomes e a lista; `poll` (a releitura
  // de fundo) só na passagem para conectado e sem insistir na lista que falhou; `load` deixa os dois para o `load`. A
  // falha do `poll` com o zap na tela não vira aviso: o pedido já a registrou no diário.
  const fetchZap = async (s: Server, read: 'follow' | 'poll' | 'load') => {
    const n = ++zapSeq;
    try {
      const zap = await getZap(s);
      if (!same(s) || n !== zapSeq) return;
      const before = get().zap;
      // O /status calado com a ligação no ar é soluço, não zap parado: a releitura mantém a faixa e segue.
      if (read === 'poll' && before && zap.reachable === false && zap.call && ++pollMisses < POLL_MISSES) return;
      pollMisses = 0;
      const wasConnected = !!before && zapView(before) === 'connected';
      set({ zap, zapError: '', zapMissing: false });
      const view = zapView(zap);
      const wantsList = read === 'follow' || (read === 'poll' && !wasConnected && !get().allowedError);
      if (view === 'connected' && !get().allowed && wantsList) { loadNames(s); void loadAllowed(s); }
      if (view === 'connected') set({ unconfirmed: false });
    } catch (e) {
      if (!same(s) || n !== zapSeq) return;
      const shown = get().zap;
      if (read === 'poll' && shown && ++pollMisses < POLL_MISSES) return;
      pollMisses = 0;
      // A faixa da ligação não fica com o relógio andando sem servidor; a releitura segue e a tira do aviso quando ele volta.
      if (read === 'poll' && shown) { set({ zap: shown.call ? { ...shown, call: null } : shown, zapError: zapErrorText(e) }); return; }
      if (statusOf(e) === 404 && !codeOf(e)) set({ zapMissing: true, zapError: '' });
      else set({ zapError: zapErrorText(e), zapMissing: false });
    }
  };

  const loadZap = (s: Server) => fetchZap(s, 'follow');
  // A releitura de fundo não insiste na lista de permitidos que falhou: quem tenta de novo é a pessoa.
  const pollZap = (s: Server) => fetchZap(s, 'poll');

  return {
    ...blank({ id: '', label: '', baseUrl: '', token: '' } as Server),
    serverKey: '',
    reset: (s) => { if (!same(s)) { pollMisses = 0; set(blank(s)); } },
    select: (s, number) => {
      if (!same(s)) { pollMisses = 0; set(blank(s)); }
      set({ number });
    },
    loadZap,
    pollZap,
    load: async (s) => {
      get().reset(s);
      const overview = getAssistantWhatsapp(s).then((o) => { if (same(s)) set({ overview: o, overviewError: '' }); }, (e: unknown) => {
        // Servidor anterior à rota (404 sem código): a página fica sem o cartão dos vigiados, sem erro.
        if (same(s) && !(statusOf(e) === 404 && !codeOf(e))) set({ overviewError: zapErrorText(e) });
      });
      const settings = getAssistant(s).then((st) => { if (same(s)) set({ settings: st.settings, settingsError: '' }); }, (e: unknown) => {
        if (same(s)) set({ settingsError: zapErrorText(e) });
      });
      await Promise.all([fetchZap(s, 'load'), overview, settings]);
      const view = get().zap ? zapView(get().zap as ZapState) : null;
      if (view === 'connected') {
        loadNames(s);
        await loadAllowed(s);
      }
    },
    act: async (s, kind, run) => {
      if (get().busy) return null;
      // O QR pedido depois da saída não confirmada mantém o aviso: ele só sai quando a conta conecta.
      set({ busy: kind, actionError: '', ...(kind === 'disconnect' || kind === 'pair' ? {} : { unconfirmed: false }) });
      try {
        const result = await run(s);
        if (!same(s)) return null;
        if (kind === 'disconnect') {
          const r = result as unknown as ZapDisconnect;
          set({ unconfirmed: r.confirmed === false, pairMode: 'qr', pairCode: null });
        }
        if (kind === 'pair') {
          const code = result as unknown as ZapPairingCode | null;
          set({ pairCode: code?.code ? code : null });
        }
        if (kind === 'pause' || kind === 'resume' || kind === 'disconnect' || kind === 'uninstall') haptic.success();
        return result;
      } catch (e) {
        if (!same(s)) return null;
        // Outra tarefa já em curso: a tela passa a acompanhar essa.
        if ((kind === 'install' || kind === 'account' || kind === 'update') && codeOf(e) === 'zap_busy') return null;
        haptic.error();
        set({ actionError: zapErrorText(e) });
        return null;
      } finally {
        if (same(s)) set({ busy: null });
        // A ação pode ter chegado antes da queda: a releitura mostra o estado real.
        if (same(s)) void loadZap(s);
      }
    },
    saveAllowed: (s, next) => enqueue(async () => {
      const before = get().allowed;
      set({ allowed: next, saveError: '' });
      try {
        const saved = await putZapAllowed(s, next);
        if (same(s) && get().allowed === next) set({ allowed: saved });
      } catch (e) {
        if (!same(s)) return;
        if (get().allowed === next) set({ allowed: before });
        saveFailed(e);
      }
    }),
    saveWatched: (s, number, mine) => enqueue(async () => {
      const before = get().overview;
      if (!before) return;
      const shown = { ...before, watched_contacts: withWatched(before.watched_contacts, number, mine) };
      set({ overview: shown, saveError: '' });
      try {
        const saved = await putAssistantWatched(s, number, mine);
        if (same(s) && get().overview === shown) set({ overview: saved });
      } catch (e) {
        if (!same(s)) return;
        if (get().overview === shown) set({ overview: before });
        saveFailed(e);
      }
    }),
    unignore: (s, jid) => enqueue(async () => {
      set({ saveError: '' });
      try {
        const saved = await unignoreAssistantContact(s, jid);
        if (same(s)) set({ overview: saved });
      } catch (e) {
        if (same(s)) saveFailed(e);
      }
    }),
    saveSettings: (s, patch) => enqueue(async () => {
      const before = get().settings;
      if (!before) return;
      const shown = { ...before, ...patch };
      set({ settings: shown, saveError: '' });
      try {
        // A máquina anterior à gravação por campo substitui tudo: o corpo leva o que ela tem.
        const saved = await putAssistantSettings(s, assistantSettingsBody(before, patch));
        const fields = Object.fromEntries(Object.keys(patch).map((k) => [k, saved[k as keyof AssistantSettings]]));
        if (same(s) && get().settings === shown) set({ settings: { ...shown, ...fields } });
      } catch (e) {
        if (!same(s)) return;
        if (get().settings === shown) set({ settings: before });
        saveFailed(e);
      }
    }),
    rememberNames: (found) => {
      const named = found.filter((c) => c.name.trim()).map((c) => [c.jid, c.name.trim()] as const);
      if (named.length) set({ names: { ...get().names, ...Object.fromEntries(named) } });
    },
    patch: (fields) => set(fields),
  };
});
