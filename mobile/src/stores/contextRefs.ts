import { create } from 'zustand';
import { clampContextRefComment, modelRefSpans, reconcileSessionMentions, type ContextRef, type ModelRef } from '@hangar/core';

// Citações esperando envio, por conversa (`<servidor>::<sessão>`). Só em memória, como na PWA: o
// toque em "Citar" da resposta põe aqui, a bandeja do Composer lê e o envio tira o que foi.
// Cada item ganha um `draftId` ao entrar: editar o comentário troca o objeto, e o envio tira da
// bandeja pelo id, não pelo objeto que levou.
export type DraftContextRef = ContextRef & { draftId: string };

interface ContextRefsState {
  drafts: Record<string, DraftContextRef[]>;
}

export const useContextRefs = create<ContextRefsState>(() => ({ drafts: {} }));

const EMPTY: DraftContextRef[] = [];
let nextId = 0;

export function contextRefsKey(serverId: string | undefined, name: string | undefined): string {
  return `${serverId ?? ''}::${name ?? ''}`;
}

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
export function addSessionContextRef(key: string, ref: Extract<ContextRef, { kind: 'session' }>) {
  set(key, (refs) => {
    const idx = refs.findIndex((r) => r.kind === 'session' && r.target === ref.target);
    if (idx >= 0) return refs.map((r, i) => (i === idx ? { ...ref, draftId: r.draftId } : r));
    return [...refs, { ...ref, draftId: `cref-${++nextId}` }];
  });
}

/** Põe ou atualiza um modelo na bandeja (deduplicado pelo nome que ele tem no texto). */
export function addModelContextRef(key: string, ref: ModelRef) {
  set(key, (refs) => {
    const held = refs.find((r) => r.kind === 'model' && r.token === ref.token);
    if (held) return refs.map((r) => (r === held ? { ...ref, draftId: r.draftId } : r));
    return [...refs, { ...ref, draftId: `cref-${++nextId}` }];
  });
}

/** Mantém na bandeja só as menções de sessão e os modelos cujo token completo continua reconhecido no texto digitado. */
export function reconcileSessionContextRefs(key: string, text: string) {
  const current = useContextRefs.getState().drafts[key];
  if (!current?.some((r) => (r.kind === 'session' || r.kind === 'model') && r.token)) return;
  const sessionMentions = current
    .filter((r): r is Extract<DraftContextRef, { kind: 'session' }> => r.kind === 'session' && Boolean(r.token))
    .map((r) => ({ token: r.token, target: r.target, name: r.name, machine: r.machine || null, machine_label: r.machineLabel || null }));
  const presentTargets = new Set(reconcileSessionMentions(text, sessionMentions).map((m) => m.target));
  const presentModels = new Set<DraftContextRef>(modelRefSpans(text, current).map((s) => s.ref));
  const next = current.filter((r) => (r.kind === 'model' ? !r.token || presentModels.has(r) : r.kind !== 'session' || !r.token || presentTargets.has(r.target)));
  if (next.length !== current.length) set(key, () => next);
}

export function removeContextRef(key: string, index: number) {
  set(key, (refs) => refs.filter((_, i) => i !== index));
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
