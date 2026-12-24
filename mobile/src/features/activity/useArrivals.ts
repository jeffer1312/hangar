import { useState } from 'react';

const NOBODY: ReadonlySet<string> = new Set();

/** Quem terminou com a tela aberta: rodava na passada anterior e agora está entre os terminados. `key` nova recomeça. */
export function useArrivals(key: string, running: readonly string[], ended: readonly string[]): ReadonlySet<string> {
  const runningKey = running.join(' ');
  const [seen, setSeen] = useState({ key, runningKey, arrived: NOBODY });
  if (seen.key === key && seen.runningKey === runningKey) return seen.arrived;
  const before = seen.key === key ? seen.runningKey.split(' ') : [];
  const fresh = before.filter((id) => ended.includes(id));
  const arrived = seen.key !== key ? NOBODY : fresh.length ? new Set([...seen.arrived, ...fresh]) : seen.arrived;
  setSeen({ key, runningKey, arrived });
  return arrived;
}
