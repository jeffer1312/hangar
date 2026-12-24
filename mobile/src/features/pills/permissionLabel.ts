import * as m from '@hangar/core/src/paraglide/messages';
import type { IconName } from '../../ui/Icon';

// Nomes dos modos como o app de PC escreve. Modo que o app não conhece (CLI novo) sai como o id cru:
// dado, não interface.
const LABEL: Record<string, () => string> = {
  plan: m.native_mode_plan,
  auto: m.native_mode_auto,
  manual: m.native_mode_manual,
  acceptEdits: m.native_mode_acceptEdits,
  bypassPermissions: m.native_mode_bypassPermissions,
  dontAsk: m.native_mode_dontAsk,
};

const KIMI_LABEL: Record<string, () => string> = {
  manual: m.native_kimi_mode_manual,
  yolo: m.native_kimi_mode_yolo,
  auto: m.native_kimi_mode_auto,
};

export const permissionLabel = (mode: string, provider?: string) =>
  (provider === 'kimi' ? KIMI_LABEL : LABEL)[mode]?.() ?? mode;

const HINT: Record<string, () => string> = {
  plan: m.permission_plan_hint,
  auto: m.permission_auto_hint,
  manual: m.permission_manual_hint,
  acceptEdits: m.permission_accept_edits_hint,
  bypassPermissions: m.permission_bypass_hint,
  dontAsk: m.permission_dont_ask_hint,
};

/** O que o modo faz, em uma frase. Só os do Claude: nos outros agentes o mesmo nome pode agir diferente. */
export const permissionHint = (mode: string, provider: string) => (provider === 'claude' ? HINT[mode]?.() : undefined);

const ICON: Record<string, IconName> = {
  yolo: 'ShieldCheck', manual: 'Hand', auto: 'Sparkles', acceptEdits: 'Pencil', plan: 'ClipboardList', bypassPermissions: 'Zap', dontAsk: 'ShieldOff',
};
const ORDER = ['plan', 'manual', 'acceptEdits', 'auto', 'bypassPermissions', 'dontAsk'];
/** Do mais contido ao mais livre; modo desconhecido vai para o fim. */
export const sortModes = (modes: readonly string[]) => {
  const at = (mode: string) => { const i = ORDER.indexOf(mode); return i < 0 ? ORDER.length : i; };
  return [...modes].sort((a, b) => at(a) - at(b));
};
export const permissionIcon = (mode: string): IconName | undefined => ICON[mode];
/** Modo que quase não pergunta: o ícone sai em cor de aviso. */
export const permissionRisky = (mode: string) => mode === 'bypassPermissions';
