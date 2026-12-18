import { useEffect, useRef, useState } from 'react';
import { serverScope, useKept, useKeptPage } from '../config/keptState';
import { Alert, View } from 'react-native';
import { acceptUpdateWarningsEm, afterAccept, getAtualizacaoEm, iniciarAtualizacaoEm, refuseUnseenWarnings, reiniciarServidorEm, matchesRestartResult, updateReportLine, type AtualizacaoEstado, type Server } from '@hangar/core';
import { MachineGroup, MachineRow } from './MachineRows';
import { ensureActive, reason } from './api';
import { Notice, styles, useMachineAction } from './parts';
import { useRouter } from 'expo-router';
import { loadArrivedNews, requestUpdateConfirm, whatsNewHref, type UpdateAcceptances } from '../updates/pending';
import * as m from '@hangar/core/src/paraglide/messages';

type Operation = 'restart' | 'update';

export function pause(signal: AbortSignal, ms: number): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) { reject(new Error('cancelled')); return; }
    const abort = () => { clearTimeout(timer); reject(new Error('cancelled')); };
    const timer = setTimeout(() => { signal.removeEventListener('abort', abort); resolve(); }, ms);
    signal.addEventListener('abort', abort, { once: true });
  });
}

// Os wrappers do core não recebem sinal; cancelamos a espera sem aproveitar a resposta antiga.
function bounded<T>(promise: Promise<T>, signal: AbortSignal, ms: number): Promise<T> {
  return new Promise((resolve, reject) => {
    let settled = false;
    const finish = (apply: () => void) => {
      if (settled) return;
      settled = true; clearTimeout(timer); signal.removeEventListener('abort', abort); apply();
    };
    const abort = () => finish(() => reject(new Error('cancelled')));
    const timer = setTimeout(() => finish(() => reject(Object.assign(new Error(m.mobile_machines_unconfirmed_reason()), { name: 'TimeoutError' }))), ms);
    signal.addEventListener('abort', abort, { once: true });
    if (signal.aborted) abort();
    promise.then((value) => finish(() => resolve(value)), (error) => finish(() => reject(error)));
  });
}

/** Acompanha o executor destacado até ele gravar `pronto`; `matches` diz se o estado é o do pedido. Devolve o estado final, bom ou não. */
export async function followOperation(server: Server, matches: (state: AtualizacaoEstado) => boolean, timeoutMs: number, signal: AbortSignal,
  onState: (state: AtualizacaoEstado) => void): Promise<AtualizacaoEstado> {
  const deadline = Date.now() + timeoutMs;
  let lastCause: string = m.mobile_machines_unconfirmed_reason();
  const unconfirmed = () => new Error(m.mobile_machines_operation_unconfirmed({ reason: lastCause }));
  for (;;) {
    const remaining = deadline - Date.now();
    if (remaining <= 0) throw unconfirmed();
    await pause(signal, Math.min(2000, remaining));
    ensureActive(signal);
    if (Date.now() >= deadline) throw unconfirmed();
    let state: AtualizacaoEstado;
    try {
      const response = await bounded(getAtualizacaoEm(server), signal, deadline - Date.now());
      ensureActive(signal);
      if (!response?.estado || typeof response.estado !== 'object' || Array.isArray(response.estado)) throw new Error(m.mobile_machines_invalid_response());
      state = response.estado;
    } catch (error) {
      ensureActive(signal);
      if (Date.now() >= deadline) throw unconfirmed();
      const status = (error as { status?: unknown })?.status;
      if (status === 401) throw error;
      lastCause = reason(error);
      continue;
    }
    if (!matches(state)) continue;
    onState(state);
    if (state.fase === 'pronto') return state;
  }
}

