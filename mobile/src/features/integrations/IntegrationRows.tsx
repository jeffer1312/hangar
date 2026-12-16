import { Linking, Pressable, Text, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { isUnknownIntegration } from '@hangar/core';
import type {
  IntegrationPreset,
  IntegrationStatus,
  IntegrationToolSummary,
  IntegrationView,
  IntegrationSetupGuide,
  PermissionPolicy,
  ToolAccess,
} from '@hangar/core';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { useSettingsColors, withAlpha } from '../config/colors';
import { haptic } from '../../ui/haptics';
import { IntegrationIcon } from './IntegrationIcon';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

export function integrationStatusLabel(status: IntegrationStatus): string {
  switch (status) {
    case 'ready': return m.integrations_status_ready();
    case 'auth_required': return m.integrations_status_auth_required();
    case 'auth_expired': return m.integrations_status_auth_expired();
    case 'disabled': return m.integrations_status_disabled();
    case 'error': return m.integrations_status_error();
  }
}

export function integrationStatusTone(status: IntegrationStatus): 'success' | 'error' | undefined {
  if (status === 'ready') return 'success';
  if (status === 'auth_expired' || status === 'error') return 'error';
  return undefined;
}

export function integrationPolicyLabel(policy: PermissionPolicy, short = false): string {
  switch (policy) {
    case 'read_free_ask_write':
      return short ? m.integrations_policy_read_free_ask_write_short() : m.integrations_policy_read_free_ask_write();
    case 'allow_all':
      return m.integrations_policy_allow_all();
    case 'read_only':
      return m.integrations_policy_read_only();
  }
}

export function integrationProjectsLabel(projects: string[]): string {
  return projects.length === 0 ? m.integrations_projects_all() : m.integrations_projects_count({ n: projects.length });
}

export function presetAuthLabel(preset: IntegrationPreset): string {
  switch (preset.auth_kind) {
    case 'none': return m.integrations_auth_none();
    case 'bearer': return m.integrations_auth_bearer();
    case 'oauth_dcr': return m.integrations_auth_oauth_dcr();
    case 'oauth_manual_client': return m.integrations_auth_oauth_manual();
    case 'oauth_dcr_or_bearer': return `${m.integrations_auth_oauth_dcr()} · ${m.integrations_auth_bearer()}`;
    case 'oauth_hangar_app': return m.integrations_auth_hangar_app();
    default: return m.integrations_unknown_kind();
  }
}

export function toolAccessLabel(access: ToolAccess): string {
  switch (access) {
    case 'read': return m.integrations_tool_access_read();
    case 'allowed_always': return m.integrations_tool_access_allowed_always();
    case 'ask_write': return m.integrations_tool_access_ask_write();
    case 'blocked': return m.integrations_tool_access_blocked();
  }
}

export function integrationTransportSummary(integration: IntegrationView): string {
  if (isUnknownIntegration(integration)) return m.integrations_unknown_kind();
  switch (integration.transport.kind) {
    // Google pelo app do Hangar: a conta (e-mail) diz mais que o endereço fixo do preset.
    case 'remote_http':
      return (integration.auth.kind === 'oauth_hangar_app' && integration.account_label) || integration.transport.url;
    case 'local_stdio': return integration.transport.command.join(' ');
    case 'builtin': return integration.account_label || m.integrations_transport_builtin();
  }
}

export function IntegrationPolicyRows({ value, onChange, disabled }: {
  value: PermissionPolicy;
  onChange: (p: PermissionPolicy) => void;
  disabled?: boolean;
}) {
  const options: PermissionPolicy[] = ['read_free_ask_write', 'allow_all', 'read_only'];
  return (
    <>
      {options.map((opt) => (
        <MachineRow
          key={opt}
          title={integrationPolicyLabel(opt)}
          selected={value === opt}
          disabled={disabled}
          onPress={() => {
            if (value !== opt) {
              haptic.selection();
              onChange(opt);
            }
          }}
        />
      ))}
    </>
  );
}

export function ConfiguredIntegrationRow({ integration, onPress }: {
  integration: IntegrationView;
  onPress: (item: IntegrationView) => void;
}) {
  const summary = [
    integration.id,
    integration.account_label,
    isUnknownIntegration(integration) ? m.integrations_unknown_kind() : null,
    integrationPolicyLabel(integration.policy, true),
    integrationProjectsLabel(integration.projects),
    integration.last_error,
  ].filter(Boolean).join(' · ');

  return (
    <MachineRow
      leading={(
        <IntegrationIcon
          brand={integration.brand}
          name={integration.name}
          local={integration.transport.kind === 'local_stdio'}
          status={integration.status}
        />
      )}
      title={integration.name}
      description={summary}
      value={integrationStatusLabel(integration.status)}
      valueTone={integrationStatusTone(integration.status)}
      onPress={() => onPress(integration)}
    />
  );
}

export function CatalogPresetRow({ preset, connectedCount, onPress }: {
  preset: IntegrationPreset;
  connectedCount: number;
  onPress: (preset: IntegrationPreset) => void;
}) {
  return (
    <MachineRow
      leading={<IntegrationIcon brand={preset.brand} name={preset.name} />}
      title={preset.name}
      description={`${presetAuthLabel(preset)} · ${preset.description}`}
      value={connectedCount > 0 ? m.integrations_add_account() : m.integrations_badge_official()}
      onPress={() => onPress(preset)}
    />
  );
}

/** Linha da tabela de ferramentas: nome, marca de leitura ou escrita, o acesso dela e a troca por ferramenta. */
export function ToolSummaryRow({ tool, policy, busy, onAllowAlways, onRevokeAlways }: {
  tool: IntegrationToolSummary;
  policy?: PermissionPolicy;
  busy?: boolean;
  onAllowAlways?: (name: string) => void;
  onRevokeAlways?: (name: string) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const accessTone = tool.effective_access === 'blocked'
    ? theme.tokens.status.error
    : tool.effective_access === 'read' || tool.effective_access === 'allowed_always'
      ? theme.tokens.status.success
      : theme.tokens.status.warning;
  const readOnly = tool.read_only_hint === true;
  const tagTone = readOnly ? c.muted : theme.tokens.status.warning;

  return (
    <View style={[styles.toolRow, { borderTopColor: c.border }]}>
      <View style={styles.toolInfo}>
        <Text style={[styles.toolName, { color: c.text }]} numberOfLines={1}>{tool.name}</Text>
        <View style={styles.toolMetaRow}>
          <Text style={[styles.tag, { color: tagTone, borderColor: withAlpha(tagTone, 0.4) }]}>
            {readOnly ? m.integrations_tool_read_only() : m.integrations_tool_write()}
          </Text>
          <Text style={[styles.toolMeta, { color: accessTone }]}>{toolAccessLabel(tool.effective_access)}</Text>
        </View>
        {tool.description ? <Text style={[styles.toolDesc, { color: c.muted }]} numberOfLines={2}>{tool.description}</Text> : null}
      </View>
      {tool.effective_access === 'ask_write' && onAllowAlways ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={`${m.integrations_tool_allow_always()} ${tool.name}`}
          accessibilityState={{ disabled: busy }}
          disabled={busy}
          onPress={() => onAllowAlways(tool.name)}
          style={({ pressed }) => [
            styles.allowBtn,
            {
              borderColor: c.borderStrong,
              backgroundColor: pressed ? c.hover : c.accentDim,
              opacity: busy ? 0.5 : 1,
            },
          ]}
        >
          <Text style={[styles.allowText, { color: c.accentText }]}>{m.integrations_tool_allow_always()}</Text>
        </Pressable>
      ) : tool.effective_access === 'allowed_always' && policy === 'read_free_ask_write' && onRevokeAlways ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={`${m.integrations_remove()} ${tool.name}`}
          accessibilityState={{ disabled: busy }}
          disabled={busy}
          onPress={() => onRevokeAlways(tool.name)}
          style={({ pressed }) => [
            styles.allowBtn,
            {
              borderColor: c.borderStrong,
              backgroundColor: pressed ? c.hover : 'transparent',
              opacity: busy ? 0.5 : 1,
            },
          ]}
        >
          <Text style={[styles.allowText, { color: theme.tokens.status.error }]}>{m.integrations_remove()}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

export function SetupGuideBlock({ guide }: { guide: IntegrationSetupGuide }) {
  // Link vindo do servidor (pode ser outra máquina): só página https.
  const docsUrl = guide.docs_url && /^https:\/\//i.test(guide.docs_url) ? guide.docs_url : null;
  const videoUrl = guide.video_url && /^https:\/\//i.test(guide.video_url) ? guide.video_url : null;
  const redirectUri = guide.redirect_uri;
  return (
    <MachineGroup>
      <MachineRow title={guide.title} description={guide.docs_hint ?? undefined} />
      {videoUrl ? (
        <MachineRow
          title={m.integrations_setup_video()}
          action
          onPress={() => {
            Linking.openURL(videoUrl).catch(() => toast.erro(m.integrations_open_failed()));
          }}
        />
      ) : null}
      {docsUrl ? (
        <MachineRow
          title={m.integrations_setup_open_docs()}
          action
          onPress={() => {
            Linking.openURL(docsUrl).catch(() => toast.erro(m.integrations_open_failed()));
          }}
        />
      ) : null}
      {guide.steps.map((step, idx) => (
        <MachineRow key={idx} title={`${idx + 1}. ${step}`} />
      ))}
      {redirectUri ? (
        <MachineRow
          title={redirectUri}
          description={m.integrations_setup_redirect()}
          value={m.integrations_copy()}
          onPress={() => {
            Clipboard.setStringAsync(redirectUri)
              .then(() => toast.ok(m.integrations_copied()))
              .catch(() => toast.erro(m.integrations_copy_failed()));
          }}
        />
      ) : null}
    </MachineGroup>
  );
}

const styles = StyleSheet.create((theme) => ({
  toolRow: {
    minHeight: 56,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
    borderTopWidth: 1,
  },
  toolInfo: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  toolName: { ...theme.type.mono, fontWeight: theme.base.weight.medium },
  toolMetaRow: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[2] },
  toolMeta: { fontSize: theme.base.text.xs },
  tag: { ...theme.type.caption, borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[1.5], overflow: 'hidden' },
  toolDesc: { fontSize: theme.base.text.xs, lineHeight: 18 },
  allowBtn: {
    minHeight: 44,
    paddingHorizontal: theme.base.space[3],
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
    alignItems: 'center',
    justifyContent: 'center',
  },
  allowText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
}));
