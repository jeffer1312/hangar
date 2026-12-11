// Pastas mapeadas (`scan_roots`): o servidor guarda a string "a,b,c" e corta por vírgula.
import { samePath } from './folderGroups';

export function parseScanRoots(value: unknown): string[] {
  if (typeof value !== 'string') return [];
  const out: string[] = [];
  for (const entry of value.split(',').map((e) => e.trim())) {
    if (entry && !out.some((e) => samePath(e, entry))) out.push(entry);
  }
  return out;
}

/**
 * O `scan_roots` a gravar com `path` (aparado, não vazio) no fim; `null` quando ele já está na lista.
 * `effective`: as raízes que o servidor usa hoje. Com nada gravado ele cai na lista padrão, e acrescentar parte dela,
 * senão a pasta nova tomaria o lugar das que a pessoa já via.
 */
export function addScanRoot(current: unknown, path: string, effective: readonly string[] = []): string | null {
  const saved = parseScanRoots(current);
  const list = saved.length ? saved : [...effective];
  return list.some((e) => samePath(e, path)) ? null : [...list, path].join(',');
}