export function MachineOperations({ server }: { server: Server }) {
  return <OperationControls key={`${server.id}:${server.baseUrl}:${server.token}`} server={server} />;
}
function OperationControls({ server }: { server: Server }) {
  // Reiniciar e atualizar seguem acompanhados com a tela fechada: ao voltar, o andamento ou o fim estão ali.
  // Uma página por máquina: abrir outra não apaga o reinício desta.
  const k = useKeptPage(`machine-ops:${server.id}`, serverScope(server));
  const action = useMachineAction(k('action'));
  const router = useRouter();
  const alive = useRef(true);
  const confirmation = useRef<{ started: boolean } | null>(null);
  const [asking, setAsking] = useState(false);
  const [result, setResult] = useKept<AtualizacaoEstado | null>(k('result'), null);
  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; confirmation.current = null; };
  }, []);

  const request = (operation: Operation) => {
    if (confirmation.current || action.busy || !alive.current) return;
    const ticket = { started: false };
    confirmation.current = ticket; setAsking(true);
    const label = operation === 'restart' ? m.mobile_machines_restart() : m.mobile_machines_update();
    const cancel = () => {
      if (confirmation.current !== ticket || ticket.started || !alive.current) return;
      confirmation.current = null; setAsking(false);
    };
    let updated = false;
    const start = (accept: UpdateAcceptances = {}) => {
        if (confirmation.current !== ticket || ticket.started || !alive.current) return;
        ticket.started = true; setAsking(false); setResult(null);
        void action.run(async (signal) => {
          ensureActive(signal);
          const launch = async (): Promise<{ ok: boolean; pid: number; request_id?: string } | null> => {
            if (operation === 'restart') return bounded(reiniciarServidorEm(server), signal, 15_000);
            // Um prazo por pedido, não sobre a cadeia: estourado, o /iniciar não sai depois da falha na tela.
            const acceptance = accept[server.id];
            // Sem procurar, o servidor relê o índice guardado e não vê a versão publicada depois da folha.
            await bounded(getAtualizacaoEm(server, true), signal, 120_000);
            ensureActive(signal);
            await bounded(refuseUnseenWarnings(server, acceptance), signal, 20_000);
            ensureActive(signal);
            const accepted =acceptance ? await bounded(acceptUpdateWarningsEm(server, acceptance.ids, acceptance.mode), signal, 15_000) : undefined;
            ensureActive(signal);
            if (accepted?.started) return { ok: true, pid: accepted.pid! };
            if (accepted && afterAccept(accepted, await bounded(getAtualizacaoEm(server), signal, 20_000)) === 'done') return null;
            ensureActive(signal);
            if (acceptance?.incomplete) throw new Error(m.update_accept_incomplete());
            return bounded(iniciarAtualizacaoEm(server), signal, 15_000);
          };
          const started = await launch();
          ensureActive(signal);
          if (started === null) return null;
          if (started?.ok !== true || !Number.isSafeInteger(started.pid) || started.pid <= 0) throw new Error(m.mobile_machines_invalid_response());
          let state = await followOperation(server,
            (state) => operation === 'restart' ? matchesRestartResult(state, started) : state.pid === started.pid,
            operation === 'restart' ? 120_000 : 600_000, signal, setResult);
          // Falha com o relatório automático saindo: segue lendo até o código chegar (o servidor tenta por até ~11 min).
          const reportSince = Date.now();
          while (state.ok === false && state.relatorio === 'pendente' && Date.now() - reportSince < 12 * 60_000) {
            setResult(state);
            await new Promise((resolve) => setTimeout(resolve, 2000));
            ensureActive(signal);
            // Leitura que falha aqui não troca o motivo da falha por um erro de rede: tenta na próxima volta.
            try { state = (await bounded(getAtualizacaoEm(server), signal, 20_000)).estado; }
            catch { ensureActive(signal); }
          }
          if (state.ok !== true || state.reinicio_erro || state.erro) {
            const reason = state.reinicio_erro || state.erro || m.mobile_machines_unconfirmed_reason();
            const report = updateReportLine(state);
            throw new Error(m.mobile_machines_operation_failed({ reason: report ? `${reason} · ${report}` : reason }));
          }
          updated = operation === 'update';
          return state;
        }, setResult, (state) => state ? m.mobile_machines_operation_ready() : m.update_all_up_to_date()).finally(() => {
          if (alive.current && confirmation.current === ticket) { confirmation.current = null; setAsking(false); }
          if (updated) void loadArrivedNews(server).then((show) => { if (show && alive.current) router.push(whatsNewHref(server.id)); });
        });
    };
    if (operation === 'update') {
      void requestUpdateConfirm(server, () => router.push('/update-confirm' as never)).then((accept) => { if (accept) start(accept); else cancel(); });
      return;
    }
    Alert.alert(m.mobile_machines_confirm_operation({ action: label, name: server.label }), m.mobile_machines_confirm_operation_body(), [
      { text: m.comum_cancelar(), style: 'cancel', onPress: cancel },
      { text: label, onPress: () => start() },
    ], { cancelable: true, onDismiss: cancel });
  };
  const busy = asking || action.busy;
  return <>
    <MachineGroup>
      <MachineRow title={m.mobile_machines_update()} action onPress={() => request('update')} disabled={busy} />
      <MachineRow title={m.mobile_machines_restart()} onPress={() => request('restart')} disabled={busy} />
    </MachineGroup>
    <View style={styles.content}>
      {busy ? <Notice text={m.mobile_machines_busy()} /> : null}
      {result?.fase === 'rodando' ? <Notice text={m.mobile_machines_progress({ step: String(result.passo ?? 0), total: String(result.total ?? 0), text: result.texto ?? '' })} /> : null}
      <Notice text={action.error} error />
      <Notice text={action.message} />
      {result?.reiniciar_manual ? <Notice text={m.mobile_machines_restart_manual()} /> : null}
      {Array.isArray(result?.avisos) ? result.avisos.filter((warning): warning is string => typeof warning === 'string').map((warning, index) => <Notice key={index} text={m.mobile_machines_warning({ reason: warning })} />) : null}
      {Array.isArray(result?.passos_invalidos) && result.passos_invalidos.length ? <Notice text={m.mobile_machines_warning({ reason: result.passos_invalidos.join(', ') })} /> : null}
    </View>
  </>;
}
