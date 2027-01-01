import { useCallback, useEffect, useRef, useState } from 'react';
import { errorText, getAssistantDrawing, type AssistantDrawing, type Server } from '@hangar/core';
import { haptic } from '../../ui/haptics';
import { errorCode, errorStatus } from './model';

const POLL_MS = 2000;
/** O que a pessoa abriu no diálogo. `null`: vale o do desenho, que é as três opções, desenhando, pronto ou falhou. */
export type CreatorStep = 'photo' | 'describe' | 'codex' | null;

/** O desenho do personagem na máquina do Assistente: lido ao abrir a folha e o diálogo e a cada 2 s, enquanto desenha ou
 * enquanto não se sabe se um pedido entrou. Sai com a folha, e as leituras param. `on`: a máquina sabe desenhar. */
export function useDrawing(server: Server, on: boolean) {
  const [drawing, setDrawing] = useState<AssistantDrawing | null>(null);
  const [step, setStep] = useState<CreatorStep>(null);
  const [error, setError] = useState<{ text: string; code?: unknown } | null>(null);
  const [readError, setReadError] = useState('');
  const [busy, setBusy] = useState(false);
  const [reads, setReads] = useState(0);
  const latest = useRef<AssistantDrawing | null>(null);
  // Um pedido de desenho que ficou sem resposta, com o id que havia antes: só uma leitura diz se ele entrou.
  const unanswered = useRef<{ before?: string | null } | null>(null);
  // Só a resposta mais nova vale, e a de quem já saiu não muda nada.
  const gen = useRef(0);
  useEffect(() => () => { gen.current++; }, []);

  const take = useCallback((next: AssistantDrawing) => { latest.current = next; setDrawing(next); }, []);
  /** `keepError`: a leitura que segue a recusa não a tira da tela; nas outras, o desenho que mudou a deixa velha. */
  const read = useCallback(async (keepError = false) => {
    const mine = ++gen.current;
    setReadError('');
    try {
      const next = await getAssistantDrawing(server);
      if (mine !== gen.current) return;
      const before = latest.current;
      const asked = unanswered.current;
      unanswered.current = null;
      take(next);
      // A resposta se perdeu, mas o pedido entrou.
      if (asked && next.id && next.id !== asked.before) { setError(null); setStep(null); }
      else if (!asked && !keepError && before && (next.id !== before.id || next.state !== before.state)) setError(null);
    } catch (e) {
      if (mine !== gen.current) return;
      setReadError(errorText(e));
    }
    setReads((n) => n + 1);
  }, [server, take]);
  useEffect(() => { if (on) void read(); }, [on, read]);

  const working = drawing?.state === 'drawing';
  useEffect(() => {
    if (busy || !(working || unanswered.current)) return;
    const t = setTimeout(() => void read(), POLL_MS);
    return () => clearTimeout(t);
  }, [working, busy, reads, read]);

  /** Um pedido da pessoa; a leitura espera por ele, para não trazer de volta o estado de antes. `starts`: ele começa um desenho. */
  const ask = useCallback(async (request: () => Promise<AssistantDrawing | null>, starts = false) => {
    unanswered.current = null;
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
      if (starts && !errorStatus(e)) unanswered.current = { before: latest.current?.id };
      // Outro aparelho já pediu um: o que se mostra é ele.
      void read(true).then(() => { if (code === 'look_drawing_busy') setStep(null); });
    } finally { setBusy(false); }
  }, [read, take]);
  const go = (next: CreatorStep) => { setError(null); setStep(next); };
  /** O diálogo abriu: outro aparelho pode ter mexido no desenho. Com um pedido em curso, ele segue no que mostrava. */
  const opened = () => { if (busy) return; setStep(null); void read(); };
  /** Fechado com um pedido em curso, a falha dele ainda espera a próxima abertura. */
  const closed = () => { if (!busy) setError(null); };
  // Com um estado na tela, a releitura que falha não avisa: a próxima vem em seguida.
  return { drawing, step, error, readError: drawing ? '' : readError, busy, read, ask, go, opened, closed };
}
export type DrawingState = ReturnType<typeof useDrawing>;
