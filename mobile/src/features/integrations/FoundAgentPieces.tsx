import { memo } from 'react';
import { Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { agentMcpSourcesSummary, canAddAgentMcpServer, type AgentMcpServer, type AgentMcpValue } from '@hangar/core';
import { MachineRow } from '../machines/MachineRows';
import { useSettingsColors } from '../config/colors';
import { IntegrationIcon } from './IntegrationIcon';
import * as m from '@hangar/core/src/paraglide/messages';

// Peças dos MCPs achados nos agentes sem toast nem área de transferência: a tela e a miniatura da novidade usam as mesmas.

// Só props estáveis: a releitura devolve o mesmo objeto do servidor que não mudou.
export const FoundAgentServerRow = memo(function FoundAgentServerRow({ server, onAdd }: {
  server: AgentMcpServer;
  onAdd: (server: AgentMcpServer) => void;
}) {
  const addable = canAddAgentMcpServer(server);
  const transport = server.transport?.kind === 'local_stdio'
    ? m.integrations_found_kind_stdio()
    : server.transport?.kind === 'remote_http' ? m.integrations_found_kind_http() : null;
  return (
    <MachineRow
      leading={<IntegrationIcon name={server.name} local={server.transport?.kind === 'local_stdio'} />}
      title={server.name}
      description={[agentMcpSourcesSummary(server), transport].filter(Boolean).join(' · ')}
      value={server.added_as
        ? m.integrations_found_added_short()
        : addable ? m.integrations_found_add() : m.integrations_found_unsupported()}
      valueTone={addable ? 'accent' : undefined}
      disabled={!addable}
      onPress={addable ? () => onAdd(server) : undefined}
    />
  );
});

/** Uma variável ou cabeçalho achado: o nome como rótulo; o valor a digitar de novo chega vazio e avisado. */
export function ImportedValueField({
  entry,
  disabled,
  onChangeText,
}: {
  entry: AgentMcpValue;
  disabled: boolean;
  onChangeText: (value: string) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return (
    <View style={[styles.importedField, { borderTopColor: c.border }]}>
      <Text style={[styles.importedName, { color: c.muted }]}>{entry.name}</Text>
      <TextInput
        value={entry.value}
        onChangeText={onChangeText}
        editable={!disabled}
        secureTextEntry={entry.to_enter}
        autoCapitalize="none"
        autoCorrect={false}
        autoComplete="off"
        textContentType="none"
        accessibilityLabel={entry.name}
        placeholderTextColor={c.faint}
        style={[styles.importedInput, { color: c.text }]}
      />
      {entry.to_enter && !entry.value ? (
        <Text style={[styles.importedHint, { color: theme.tokens.status.warning }]}>{m.integrations_found_enter_again()}</Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  importedField: {
    minHeight: 56,
    gap: theme.base.space[0.5],
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2],
    borderTopWidth: 1,
  },
  importedName: { fontSize: theme.base.text.xs, lineHeight: 19 },
  importedInput: { minHeight: 44, fontSize: theme.base.text.base, paddingVertical: theme.base.space[2] },
  importedHint: { fontSize: theme.base.text.xs, lineHeight: 18 },
}));
