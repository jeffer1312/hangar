import { registrarDiag } from '@hangar/core';

// O expo-updates só procura atualização quando o app abre do zero, e usa o que baixou na abertura seguinte. Quem deixa o
// app aberto por dias ficava sem nenhuma correção.
export const CHECK_EVERY_MS = 30 * 60_000;
/** Fora do app por menos que isto, a pessoa ainda está no meio de algo: a troca espera. */
export const APPLY_AFTER_MS = 10 * 60_000;
// O toque num aviso abre a conversa logo depois da volta: reiniciar antes disso perderia o destino.
const SETTLE_MS = 400;

let lastCheck = 0;
let ready = false;
let running = false;

const failed = (error: unknown) => registrarDiag({ evento: 'app.update_failed', nivel: 'aviso', local_only: true,
  detalhe: error instanceof Error ? error.message : String(error) });

/**
 * O app voltou para a tela depois de `awayMs` fora. Com atualização já baixada, reinicia com ela quando `idle` (na lista,
 * sem gravação nem chamada); sem, procura e baixa para a próxima volta.
 */
export async function updateOnReturn(awayMs: number, idle: () => boolean, now = Date.now()): Promise<void> {
  if (running) return;
  running = true;
  try {
    // Só na hora: o layout raiz carrega este arquivo, e o módulo nativo não entra na abertura.
    const { checkForUpdateAsync, fetchUpdateAsync, isEnabled, reloadAsync } = await import('expo-updates');
    if (!isEnabled) return;
    if (ready) {
      if (awayMs < APPLY_AFTER_MS) return;
      await new Promise((resolve) => setTimeout(resolve, SETTLE_MS));
      if (idle()) await reloadAsync();
      return;
    }
    if (now - lastCheck < CHECK_EVERY_MS) return;
    lastCheck = now;
    if ((await checkForUpdateAsync()).isAvailable) ready = (await fetchUpdateAsync()).isNew;
  } catch (error) {
    failed(error);
  } finally {
    running = false;
  }
}
