import { registrarDiag } from '@hangar/core';
import { prefs } from '../../stores/prefs';
import * as m from '@hangar/core/src/paraglide/messages';

// App Store 5.1.1(i) e 5.1.2(i): antes do primeiro conteúdo que sai do aparelho para a IA, a pessoa
// lê para onde ele vai e aceita. O aceite vale para o aparelho e não volta a perguntar.
const KEY = 'ai.consent.v1';

export type AiConsentRequest = { readonly id: number };

let accepted = false;
let current: (AiConsentRequest & { promise: Promise<boolean>; resolve: (ok: boolean) => void }) | null = null;
let nextId = 0;
const listeners = new Set<() => void>();
const publish = () => listeners.forEach((listener) => listener());

export function hasAiConsent(): boolean {
  if (accepted) return true;
  try { accepted = prefs.getBoolean(KEY) === true; } catch { /* ilegível: pergunta de novo */ }
  return accepted;
}

/** Portão único de todo envio de conteúdo à sessão: `true` segue, `false` cancela sem mexer no que foi digitado.
 *  Pedidos ao mesmo tempo dividem a mesma folha. */
export function ensureAiConsent(): Promise<boolean> {
  if (hasAiConsent()) return Promise.resolve(true);
  if (current) return current.promise;
  let resolve!: (ok: boolean) => void;
  const promise = new Promise<boolean>((done) => { resolve = done; });
  current = { id: ++nextId, promise, resolve };
  publish();
  return promise;
}

/** Resposta da folha; a de um pedido que já foi respondido é ignorada. */
export function answerAiConsent(request: AiConsentRequest, ok: boolean): void {
  if (!current || current.id !== request.id) return;
  const { resolve } = current;
  current = null;
  if (ok) {
    accepted = true;
    // Sem gravar, o aceite vale só até o app fechar: o envio segue e a folha volta na próxima abertura.
    try { prefs.set(KEY, true); } catch (e) {
      registrarDiag({ evento: 'ai_consent.save_failed', nivel: 'aviso', codigo: 'ai_consent_save_failed', detalhe: e instanceof Error ? e.message : String(e) });
    }
  }
  publish();
  resolve(ok);
}

/** Para quem relata a falha por exceção: recusado, nada foi enviado e a mensagem diz por quê. */
export async function requireAiConsent(): Promise<void> {
  if (!(await ensureAiConsent())) throw new Error(m.ai_consent_declined());
}

export const currentAiConsentRequest = (): AiConsentRequest | null => current;

export function subscribeAiConsent(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function _resetAiConsentForTests(): void {
  accepted = false;
  current = null;
  listeners.clear();
}
