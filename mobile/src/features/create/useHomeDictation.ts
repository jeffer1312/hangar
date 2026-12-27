import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { transcribeDictationForServer } from '@hangar/core';
import type { MotivoFim, Server } from '@hangar/core';
import { useDitado, type RecordingStop } from '../ditado/useDitado';
import { failureCode, recordTiming, stageClock } from '../ditado/clientTiming';
import { FALLBACK, canRepeat, emptyTranscription, isEmpty, joinPieces, organizeText } from '../ditado/dictationPieces';
import { dictationStyleStore } from '../ditado/ditadoEstiloStore';
import type { PiecesHandle } from '../ditado/livePieces';
import { useHandsFree } from '../../stores/handsFree';
import {
  beginRecording, claimDictation, deliverDictation, dictationFile, discardDictation, dropDictation, endRecording, keepDictation, releaseDictation, undoDiscard,
} from '../ditado/dictationAudio';
import {
  dictationAttachment, lastDiscarded, reportPending, usePendingDictations, waitingDictations, type DictationScreen, type PendingDictation,
} from '../../stores/pendingDictations';
import * as m from '@hangar/core/src/paraglide/messages';
import { ensureAiConsent, hasAiConsent } from '../aiConsent/aiConsent';

/** O que se sabe do ditado além do texto que entra no campo. `raw` vazio: o servidor não o mandou. */
export interface SpokenText { id: string; raw: string; applied: string; durationMs?: number }

