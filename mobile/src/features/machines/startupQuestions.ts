import { Alert, Linking } from 'react-native';
import { router } from 'expo-router';
import { SETTINGS_CONSENT_SCOPE, TELEMETRY_CONSENT_SCOPE, putAutoReportEm, putTelemetry, registrarDiag, type PendingTelemetry, type Server } from '@hangar/core';
import { onTelemetrySaved } from '../../net/telemetrySaved';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale } from '@hangar/core/src/paraglide/runtime';

// As perguntas da abertura ficam fora das linhas das Configurações: o `_layout` não carrega a folha nativa.

export const TELEMETRY_DOC_URL = 'https://hangar.dev.br/telemetria';
export const LEGACY_TELEMETRY_DOC_URL = `${TELEMETRY_DOC_URL}#servidores-legados`;
export const TELEMETRY_DOC_URL_EN = 'https://hangar.dev.br/en/telemetry';

/** `scope` é o `consent_scope` lido da máquina: fora do 3, a máquina é anterior à opção B. */
export function openTelemetryDoc(scope?: number): void {
  const page = getLocale() === 'en' ? TELEMETRY_DOC_URL_EN : TELEMETRY_DOC_URL;
  Linking.openURL(scope === TELEMETRY_CONSENT_SCOPE ? page : `${page}#servidores-legados`).catch(() => {
    registrarDiag({ evento: 'telemetry.doc_open_failed', nivel: 'erro', codigo: 'telemetry_doc_open_failed' });
    toast.erro(m.telemetry_doc_open_failed());
  });
}

/** Grava a resposta de um aviso em todas as máquinas de `pending`; as que recusarem saem num toast. */
export function saveAll(pending: readonly Server[], put: (server: Server) => Promise<unknown>): void {
  void Promise.allSettled(pending.map(put)).then((results) => {
    const failed = pending.filter((_, i) => results[i].status === 'rejected');
    if (failed.length) toast.erro(m.auto_report_save_failed({ machines: failed.map((s) => s.label).join(', ') }));
  });
}

/** O aviso da abertura do relatório automático; resolve quando a pessoa responde. */
export function askAutoReport(pending: readonly Server[]): Promise<void> {
  return new Promise((done) => {
    const answer = (value: boolean) => { done(); saveAll(pending, (server) => putAutoReportEm(server, value)); };
    Alert.alert(m.auto_report_question_title(), m.auto_report_question_body({ machines: pending.map((s) => s.label).join(', ') }), [
      { text: m.auto_report_no(), style: 'cancel', onPress: () => answer(false) },
      { text: m.auto_report_yes(), onPress: () => answer(true) },
    ]);
  });
}

/** Grava a escolha e, aceita na máquina ativa, já manda o retrato das preferências do aparelho. */
export async function saveTelemetryChoice(server: Server, value: boolean, scope: number | undefined) {
  const saved = await putTelemetry(server, value, scope);
  onTelemetrySaved(server, saved);
  return saved;
}

/** O aviso da abertura. Máquina ligada pelo padrão (`notice`) recebe o cartão informativo; as duas
 *  respostas dele gravam o aceite, o que marca o cartão como visto. As ainda sem resposta recebem a
 *  pergunta: só "Pode enviar" e "Não enviar" gravam. Fechar sem escolher não grava, e o aviso volta
 *  na próxima abertura. */
export async function askTelemetry(pending: readonly PendingTelemetry[]): Promise<void> {
  const open = pending.filter(({ shown }) => !shown.disabled_by);
  // O nome repetido em outro aviso também confunde: o endereço desambigua contra todas as máquinas.
  const labelsOf = (group: readonly PendingTelemetry[]) => group.map(({ server }) => pending.filter((item) => item.server.label === server.label).length > 1
    ? `${server.label} (${new URL(server.baseUrl).host})` : server.label);
  const save = (group: readonly PendingTelemetry[], labels: string[], value: boolean) => {
    void Promise.allSettled(group.map(({ server, shown }) => saveTelemetryChoice(server, value, shown.consent_scope))).then((results) => {
      const failed = labels.filter((_, i) => results[i].status === 'rejected');
      if (failed.length) toast.erro(m.auto_report_save_failed({ machines: failed.join(', ') }));
    });
  };
  const notice = open.filter(({ shown }) => shown.notice === true);
  if (notice.length) {
    const labels = labelsOf(notice);
    const { showTelemetryNotice } = await import('./TelemetryNotice');
    const choice = await showTelemetryNotice(labels.join(', '));
    if (choice) save(notice, labels, true);
    // Quem foi às Configurações não recebe outra pergunta por cima delas; as outras ficam para a próxima abertura.
    if (choice === 'settings') { openTelemetrySetting(notice[0].server); return; }
  }
  // Um aviso por texto: as máquinas da opção B primeiro, depois as anteriores a ela.
  for (const scope of [TELEMETRY_CONSENT_SCOPE, SETTINGS_CONSENT_SCOPE, undefined]) {
    const group = open.filter(({ shown }) => shown.notice !== true && shown.consent_scope === scope);
    if (!group.length) continue;
    const labels = labelsOf(group);
    await confirmTelemetry(labels.join(', '), scope, (value) => save(group, labels, value));
  }
}

/** A linha "Contagens anônimas de uso" da máquina, onde a pessoa desliga. */
export function openTelemetrySetting(server: Server): void {
  router.push({ pathname: '/config/maquina', params: { id: server.id, view: 'maintenance', focus: 'telemetry' } } as never);
}

/** Mesma explicação na abertura e no ajuste; fechar sem escolher não grava. */
export function confirmTelemetry(machines: string, scope: number | undefined, answer: (value: boolean) => void): Promise<void> {
  const body = scope === TELEMETRY_CONSENT_SCOPE ? m.telemetry_b_question_body({ machines })
    : scope === SETTINGS_CONSENT_SCOPE ? m.telemetry_question_body({ machines }) : m.telemetry_legacy_question_body({ machines });
  return new Promise((done) => {
    const show = () => Alert.alert(m.telemetry_question_title(), body, [
      { text: m.telemetry_what_is_sent(), onPress: () => { openTelemetryDoc(scope); show(); } },
      { text: m.telemetry_no(), style: 'cancel', onPress: () => { answer(false); done(); } },
      { text: m.telemetry_yes(), onPress: () => { answer(true); done(); } },
    ], { cancelable: true, onDismiss: () => done() });
    show();
  });
}
