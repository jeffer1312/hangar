import { useEffect, useRef, useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import {
  copyIntegration,
  copyResultOk,
  copyResultText,
  hasLoginCopy,
  integrationIsLocalOnly,
  integrationRotatesToken,
  type IntegrationCopyResult,
  type IntegrationView,
  type RemoteMachine,
  type Server,
} from '@hangar/core';
import { usePalette } from '../assistant/AssistantPageParts';
import { CheckRow } from '../config/CheckRow';
import { InfoNotice } from '../config/InfoNotice';
import { MachineSheet, Notice } from '../machines/parts';
import { ActionButton } from './IntegrationPageParts';
import { integrationErrorText } from './errors';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

/**
 * "Copiar para…": marca as máquinas e manda a configuração com o mesmo login. A desligada fica na fila; a antiga e a
 * que já tem cópia não se marcam. O resultado de cada máquina fica na folha.
 */
export function CopyToSheet({ server, integration, machines, onClose, onCopied }: {
  server: Server;
  integration: IntegrationView;
  machines: RemoteMachine[];
  onClose: () => void;
  onCopied: () => void;
}) {
  const p = usePalette();
  const [picked, setPicked] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [results, setResults] = useState<IntegrationCopyResult[] | null>(null);
  const [error, setError] = useState('');
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const localOnly = integrationIsLocalOnly(integration);
  const names = new Map(machines.map((machine) => [machine.server_id, machine.name]));

  const toggle = (serverId: string) =>
    setPicked((cur) => (cur.includes(serverId) ? cur.filter((id) => id !== serverId) : [...cur, serverId]));

  const submit = async () => {
    if (busy || picked.length === 0) return;
    setBusy(true);
    setError('');
    setResults(null);
    try {
      const res = await copyIntegration(server, integration.id, picked);
      if (!alive.current) return;
      setResults(res);
      setPicked([]);
      const texts = res.map((r) => copyResultText(r, names.get(r.server_id) ?? r.server_id, integration.id));
      if (res.length > 0 && res.every(copyResultOk)) toast.ok(texts.join(' · '));
      else haptic.error();
      onCopied();
    } catch (e) {
      if (!alive.current) return;
      setError(integrationErrorText(e));
      haptic.error();
    } finally {
      if (alive.current) setBusy(false);
    }
  };

  return (
    <MachineSheet title={m.integrations_copy_to_title({ name: integration.name })} onClose={onClose}>
      <Text style={[styles.body, { color: p.sub }]}>{m.integrations_copy_to_body()}</Text>
      {localOnly ? <InfoNotice text={m.integrations_copy_to_local_only()} /> : null}
      {machines.length === 0 ? (
        <InfoNotice text={m.integrations_copy_to_no_machines()} />
      ) : (
        <View style={[styles.list, { borderColor: p.line, backgroundColor: p.s1 }]}>
          <View style={styles.listInner}>
            {machines.map((machine) => {
              const copied = hasLoginCopy(integration, machine.server_id);
              const meta = copied ? m.integrations_copy_to_has_copy()
                : machine.outdated ? m.integrations_copy_to_outdated()
                  : machine.online ? m.integrations_copy_to_online() : m.integrations_copy_to_offline();
              return (
                <CheckRow key={machine.server_id} title={machine.name} description={meta} dot={machine.online ? 'on' : 'off'}
                  checked={picked.includes(machine.server_id)} disabled={busy || localOnly || copied || machine.outdated}
                  onToggle={() => toggle(machine.server_id)} />
              );
            })}
          </View>
        </View>
      )}
      {integrationRotatesToken(integration) ? <InfoNotice text={m.integrations_copy_to_rotating({ name: integration.name })} /> : null}
      {results?.map((r) => (
        <Notice key={r.server_id} text={copyResultText(r, names.get(r.server_id) ?? r.server_id, integration.id)} error={!copyResultOk(r)} />
      ))}
      <Notice text={error} error />
      <View style={styles.buttons}>
        <ActionButton label={m.integrations_cancel()} onPress={onClose} />
        <ActionButton kind="primary" label={m.integrations_copy_to_submit()} busy={busy}
          disabled={picked.length === 0 || localOnly} onPress={() => void submit()} />
      </View>
    </MachineSheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { ...theme.type.meta },
  list: { borderWidth: 1, borderRadius: theme.base.radius.lg, overflow: 'hidden' },
  // A primeira linha traz o fio de cima: sobe 1 para não dobrar com a borda.
  listInner: { marginTop: -1 },
  buttons: { flexDirection: 'row', justifyContent: 'flex-end', flexWrap: 'wrap', gap: theme.base.space[2] },
}));
