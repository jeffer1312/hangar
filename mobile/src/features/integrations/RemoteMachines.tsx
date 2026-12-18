import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  copyRecordText,
  hasLoginCopy,
  remoteIntegrationPill,
  remoteMachineStatusText,
  shareIncludes,
  toggleShare,
  type IntegrationShare,
  type IntegrationView,
  type RemoteIntegration,
  type RemoteMachine,
  type RemotePillTone,
} from '@hangar/core';
import { Toggle, usePalette } from '../assistant/AssistantPageParts';
import { InfoNotice } from '../config/InfoNotice';
import { withAlpha } from '../config/colors';
import { Notice } from '../machines/parts';
import { TourAnchor } from '../tour/TourAnchor';
import { IntegrationIcon } from './IntegrationIcon';
import { ActionButton, Card, Divider, Dot, SectionHead } from './IntegrationPageParts';
import * as m from '@hangar/core/src/paraglide/messages';

// Integrações entre máquinas: a seção das que moram em outra máquina e o bloco "Outras máquinas" do detalhe.

/** Chave de "Usar daqui" (C3b) e de ocupado das ações de uma integração remota. */
export const remoteKey = (machine: Pick<RemoteMachine, 'server_id'>, item: Pick<RemoteIntegration, 'id'>) =>
  `${item.id}@${machine.server_id}`;

function Pill({ text, tone }: { text: string; tone: RemotePillTone }) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const color = tone === 'ok' ? p.ok : tone === 'warning' ? theme.tokens.status.warning : tone === 'danger' ? p.danger : p.sub;
  return (
    <View style={[styles.pill, { backgroundColor: withAlpha(color, 0.12), borderColor: withAlpha(color, 0.3) }]}>
      <Text style={[styles.pillText, { color }]} numberOfLines={1}>{text}</Text>
    </View>
  );
}

/**
 * "Em outras máquinas": um cartão por máquina com o que ela repassa a esta. Sem outra máquina, a seção some; a
 * falha de leitura fica aqui e não derruba a página. `tour` falso: a mesma seção na animação da novidade, sem a dica.
 */
export function RemoteSection({ machines, error, busyKey, onRetry, onUse, onCopyHere, tour = true }: {
  machines: RemoteMachine[] | null;
  error: string;
  busyKey: string | null;
  onRetry: () => void;
  onUse: (machine: RemoteMachine, item: RemoteIntegration, use: boolean) => void;
  onCopyHere: (machine: RemoteMachine, item: RemoteIntegration) => void;
  tour?: boolean;
}) {
  // Releitura que falhou continua à vista mesmo depois de uma leitura sem máquinas.
  if (machines && machines.length === 0 && !error) return null;
  return (
    <>
      <SectionHead title={m.integrations_remote_heading()} hint={m.integrations_remote_hint()} />
      {error ? (
        <Card compact>
          <Notice text={error} error />
          <View style={styles.buttons}>
            <ActionButton label={m.integrations_retry()} onPress={onRetry} />
          </View>
        </Card>
      ) : !machines ? <InfoNotice text={m.integrations_remote_loading()} /> : null}
      {machines?.map((machine, i) => {
        const card = <RemoteMachineCard key={machine.server_id} machine={machine} busyKey={busyKey} onUse={onUse} onCopyHere={onCopyHere} />;
        // A dica aponta a primeira máquina: a seção só existe com outra máquina listada.
        return i === 0 && tour ? <TourAnchor key={machine.server_id} id="settings-integrations-remote">{card}</TourAnchor> : card;
      })}
    </>
  );
}

function RemoteMachineCard({ machine, busyKey, onUse, onCopyHere }: {
  machine: RemoteMachine;
  busyKey: string | null;
  onUse: (machine: RemoteMachine, item: RemoteIntegration, use: boolean) => void;
  onCopyHere: (machine: RemoteMachine, item: RemoteIntegration) => void;
}) {
  const p = usePalette();
  const n = machine.integrations.length;
  return (
    <Card>
      <View style={styles.head}>
        <Dot color={machine.online ? p.ok : p.ter} />
        <View style={styles.texts}>
          <Text style={[styles.name, { color: p.ink }]} numberOfLines={1} accessibilityRole="header">{machine.name}</Text>
          <Text style={[styles.meta, { color: machine.online && !machine.outdated ? p.sub : p.ter }]} numberOfLines={1}>
            {remoteMachineStatusText(machine)}
          </Text>
        </View>
        {n > 0 ? <Pill text={n === 1 ? m.integrations_remote_count_one() : m.integrations_remote_count_other({ n })} tone="neutral" /> : null}
      </View>
      {machine.outdated ? <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_remote_outdated_hint({ machine: machine.name })}</Text> : null}
      {n === 0 ? <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_remote_none_shared()}</Text> : null}
      {machine.integrations.map((item) => {
        const key = remoteKey(machine, item);
        const pill = remoteIntegrationPill(machine, item);
        const copying = busyKey === `copy:${key}`;
        return (
          <View key={item.id} style={styles.item}>
            <Divider />
            <View style={styles.itemTop}>
              <IntegrationIcon brand={item.brand} name={item.name} />
              <View style={styles.texts}>
                <Text style={[styles.itemName, { color: p.ink }]} numberOfLines={1}>{item.name}</Text>
                {item.account_label ? <Text style={[styles.meta, { color: p.sub }]} numberOfLines={1}>{item.account_label}</Text> : null}
              </View>
              <Toggle value={!item.hidden_here} label={`${m.integrations_remote_use_here()} ${item.name}`} disabled={busyKey !== null}
                onChange={(use) => onUse(machine, item, use)} />
            </View>
            <View style={[styles.buttons, styles.between]}>
              <Pill text={pill.text} tone={pill.tone} />
              <ActionButton kind="ghost" label={copying ? m.integrations_remote_copying() : m.integrations_remote_copy_here()}
                a11yLabel={`${m.integrations_remote_copy_here()} ${item.name}`} busy={copying}
                disabled={!machine.online || machine.outdated || busyKey !== null} onPress={() => onCopyHere(machine, item)} />
            </View>
          </View>
        );
      })}
      {!machine.online && n > 0 ? <Text style={[styles.caption, { color: p.ter }]}>{m.integrations_remote_copy_here_offline()}</Text> : null}
    </Card>
  );
}

