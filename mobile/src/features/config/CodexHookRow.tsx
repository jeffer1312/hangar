import { Switch, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { CodexHook } from '@hangar/core';
import { useSettingsColors } from './colors';
import * as m from '@hangar/core/src/paraglide/messages';

const MOMENT: Record<string, () => string> = {
  PreToolUse: m.harness_codex_hook_before_tool, PostToolUse: m.harness_codex_hook_after_tool, Stop: m.harness_codex_hook_turn_end,
  SessionStart: m.harness_codex_hook_session_start, UserPromptSubmit: m.harness_codex_hook_prompt,
};
const REASON: Record<string, () => string> = {
  event: m.harness_codex_hook_no_event, tool: m.harness_codex_hook_no_tool, type: m.harness_codex_hook_no_type,
};

/** Um hook pessoal do Claude: nome, quando roda, por que o Codex não o roda e o interruptor. */
export function CodexHookRow({ hook, busy, onChange }: { hook: CodexHook; busy: boolean; onChange: (on: boolean) => void }) {
  const c = useSettingsColors();
  const event = MOMENT[hook.event]?.() ?? hook.event;
  const when = hook.matcher && hook.matcher !== '*' ? `${event} · ${hook.matcher.replace(/\|/g, ', ')}` : event;
  const reason = hook.reason ? REASON[hook.reason]?.() ?? m.harness_codex_hook_no_event() : '';
  return (
    <View style={[styles.row, { borderTopColor: c.border }]}>
      <View style={styles.text}>
        <Text style={[styles.name, { color: c.text }]}>{hook.name}</Text>
        <Text style={[styles.small, { color: c.muted }]}>{when}</Text>
        {reason ? <Text style={[styles.small, { color: c.muted }]}>{reason}</Text> : null}
      </View>
      {/* O ligado que o Codex não roda ainda pode ser desligado. */}
      <Switch value={hook.enabled} disabled={busy || (!!reason && !hook.enabled)} onValueChange={onChange} accessibilityLabel={hook.name}
        accessibilityHint={reason || undefined} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[2], borderTopWidth: 1, minHeight: 44 },
  text: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs },
}));
