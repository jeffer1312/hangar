import { useEffect } from 'react';
import { AppState } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import type { AccountDevice } from '@hangar/core';
import { createForegroundReturnTracker } from '../../net/foregroundTracker';
import { useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { notify } from '../../ui/notify';
import { toast } from '../../ui/Toast';
import { markNoticeSeen, newDeviceNotices, noticeSeen, since, useConnect } from './connectStore';
import * as m from '@hangar/core/src/paraglide/messages';

const READ_EVERY_MS = 60_000;

/** Ao abrir o app, ao voltar a ele e a cada minuto com ele aberto, relê a conta: os computadores que faltam entram, e quem entrou sozinho nela vira aviso. */
export function ConnectWatch() {
  const { theme } = useUnistyles();
  const { success, error: danger } = theme.tokens.status;
  const listReady = useServers((s) => s.ready && s.vaultReadable);

  useEffect(() => {
    if (!listReady) return;
    const sync = () => { void useConnect.getState().syncAccount(); };
    sync();
    const tracker = createForegroundReturnTracker(AppState.currentState);
    const sub = AppState.addEventListener('change', (state) => { if (tracker.onChange(state).returnedFromBackground) sync(); });
    // O aviso de computador ligado só vem com algum servidor em falha: sem a volta, o novo esperaria reabrir o app.
    const timer = setInterval(() => { if (AppState.currentState === 'active') sync(); }, READ_EVERY_MS);
    return () => { sub.remove(); clearInterval(timer); };
  }, [listReady]);

  useEffect(() => {
    // Avisos na tela, pela chave deles.
    const shown = new Map<string, string | number>();
    const deny = async (key: string, row: AccountDevice) => {
      const id = shown.get(key);
      if (id !== undefined) toast.dismiss(id);
      try {
        await useConnect.getState().denyDevice(row.device_id);
        toast.ok(m.connect_not_me_done({ name: row.name }));
      } catch (error) {
        toast.erro((error as Error).message);
        // Ele continua na conta: o aviso volta.
        shown.delete(key);
        show();
      }
    };
    const show = () => {
      const { account, device, devices } = useConnect.getState();
      const notices = account ? newDeviceNotices(devices.rows, device?.id, (key) => noticeSeen(account, key)) : [];
      for (const [key, id] of shown) {
        if (notices.some((notice) => notice.key === key)) continue;
        toast.dismiss(id);
        shown.delete(key);
      }
      if (!account) return;
      for (const { key, row } of notices) {
        if (shown.has(key)) continue;
        shown.set(key, notify(m.connect_new_device_notice({ name: row.name }), [since(row.created_at), row.city].filter(Boolean).join(' · '),
          { label: m.connect_not_me(), onPress: () => { void deny(key, row); } },
          { icon: <Icon name={row.kind === 'machine' ? 'Monitor' : 'Smartphone'} size={20} color={success} />, actionColor: danger,
            onDismiss: () => { markNoticeSeen(account, key); shown.delete(key); } }));
      }
    };
    show();
    const unsubscribe = useConnect.subscribe((state, prev) => {
      if (state.devices !== prev.devices || state.device !== prev.device || state.account !== prev.account) show();
    });
    return () => { unsubscribe(); for (const id of shown.values()) toast.dismiss(id); };
  }, [success, danger]);
  return null;
}
