import { useEffect, useState } from 'react';

/** Relógio de `everyMs` (um segundo) enquanto `running`; parado, fica a última hora lida. Não lê o servidor. */
export function useNow(running = true, everyMs = 1000): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!running) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [running, everyMs]);
  return now;
}
