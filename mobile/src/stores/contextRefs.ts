import { create } from 'zustand';
import { citedRefs, clampContextRefComment, type ContextRef, type ModelRef } from '@hangar/core';
import { prefs } from './prefs';

// Citações esperando envio, por conversa (`<servidor>::<sessão>`). Só em memória, como na PWA: o
// toque em "Citar" da resposta põe aqui, a bandeja do Composer lê e o envio tira o que foi.
// Cada item ganha um `draftId` ao entrar: editar o comentário troca o objeto, e o envio tira da
// bandeja pelo id, não pelo objeto que levou.
// `serverId`: só na conversa nova, a máquina onde a menção foi escolhida.
type FromServer = { serverId?: string };
export type DraftContextRef = ContextRef & FromServer & { draftId: string };

interface ContextRefsState {
  drafts: Record<string, DraftContextRef[]>;
}

export const useContextRefs = create<ContextRefsState>(() => ({ drafts: {} }));

const EMPTY: DraftContextRef[] = [];
let nextId = 0;

export function contextRefsKey(serverId: string | undefined, name: string | undefined): string {
  return `${serverId ?? ''}::${name ?? ''}`;
}

// A bandeja da conversa nova acompanha o texto do campo dela (`useDictatedField`): uma por tela aberta, e a última mexida
// vai ao disco e abre na próxima.
const NEW_CHAT_KEY = 'create.refs.v1';

function storedMentions(): DraftContextRef[] {
  try {
    const refs = JSON.parse(prefs.getString(NEW_CHAT_KEY) ?? '[]') as unknown;
    return Array.isArray(refs) ? refs as DraftContextRef[] : [];
  } catch { return []; }
}
let carried: readonly DraftContextRef[] | null = null;
let written: readonly DraftContextRef[] | null = null;

export function saveNewChatTray(key: string) {
  const refs = contextRefsSnapshot(key);
  carried = refs;
  if (refs === written) return;
  try {
    if (refs.length) prefs.set(NEW_CHAT_KEY, JSON.stringify(refs));
    else prefs.remove(NEW_CHAT_KEY);
    written = refs;
  } catch { /* sem disco, a bandeja vale até o app fechar; o próximo texto tenta de novo */ }
}

/** Abre a bandeja da tela com as menções que o texto levado para ela tinha; devolve como fechá-la. */
export function openNewChatTray(key: string): () => void {
  carried ??= storedMentions();
  // Identidade nova: as do disco são de outra execução e repetiriam as desta.
  const refs = carried.map((ref) => ({ ...ref, draftId: `cref-${++nextId}` }));
  if (refs.length) useContextRefs.setState((s) => ({ drafts: { ...s.drafts, [key]: refs } }));
  return () => useContextRefs.setState((s) => {
    const drafts = { ...s.drafts };
    delete drafts[key];
    return { drafts };
  });
}

/** Como o app reaberto: só o que foi ao disco. */
export function _forgetCarriedMentionsForTests() { carried = null; written = null; }

export function useContextRefsFor(key: string): DraftContextRef[] {
  return useContextRefs((s) => s.drafts[key] ?? EMPTY);
}

/** A bandeja agora, fora de um componente (o envio automático do ditado lê na hora de enviar). */
export function contextRefsSnapshot(key: string): DraftContextRef[] {
  return useContextRefs.getState().drafts[key] ?? EMPTY;
}

function set(key: string, next: (refs: DraftContextRef[]) => DraftContextRef[]) {
  useContextRefs.setState((s) => {
    const refs = next(s.drafts[key] ?? EMPTY);
    const drafts = { ...s.drafts };
    if (refs.length) drafts[key] = refs;
    else delete drafts[key];
    return { drafts };
  });
}

export function addContextRef(key: string, ref: ContextRef) {
  set(key, (refs) => [...refs, { ...ref, draftId: `cref-${++nextId}` }]);
}

/** Põe ou atualiza uma menção de sessão na bandeja (deduplicada pelo `target`). */
export function addSessionContextRef(key: string, ref: Extract<ContextRef, { kind: 'session' }> & FromServer) {
  set(key, (refs) => {
    const idx = refs.findIndex((r) => r.kind === 'session' && r.target === ref.target);
    if (idx >= 0) return refs.map((r, i) => (i === idx ? { ...ref, draftId: r.draftId } : r));
    return [...refs, { ...ref, draftId: `cref-${++nextId}` }];
  });
}

/** Põe ou atualiza um modelo na bandeja (deduplicado pelo nome que ele tem no texto). */
export function addModelContextRef(key: string, ref: ModelRef & FromServer) {
  set(key, (refs) => {
    const held = refs.find((r) => r.kind === 'model' && r.token === ref.token);
    if (held) return refs.map((r) => (r === held ? { ...ref, draftId: r.draftId } : r));
    return [...refs, { ...ref, draftId: `cref-${++nextId}` }];
  });
}

/** As menções da primeira mensagem na bandeja de quem está com o texto dela; o modelo já trocado lá fica. */
export function holdMentionRefs(key: string, refs: readonly (ContextRef & FromServer)[]) {
  for (const ref of refs) {
    if (ref.kind === 'session') addSessionContextRef(key, ref);
    else if (ref.kind === 'model' && !contextRefsSnapshot(key).some((r) => r.kind === 'model' && r.token === ref.token)) addModelContextRef(key, ref);
  }
}

/**
 * As menções vistas de `serverId`, onde a conversa nasce: a sessão de lá fica só com o nome, e o modelo escolhido noutra
 * máquina perde a conta, que só existe lá. Para a máquina de outra pessoa (`guest`) não vai menção às próprias.
 */
export function refsSeenFrom(refs: readonly DraftContextRef[], serverId: string, guest: boolean): DraftContextRef[] {
  return refs.flatMap((ref) => {
    if (ref.serverId === undefined) return [ref];
    if (ref.serverId === serverId) return [ref.kind === 'session' ? { ...ref, target: ref.name } : ref];
    if (guest) return [];
    if (ref.kind === 'model') return [{ ...ref, account: '', accountLabel: '' }];
    // Sem o identificador da máquina, o nome sozinho apontaria para outra sessão.
    return ref.kind === 'session' && !ref.machine ? [] : [ref];
  });
}

/** Mantém na bandeja só as menções de sessão e os modelos cujo token completo continua reconhecido no texto digitado. */
export function reconcileSessionContextRefs(key: string, text: string) {
  const current = useContextRefs.getState().drafts[key];
  if (!current) return;
  const next = citedRefs(current, text);
  if (next.length !== current.length) set(key, () => next);
}

export function removeContextRef(key: string, draftId: string) {
  set(key, (refs) => refs.filter((r) => r.draftId !== draftId));
}

// Guarda o que a pessoa digitou, sem aparar (aparar a cada tecla comeria o espaço entre palavras no
// campo controlado): quem apara é a montagem do bloco.
// Pelo `draftId`, não pela posição: a posição muda quando outra citação sai da bandeja.
export function setContextRefComment(key: string, draftId: string, comment: string) {
  set(key, (refs) => refs.map((r) => (r.draftId === draftId ? { ...r, comment: clampContextRefComment(comment) } : r)));
}

/** Tira só as enviadas: o que entrou na bandeja durante o envio fica. */
export function removeSentContextRefs(key: string, sent: readonly DraftContextRef[]) {
  const ids = new Set(sent.map((r) => r.draftId));
  set(key, (refs) => refs.filter((r) => !ids.has(r.draftId)));
}