// Ditado sem sessão: o servidor só transcreve e organiza, e o texto entra no campo já organizado.
// `onText` recebe a máquina em que a fala começou e grava o texto em disco. Entregue, o áudio é apagado; com `keepAudio`, fica
// guardado, e quem chama o mostra e o apaga. Devolver `false` diz que o texto não ficou guardado, e o áudio continua à espera.
// `deliverAfterUnmount`: o `onText` não depende do campo montado.
export function useHomeDictation(
  server: Server, onText: (text: string, serverId: string, spoken: SpokenText) => boolean | void,
  { screen, deliverAfterUnmount = false, keepAudio = false }: { screen: DictationScreen; deliverAfterUnmount?: boolean; keepAudio?: boolean },
) {
  const [transcribing, setTranscribing] = useState(false);
  const [error, setError] = useState('');
  /** O áudio cuja transcrição está sendo repetida, sozinha ou a pedido. */
  const [retrying, setRetrying] = useState<string | null>(null);
  const all = usePendingDictations();
  const pending = useMemo(() => waitingDictations(all, screen), [all, screen]);
  // O que a linha mostra: os que esperam e o que está sendo repetido.
  const voices = useMemo(() => all.items.filter((x) => x.screen === screen && !x.recording && !x.delivered && !all.discarded.has(x.id)
    && (x.id === retrying || !all.busy.has(x.id))), [all, screen, retrying]);
  const deleted = lastDiscarded(all, screen);
  const undo = useMemo(() => (deleted ? () => undoDiscard(deleted.id) : null), [deleted]);
  /** A transcrição em curso; apagar o áudio dela a encerra aqui, e a resposta que chegar depois não serve a ninguém. */
  const job = useRef<{ id: string; cut: () => void } | null>(null);
  const mounted = useRef(true);
  const busy = useRef(false);
  const estilo = useRef<{ serverId: string; value: string | undefined } | null>(null);
  const onTextRef = useRef(onText);
  onTextRef.current = onText;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  const begin = useCallback(() => {
    busy.current = true;
    if (!mounted.current) return;
    setTranscribing(true);
    setError('');
  }, []);
  const end = useCallback(() => {
    busy.current = false;
    if (!mounted.current) return;
    setTranscribing(false);
    setRetrying(null);
  }, []);

  // O áudio chega já reservado. `stop` só na gravação nova: o "de novo" não mede, como na conversa.
  const transcribe = useCallback(async (item: PendingDictation, stop?: RecordingStop & { motivo: MotivoFim }, pieces?: PiecesHandle | null) => {
    const clock = stageClock();
    let live = true;
    const cut = new Promise<null>((resolve) => { job.current = { id: item.id, cut: () => { live = false; resolve(null); } }; });
    const wanted = () => live && (mounted.current || deliverAfterUnmount);
    const marks: string[] = [];
    const whole = async () => {
      const style = dictationStyleStore(server).getState();
      const value = item.serverId === server.id ? item.estilo : style.pronto ? style.valor : undefined;
      const file = await dictationFile(item);
      // Sobe e transcreve num pedido só, sem sessão.
      clock.enter('transcribe');
      const { text, raw = '', aviso, estilo_aplicado } = await transcribeDictationForServer(server, file, value);
      if (!text.trim()) throw emptyTranscription();
      return { text: text.trim(), raw, applied: estilo_aplicado ?? value ?? 'cru', aviso };
    };
    const request = async () => {
      if (!pieces) return whole();
      clock.enter('transcribe');
      const joined = await joinPieces(server, item, pieces);
      if (!joined) {
        marks.push(FALLBACK);
        return whole();
      }
      marks.push(`path=pieces pieces=${joined.count}`);
      if (joined.style === null) return { text: joined.raw, raw: joined.raw, applied: 'cru', aviso: joined.aviso };
      const organized = await organizeText(server, joined.raw, joined.style);
      return { text: organized.text, raw: joined.raw, applied: organized.applied, aviso: [joined.aviso, organized.aviso].filter(Boolean).join(' · ') };
    };
    try {
      const reply = await Promise.race([cut, request().catch((e: unknown) => {
        if (!stop || !canRepeat(e) || !wanted()) throw e;
        marks.push('repeated=1');
        if (mounted.current) setRetrying(item.id);
        return whole();
      })]);
      if (!reply) return;
      const { text, raw, applied, aviso } = reply;
      clock.enter('finish');
      const delivered = wanted() && onTextRef.current(text, server.id, { id: item.id, raw, applied, durationMs: item.durationMs }) !== false;
      if (!delivered) releaseDictation(item.id);
      else if (keepAudio) deliverDictation(item.id, server.id);
      else dropDictation(item.id);
      if (stop) recordTiming(server, stop, clock, stop.motivo, undefined, !!aviso, marks.join(' ') || undefined);
      // A limpeza pode desistir e devolver o cru: isso aparece, não passa por limpo.
      if (delivered && aviso && mounted.current) setError(aviso);
    } catch (e) {
      // A tela só diz o que acontece com o áudio; o motivo fica no diário.
      const detail = e instanceof Error ? e.message : m.composer_falha_transcricao();
      // Repetição que nem chegou a transcrever não prova que há fala.
      releaseDictation(item.id, isEmpty(e) || !!item.silent);
      if (stop) recordTiming(server, stop, clock, stop.motivo, { code: failureCode(detail) }, false, marks.join(' ') || undefined);
      else reportPending(`retry_${failureCode(detail)}`, 'erro');
    }
  }, [server, deliverAfterUnmount, keepAudio]);

  // Cancelar para o microfone e joga o áudio fora, sem transcrever nem guardar para "de novo".
  const discard = useRef(false);
  const origin = () => ({ screen, serverId: estilo.current?.serverId ?? server.id, estilo: estilo.current?.value });
  const handleRecorded = async (file: File, uri: string, stop: RecordingStop & { motivo: MotivoFim }, pieces: PiecesHandle | null) => {
    // Com outra transcrição desta tela no ar, a gravação nova só fica guardada.
    const free = !busy.current;
    if (free) begin(); else pieces?.abort();
    try {
      const item = await keepDictation({ ...origin(), uri, file, name: file.name, mime: file.type || 'audio/m4a', durationMs: stop.durationMs }, free);
      if (!free) return;
      // Sem campo para receber o texto, transcrever agora seria pagar por um texto que ninguém vê.
      if (mounted.current || deliverAfterUnmount) await transcribe(item, stop, pieces);
      else { pieces?.abort(); releaseDictation(item.id); }
    } finally {
      if (free) end();
    }
  };
  const handsFree = useHandsFree((s) => s.on);
  const { gravando, rms, iniciar, parar, limit } = useDitado({
    server,
    // No iPhone grava no WAV do chat e transcreve durante a fala; o Android segue no .m4a, com o arquivo inteiro.
    pieces: true,
    handsFree,
    onFim: (file, motivo, uri, stop, pieces) => {
      if (discard.current) { discard.current = false; pieces?.abort(); endRecording(uri); return; }
      void handleRecorded(file, uri, { ...stop, motivo }, pieces);
    },
    onStart: (audio) => beginRecording({ ...origin(), ...audio }),
    onLeftover: (audio) => {
      if (discard.current) { discard.current = false; endRecording(audio.uri); return; }
      void keepDictation({ ...origin(), ...audio, file: null }, false);
    },
    onErroParada: (e) => {
      if (mounted.current) setError(e.message === 'ditado_parada_falhou' ? m.composer_falha_gravacao() : e.message || m.composer_falha_gravacao());
    },
  });

  const toggle = useCallback(async () => {
    if (busy.current) return;
    if (gravando) { void parar('botao'); return; }
    if (!hasAiConsent() && !(await ensureAiConsent())) return;
    setError('');
    discard.current = false;
    // O estilo que a pílula mostra na hora de falar é o que o servidor aplica.
    const style = dictationStyleStore(server).getState();
    estilo.current = { serverId: server.id, value: style.pronto ? style.valor : undefined };
    try {
      await iniciar();
    } catch (e) {
      const msg = e instanceof Error ? e.message : '';
      setError(msg === 'permission_denied' ? m.composer_sem_acesso_mic() : msg || m.composer_falha_gravacao());
    }
  }, [gravando, iniciar, parar, server]);

  // Um por vez, do mais antigo ao mais novo; a falha de um não segura os seguintes. Vai para a máquina escolhida agora.
  const transcribeAgain = useCallback(async (ids: string[]) => {
    if (busy.current || gravando || !ids.length) return;
    begin();
    try {
      if (!hasAiConsent() && !(await ensureAiConsent())) return;
      for (const id of ids) {
        if (!mounted.current && !deliverAfterUnmount) return;
        const item = claimDictation(id);
        if (!item) continue;
        if (mounted.current) setRetrying(id);
        await transcribe(item);
      }
    } finally {
      end();
    }
  }, [gravando, begin, end, transcribe, deliverAfterUnmount]);
  const retry = useCallback(() => { void transcribeAgain(pending.map((x) => x.id)); }, [pending, transcribeAgain]);
  /** Com Desfazer (`undo`): o arquivo sai quando o prazo dele acaba. No meio da repetição, libera o microfone na hora. */
  const discardPending = useCallback((id: string) => {
    discardDictation(id);
    if (job.current?.id === id) job.current.cut();
    setError('');
  }, []);
  const dismissError = useCallback(() => setError(''), []);
  // Enviar ou trocar de máquina no meio da gravação não pode deixar o microfone aberto.
  const stop = useCallback(() => parar('botao'), [parar]);
  const cancel = useCallback(() => {
    discard.current = true;
    void parar('botao');
  }, [parar]);

  /** O áudio guardado como anexo da mensagem, para a tela que o manda junto; o sem fala fica. */
  const attachments = useMemo(() => pending.filter((x) => !x.silent).map(dictationAttachment), [pending]);
  /** Só há gravação sem fala na linha. */
  const silent = voices.length > 0 && voices.every((x) => x.silent);

  /** Texto da linha do áudio enquanto algo corre; nulo parado. */
  const busyText = !transcribing ? null : retrying ? m.dictation_retrying() : m.composer_transcrevendo_audio();
  return {
    gravando, rms, limit, transcribing, busyText, error: error || (all.unsaved ? m.draft_write_error() : ''), toggle, retry, stop, cancel, pending,
    voices, silent, attachments, discardPending, undo, dismissError,
  };
}
