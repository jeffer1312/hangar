import { registrarDiag } from '@hangar/core';

// O expo-updates só procura atualização quando o app abre do zero, e usa o que baixou na abertura seguinte. Quem deixa o
// app aberto por dias ficava sem nenhuma correção.
export const CHECK_EVERY_MS = 30 * 60_000;
/** Fora do app por menos que isto, a pessoa ainda está no meio de algo: a troca espera. */
export const APPLY_AFTER_MS = 10 * 60_000;
// O toque num aviso abre a conversa logo depois da volta: reiniciar antes disso perderia o destino.
const SETTLE_MS = 400;

// A rede costuma demorar um pouco depois da volta: a procura que falhou tenta de novo logo.
const RETRY_AFTER_MS = 2 * 60_000;

let nextCheck = 0;
/** A atualização baixada à espera da troca. */
let ready: string | undefined;
let running = false;

const failed = (error: unknown) => registrarDiag({ evento: 'app.update_failed', nivel: 'aviso', local_only: true,
  detalhe: error instanceof Error ? error.message : String(error) });

/**
 * O app voltou para a tela depois de `awayMs` fora. Procura atualização e baixa para a próxima volta; com uma já baixada, e
 * nenhuma mais nova, reinicia com ela quando `idle` (na lista, sem nada a perder).
 */
export async function updateOnReturn(awayMs: number, idle: () => boolean, now = Date.now()): Promise<void> {
  if (running) return;
  running = true;
  try {
    // Só na hora: o layout raiz carrega este arquivo, e o módulo nativo não entra na abertura.
    const { checkForUpdateAsync, fetchUpdateAsync, isEnabled, reloadAsync } = await import('expo-updates');
    if (!isEnabled) return;
    if (now >= nextCheck) {
      nextCheck = now + RETRY_AFTER_MS;
      const found = await checkForUpdateAsync();
      if (found.isAvailable && found.manifest.id !== ready) {
        const fetched = await fetchUpdateAsync();
        if (fetched.isNew) ready = fetched.manifest.id;
        nextCheck = now + CHECK_EVERY_MS;
        return;
      }
      nextCheck = now + CHECK_EVERY_MS;
    }
    if (!ready || awayMs < APPLY_AFTER_MS) return;
    await new Promise((resolve) => setTimeout(resolve, SETTLE_MS));
    if (idle()) await reloadAsync();
  } catch (error) {
    failed(error);
  } finally {
    running = false;
  }
}
