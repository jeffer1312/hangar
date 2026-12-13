// Porte de OptionButtons.svelte:14-25. Heurística textual (en/pt) dos menus de permissão do Claude
// Code e do Antigravity (TUI e sem terminal); não casou → lista genérica.
export type OptionKind = 'allow' | 'always' | 'deny' | 'other';
export function kindOf(o: string): OptionKind {
  const l = o.trim().toLowerCase();
  if (/^(no|n[aã]o(?!\s+perguntar)|deny|negar|reject|recusar)\b/.test(l)) return 'deny';
  if (/don'?t ask again|always|sempre|n[aã]o perguntar|permitir nesta conversa|allow in this conversation|for this session/.test(l)) return 'always';
  if (/^(yes|sim|allow|permitir|approve|aprovar)\b/.test(l)) return 'allow';
  return 'other';
}
export function isPermission(options: string[]): boolean {
  const kinds = options.map(kindOf);
  return options.length >= 2 && options.length <= 5 && kinds.includes('allow') && kinds.includes('deny');
}

/** O rótulo de uma letra de um link Markdown não é uma caixa marcada do terminal. */
export function optionCheckbox(option: string) {
  const match = /^\[(.?)\](?!\(<?https?:\/\/)\s*/i.exec(option);
  return match ? { checked: !!match[1].trim(), label: option.slice(match[0].length) } : null;
}
