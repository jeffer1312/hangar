import * as m from '@hangar/core/src/paraglide/messages';

const ACCOUNT_COLORS = ['#80bbc3', '#d3a781', '#97c69d', '#cd99b9', '#9ba9d9', '#ccbf87'];

// Servidor sem o evento `tags` (versão antiga): o nome sai da `conta`, e a cor por hash vale também
// para a etiqueta sem cor. O cabeçalho inclui motor e reservas; aqui só a conta de assinatura.
export function accountChip(account: string | null | undefined) {
  const harness = ['claude', 'codex'].find(h => account?.startsWith(`${h}:`));
  if (!account || !harness) return null;
  const base = account.slice(harness.length + 1).replace(/[\\/]+$/, '').split(/[\\/]/).pop() ?? '';
  const name = base === `.${harness}` ? '' : base.replace(new RegExp(`^\\.${harness}-`), '');
  const own = name.replace(new RegExp(`^${harness}-(?=.)`), '');
  let hash = 0;
  for (const char of base) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  // `isDefault`: sem nome próprio é a conta padrão do agente (`default_account` do nativo).
  return { label: own || m.conta_padrao(), name: name || m.conta_padrao(), color: ACCOUNT_COLORS[hash % ACCOUNT_COLORS.length], harness, isDefault: !own };
}