/** Texto da máquina no bloco do detalhe: cópia, servidor antigo, ou ligada/desligada com e sem repasse. */
function shareLine(view: IntegrationView, machine: RemoteMachine): string {
  if (hasLoginCopy(view, machine.server_id)) return m.integrations_copy_to_has_copy();
  if (machine.outdated) return m.integrations_share_outdated();
  const on = shareIncludes(view.share, machine.server_id);
  if (machine.online) return on ? m.integrations_share_online_on() : m.integrations_share_online_off();
  return on ? m.integrations_share_offline_on() : m.integrations_share_offline_off();
}

/**
 * "Outras máquinas" no detalhe de uma integração daqui: o repasse por máquina, a cópia em fila ou que falhou e o
 * "Copiar para…". Quem já tem cópia não ganha chave: o repasse nunca duplica o mesmo login.
 */
export function OtherMachinesCard({ view, machines, error, busy, onRetry, onShare, onCopyTo }: {
  view: IntegrationView;
  machines: RemoteMachine[] | null;
  error: string;
  busy: boolean;
  onRetry: () => void;
  onShare: (share: IntegrationShare) => void;
  onCopyTo: () => void;
}) {
  const p = usePalette();
  // Máquina com cópia não usa repasse; contá-la impediria o "todas" de voltar.
  const known = (machines ?? []).map((machine) => machine.server_id).filter((id) => !hasLoginCopy(view, id));
  const names = new Map((machines ?? []).map((machine) => [machine.server_id, machine.name]));
  const records = (view.copies ?? []).flatMap((record) => {
    const text = copyRecordText(record, names.get(record.server_id) ?? record.server_id, view.id);
    return text ? [{ key: record.server_id, text, queued: record.status === 'queued' }] : [];
  });
  return (
    <Card>
      <Text style={[styles.blockTitle, { color: p.ink }]} accessibilityRole="header">{m.integrations_share_heading()}</Text>
      <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_share_hint({ name: view.name })}</Text>
      {!machines ? (
        error ? (
          <>
            <Notice text={error} error />
            <View style={styles.buttons}>
              <ActionButton label={m.integrations_retry()} onPress={onRetry} />
            </View>
          </>
        ) : <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_remote_loading()}</Text>
      ) : machines.length === 0 ? (
        <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_share_no_machines()}</Text>
      ) : machines.map((machine) => (
        <View key={machine.server_id} style={styles.line}>
          <View style={styles.texts}>
            <Text style={[styles.lineTitle, { color: p.ink }]} numberOfLines={1}>{machine.name}</Text>
            <Text style={[styles.meta, { color: p.sub }]}>{shareLine(view, machine)}</Text>
          </View>
          {hasLoginCopy(view, machine.server_id) ? null : (
            <Toggle value={shareIncludes(view.share, machine.server_id)} label={m.integrations_share_toggle({ machine: machine.name })}
              disabled={busy} onChange={(on) => onShare(toggleShare(view.share, machine.server_id, on, known))} />
          )}
        </View>
      ))}
      {records.map((record) => (
        <Text key={record.key} style={[styles.meta, { color: record.queued ? p.sub : p.danger }]}>{record.text}</Text>
      ))}
      <Divider />
      <View style={styles.line}>
        <View style={styles.texts}>
          <Text style={[styles.lineTitle, { color: p.ink }]}>{m.integrations_copies_title()}</Text>
          <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_copies_hint()}</Text>
        </View>
        <ActionButton label={m.integrations_copy_to()} disabled={busy || !machines?.length} onPress={onCopyTo} />
      </View>
    </Card>
  );
}

const styles = StyleSheet.create((theme) => ({
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  meta: { ...theme.type.meta },
  caption: { ...theme.type.caption },
  item: { gap: theme.base.space[2] },
  itemTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  itemName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  buttons: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  between: { justifyContent: 'space-between' },
  pill: { flexShrink: 1, borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
  pillText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  blockTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  line: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[3] },
  lineTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
}));
