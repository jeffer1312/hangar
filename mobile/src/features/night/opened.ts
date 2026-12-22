import { prefs } from '../../stores/prefs';

const KEY = 'night.opened';
const MAX = 20;

/** Noites cujo relatório já abriu neste aparelho, sozinho, pelo aviso ou pela lista. */
export const openedNights = () => (prefs.getString(KEY) ?? '').split('\n').filter(Boolean);
export function markNightOpened(id: string): void {
  const opened = openedNights();
  if (!opened.includes(id)) prefs.set(KEY, [id, ...opened].slice(0, MAX).join('\n'));
}
