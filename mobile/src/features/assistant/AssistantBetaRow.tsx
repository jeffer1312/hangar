import { useCallback, useEffect, useState } from 'react';
import { Switch } from 'react-native';
import { assistantBetaMachine, discoverAssistant, errorText, putAssistantBeta, type AssistantPlace } from '@hangar/core';
import { SettingsRow } from '../config/SettingsRow';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import { refreshAssistantBeta, useAssistantBeta } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** Assistente (Beta) nas Configurações: grava só o Beta na máquina do Assistente (a ligada, mesmo fora do Beta; sem
 * nenhuma, a ativa), que é quem roda as rodadas. Ligar o Beta não liga um Assistente desligado. */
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
      const discovery = await discoverAssistant(servers);
      const found = assistantBetaMachine(discovery, activeId);
      setTarget(found);
      useAssistantBeta.setState({ beta: found?.status.settings.beta === true, owner: discovery.owner?.server.id ?? null });
    } catch (e) { setError(errorText(e)); }
    finally { setBusy(false); }
  }, [servers, activeId]);
  useEffect(() => { void load(); }, [load]);

  const toggle = async (on: boolean) => {
    if (!target || busy) return;
    setBusy(true); setError('');
    try {
      const status = await putAssistantBeta(target.server, on);
      haptic.success();
      setTarget({ ...target, status });
      useAssistantBeta.setState({ beta: status.settings.beta === true });
      // Ligar o Beta pode ter feito desta a dona: a contagem do botão segue ela.
      void refreshAssistantBeta(servers, activeId);
    } catch (e) { haptic.error(); setError(errorText(e)); }
    finally { setBusy(false); }
  };

  return (
    <SettingsRow icon="Sparkles" title={m.native_settings_assistant_beta()} description={error || m.native_settings_assistant_beta_hint()}
      right={<Switch value={beta} disabled={busy || !target} onValueChange={(v) => void toggle(v)}
        accessibilityLabel={m.native_settings_assistant_beta()} accessibilityHint={m.native_settings_assistant_beta_hint()} />} />
  );
}
