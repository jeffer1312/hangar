import { useCallback, useEffect, useState } from 'react';
import { Switch } from 'react-native';
import { assistantBetaMachine, discoverAssistant, errorText, putAssistantSettings, type AssistantPlace } from '@hangar/core';
import { SettingsRow } from '../config/SettingsRow';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import { useAssistantBeta } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** Assistente (Beta) nas Configurações: grava na máquina do Assistente (ou na ativa, sem nenhuma), que é quem roda as
 * rodadas. Ligar o Beta não liga o Assistente. */
export function AssistantBetaRow() {
  const servers = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  const beta = useAssistantBeta((s) => s.beta);
  const [target, setTarget] = useState<AssistantPlace | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');

  const load = useCallback(async () => {
    setBusy(true); setError('');
    try {
      const found = assistantBetaMachine(await discoverAssistant(servers), activeId);
      setTarget(found);
      useAssistantBeta.setState({ beta: found?.status.settings.beta === true });
    } catch (e) { setError(errorText(e)); }
    finally { setBusy(false); }
  }, [servers, activeId]);
  useEffect(() => { void load(); }, [load]);

  const toggle = async (on: boolean) => {
    if (!target || busy) return;
    setBusy(true); setError('');
    const { enabled, times, weekdays, model, budget_usd } = target.status.settings;
    try {
      const settings = await putAssistantSettings(target.server, { enabled, times, weekdays, model, budget_usd, beta: on });
      haptic.success();
      setTarget({ ...target, status: { ...target.status, settings } });
      useAssistantBeta.setState({ beta: settings.beta === true });
    } catch (e) { haptic.error(); setError(errorText(e)); }
    finally { setBusy(false); }
  };

  return (
    <SettingsRow icon="Sparkles" title={m.native_settings_assistant_beta()} description={error || m.native_settings_assistant_beta_hint()}
      right={<Switch value={beta} disabled={busy || !target} onValueChange={(v) => void toggle(v)}
        accessibilityLabel={m.native_settings_assistant_beta()} accessibilityHint={m.native_settings_assistant_beta_hint()} />} />
  );
}
