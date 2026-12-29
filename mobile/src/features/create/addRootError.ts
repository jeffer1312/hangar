import * as m from '@hangar/core/src/paraglide/messages';
import { loadErrorText } from './loadError';

// A recusa do servidor em frase; 405 é o servidor de antes da rota.
export function addRootError(cause: unknown): string {
  const code = (cause as { status?: number } | null)?.status;
  if (code === 409) return m.native_create_add_root_exists();
  if (code === 404) return m.native_create_add_root_missing();
  if (code === 400) return m.native_create_add_root_comma();
  if (code === 405) return m.native_create_add_root_old_server();
  return m.native_create_add_root_failed({ erro: loadErrorText(cause, String(cause)) });
}
