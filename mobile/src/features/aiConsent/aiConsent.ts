import { registrarDiag } from '@hangar/core';
import { prefs } from '../../stores/prefs';
import { isDemoUrl } from '../../net/demo';
import * as m from '@hangar/core/src/paraglide/messages';

// App Store 5.1.1(i) e 5.1.2(i): antes do primeiro conteúdo que sai do aparelho para a IA, a pessoa
// lê para onde ele vai e aceita. O aceite vale para o aparelho e não volta a perguntar.
const KEY = 'ai.consent.v1';

/** Identifica a folha aberta: a resposta só vale para o mesmo objeto. */
export type AiConsentRequest = object;

// `undefined`: ainda não lido do aparelho. Só este módulo grava a chave, então a leitura vale até o fim.
let accepted: boolean | undefined;
let current: { resolve: (ok: boolean) => void } | null = null;
const listeners = new Set<() => void>();
// Só a folha conta: o Composer também assina a mudança e não responde a pedido nenhum.
let hosts = 0;
const publish = () => listeners.forEach((listener) => listener());

/** `baseUrl`: o servidor que recebe o envio; a demonstração responde dentro do aparelho e não manda nada à IA. */
export function hasAiConsent(baseUrl?: string): boolean {
  if (isDemoUrl(`${baseUrl}/`)) return true;
  if (accepted !== undefined) return accepted;
  try { accepted = prefs.getBoolean(KEY) === true; } catch { return false; /* ilegível: lê de novo no próximo envio */ }
  return accepted;
}

/** Portão único de todo envio de conteúdo à sessão: `true` segue, `false` cancela sem mexer no que foi digitado.
 *  Quem chama testa `hasAiConsent()` antes do `await`: aceito, o envio segue sem ceder a vez e a trava de
 *  envio duplo logo abaixo continua colada no teste. */
export function ensureAiConsent(): Promise<boolean> {
  if (hasAiConsent()) return Promise.resolve(true);
  // Com a folha aberta, outro pedido é o toque repetido do mesmo envio: só o primeiro segue com a resposta.
  if (current) return Promise.resolve(false);
  // Sem a folha montada ninguém responderia, e o envio ficaria preso até o app fechar.
  if (!hosts) {
    registrarDiag({ evento: 'ai_consent.host_missing', nivel: 'aviso', codigo: 'ai_consent_host_missing' });
    return Promise.resolve(false);
  }
  return new Promise<boolean>((resolve) => {
    current = { resolve };
    publish();
  });
}

/** Resposta da folha; a de um pedido que já foi respondido é ignorada. */
export function answerAiConsent(request: AiConsentRequest, ok: boolean): void {
  if (!current || current !== request) return;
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

/** Chamado só pela folha montada. Ao sair a última, o envio que espera segue como recusado. */
export function registerAiConsentHost(): () => void {
  hosts += 1;
  let registered = true;
  return () => {
    if (!registered) return;
    registered = false;
    hosts -= 1;
    if (!hosts && current) answerAiConsent(current, false);
  };
}

export function _resetAiConsentForTests(): void {
  accepted = undefined;
  current = null;
  hosts = 0;
  listeners.clear();
}
