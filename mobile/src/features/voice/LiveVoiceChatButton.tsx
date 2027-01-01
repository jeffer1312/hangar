import { useContext, useEffect } from 'react';
import { useIsFocused } from 'expo-router';
import { liveVoiceOffered } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useRouteBase } from '../../net/routeBase';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { TourAnchor } from '../tour/TourAnchor';
import { LiveVoiceButton } from './LiveVoiceButton';
import { useLiveVoice } from './liveVoiceStore';
import { orbAway, useVoiceOrb } from './voiceOrbStore';

/** `tourId`: a dica da escolha de quem fala, só onde o servidor a oferece. */
export function LiveVoiceChatButton({ serverId, name = '', tourId }: { serverId: string; name?: string; tourId?: string }) {
  const server = useServers(state => state.servers.find(item => item.id === serverId));
  // A rota ativa pode trocar (externa → rede local) sem mudar `server.baseUrl`; sem acompanhar, um erro inicial fica preso em "Falha".
  const routeBase = useRouteBase(server);
  // Campos soltos: a vista inteira muda a cada nível de áudio (10 por segundo).
  const phase = useLiveVoice(state => state.view.phase);
  const muted = useLiveVoice(state => state.view.muted);
  const failed = useLiveVoice(state => !!state.view.error);
  const entry = useLiveVoice(state => state.settingsByServer[serverId]);
  // Com a orbe fora dele, o botão é um lugar vazio: a dica não aponta para lá.
  const away = useVoiceOrb(orbAway);
  const paused = useContext(WorkingMarkPaused);
  // Tela empilhada por cima mantém a conversa montada: as barras param com ela escondida.
  const focused = useIsFocused();
  const eligible = !!server && !server.invite && !server.inviteEnded && !server.removed;
  const hasCall = phase === 'connecting' || phase === 'live' || failed;
  const settings = entry && server && entry.server.token === server.token && entry.server.baseUrl === server.baseUrl ? entry.view : null;

  useEffect(() => {
    if (!eligible) return;
    // A captura é desta conversa, não da máquina que ficou selecionada na lista.
    const current = useServers.getState().servers.find(item => item.id === serverId);
    if (current) void useLiveVoice.getState().loadSettings(current);
  }, [serverId, server?.token, server?.baseUrl, routeBase, eligible]);

  const visible = hasCall || eligible && (!settings?.reply || liveVoiceOffered(settings.reply) || !!settings.error);
  const button = <WorkingMarkPaused.Provider value={paused || !focused}>
    <LiveVoiceButton phase={hasCall ? phase : 'idle'} muted={hasCall && muted} error={failed || !!settings?.error}
      visible={visible} onPress={() => useLiveVoice.getState().openFor(serverId, name)} />
  </WorkingMarkPaused.Provider>;
  return tourId ? <TourAnchor id={visible && !away && settings?.reply?.providers ? tourId : null}>{button}</TourAnchor> : button;
}
