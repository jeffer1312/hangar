import { useCallback, useEffect, useRef, useState } from 'react';
import { errorText, getAssistantDrawing, type AssistantDrawing, type Server } from '@hangar/core';
import { haptic } from '../../ui/haptics';
import { errorCode, errorStatus } from './model';

const POLL_MS = 2000;
/** O que a pessoa abriu no diálogo. `null`: vale o do desenho, que é as três opções, desenhando, pronto ou falhou. */
export type CreatorStep = 'photo' | 'describe' | 'codex' | null;

/** O desenho do personagem na máquina do Assistente: lido ao abrir a folha e o diálogo e, enquanto desenha, a cada 2 s. `on`: a máquina sabe desenhar. */
export function useDrawing(server: Server, on: boolean) {
  const [drawing, setDrawing] = useState<AssistantDrawing | null>(null);
  const [step, setStep] = useState<CreatorStep>(null);
  const [error, setError] = useState<{ text: string; code?: unknown } | null>(null);
  const [readError, setReadError] = useState('');
  const [busy, setBusy] = useState(false);
  const [reads, setReads] = useState(0);
  const latest = useRef<AssistantDrawing | null>(null);
  // Só a resposta mais nova vale, e a de quem já saiu não muda nada.
  const gen = useRef(0);
  useEffect(() => () => { gen.current++; }, []);

  const take = useCallback((next: AssistantDrawing) => { latest.current = next; setDrawing(next); }, []);
  /** Devolve o que leu; `null` se falhou ou se algo mais novo passou na frente. */
  const fetchNow = useCallback(async () => {
    const mine = ++gen.current;
    setReadError('');
    let next: AssistantDrawing | null = null;
    try { next = await getAssistantDrawing(server); }
    catch (e) { if (mine === gen.current) setReadError(errorText(e)); }
    if (mine !== gen.current) return null;
    if (next) take(next);
    setReads((n) => n + 1);
    return next;
  }, [server, take]);
  const read = useCallback(async () => {
    const before = latest.current;
    const next = await fetchNow();
    // O erro era do desenho de antes.
    if (next && before && (next.id !== before.id || next.state !== before.state)) setError(null);
  }, [fetchNow]);
  useEffect(() => { if (on) void read(); }, [on, read]);

  const waiting = drawing?.state === 'drawing' && !busy;
  useEffect(() => {
    if (!waiting) return;
    const t = setTimeout(() => void read(), POLL_MS);
    return () => clearTimeout(t);
  }, [waiting, reads, read]);

  /** Um pedido da pessoa; a leitura espera por ele, para não trazer de volta o estado de antes. `starts`: ele começa um desenho. */
  const ask = useCallback(async (request: () => Promise<AssistantDrawing | null>, starts = false) => {
    const before = latest.current?.id;
    gen.current++;
    setBusy(true);
    setError(null);
    try {
      const next = await request();
      // Sem estado novo, a leitura que o pedido deixou de lado ainda faz falta.
      if (next) { take(next); setStep(null); } else void read();
    } catch (e) {
      const code = errorCode(e);
      haptic.error();
      setError({ text: errorText(e), code });
      void fetchNow().then((now) => {
        // Outro aparelho já pediu um: o que se mostra é ele.
        if (code === 'look_drawing_busy') setStep(null);
        // A resposta se perdeu, mas o pedido entrou.
        else if (starts && !errorStatus(e) && now?.id && now.id !== before) { setError(null); setStep(null); }
      });
    } finally { setBusy(false); }
  }, [read, fetchNow, take]);
  const go = (next: CreatorStep) => { setError(null); setStep(next); };
  /** O diálogo abriu: outro aparelho pode ter mexido no desenho. Com um pedido em curso, ele segue no que mostrava. */
  const opened = () => { if (busy) return; setStep(null); void read(); };
  /** Fechado com um pedido em curso, a falha dele ainda espera a próxima abertura. */
  const closed = () => { if (!busy) setError(null); };
  // Com um estado na tela, a releitura que falha não avisa: a próxima vem em seguida.
  return { drawing, step, error, readError: drawing ? '' : readError, busy, read, ask, go, opened, closed };
}
export type DrawingState = ReturnType<typeof useDrawing>;
