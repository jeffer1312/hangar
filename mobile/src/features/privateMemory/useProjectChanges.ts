import { useEffect, useMemo, useRef, useState } from 'react';
import { putDreamProject, putDreamProjects, withDreamChanges, type DreamProjectsPatch } from '@hangar/core';
import { haptic } from '../../ui/haptics';
import type { Dream } from '../dream/useDream';

/** Os projetos com as mudanças da pessoa já aplicadas, e `change`, que grava uma ou várias de uma vez. */
export function useProjectChanges(d: Dream) {
  const { status, dreamer, busy, reads } = d;
  // Mudança otimista até a releitura do servidor; falhou, some e a lista volta ao valor real.
  const [changes, setChanges] = useState<Record<string, DreamProjectsPatch>>({});
  // Qual envio é dono de cada mudança otimista: a resposta de um envio velho não apaga a de um mais novo.
  const seq = useRef(0);
  const owner = useRef<Record<string, number>>({});
  // Mudança que o servidor aceitou fica até a primeira leitura que deu certo depois dela: releitura que falhou não
  // desfaz a gravação. `wrote` = leituras feitas quando a gravação respondeu.
  const confirmed = useRef<Record<string, { token: number; wrote: number }>>({});
  const projects = useMemo(() => withDreamChanges(status?.projects ?? [], changes), [status, changes]);
  useEffect(() => {
    const done = Object.entries(confirmed.current).filter(([id, c]) => owner.current[id] !== c.token || reads.current > c.wrote);
    if (!done.length) return;
    const drop = done.filter(([id, c]) => owner.current[id] === c.token).map(([id]) => id);
    for (const [id] of done) delete confirmed.current[id];
    for (const id of drop) delete owner.current[id];
    if (drop.length) setChanges((c) => { const out = { ...c }; for (const id of drop) delete out[id]; return out; });
  }, [status, reads]);

  const change = (ids: string[], next: DreamProjectsPatch, done?: string) => {
    if (!dreamer || busy || !ids.length) return;
    const token = ++seq.current;
    const before = ids.map((id) => [id, changes[id], owner.current[id]] as const);
    for (const id of ids) owner.current[id] = token;
    setChanges((c) => { const out = { ...c }; for (const id of ids) out[id] = { ...out[id], ...next }; return out; });
    let sent = false;
    let wrote = 0;
    let applied = 0;
    const save = async () => {
      sent = true;
      try { return await (ids.length === 1 ? putDreamProject(dreamer, ids[0], next) : putDreamProjects(dreamer, ids, next)); }
      catch (e) { applied = (e as { applied?: number }).applied ?? 0; throw e; }
      finally { wrote = reads.current; }
    };
    void d.act(save, done).then((ok) => {
      // Recusada por outra ação em curso: nada foi gravado, volta o que estava antes deste toque.
      if (!sent) haptic.error();
      // Gravados: o lote inteiro, ou o começo dele quando parou no meio. Sem leitura nova depois da gravação, eles
      // ficam como o servidor aceitou; com ela, a lista já traz o que ele gravou.
      const saved = new Set(sent ? (ok ? ids : ids.slice(0, applied)) : []);
      const waiting = reads.current <= wrote;
      const mine = before.filter(([id]) => owner.current[id] === token);
      const held = (id: string) => saved.has(id) && waiting;
      const keep = (prev: DreamProjectsPatch | undefined, prevOwner: number | undefined) => !sent && !!prev && prevOwner !== undefined;
      for (const [id, prev, prevOwner] of mine) {
        if (held(id)) confirmed.current[id] = { token, wrote };
        else if (keep(prev, prevOwner)) owner.current[id] = prevOwner!; else delete owner.current[id];
      }
      setChanges((c) => {
        const out = { ...c };
        for (const [id, prev, prevOwner] of mine) {
          if (held(id)) continue;
          if (keep(prev, prevOwner)) out[id] = prev!; else delete out[id];
        }
        return out;
      });
    });
  };

  return { projects, change };
}
