import { useEffect } from 'react';
import { shallow } from 'zustand/shallow';
import { pairAccessNotices, type AggSession, type PairAccessNotice, type PairAccessSnapshot } from '@hangar/core';
import { useSessions } from '../../stores/sessions';
import { toast } from '../../ui/Toast';
import { notify } from '../../ui/notify';
import { openSession } from '../worktrees/worktreeUi';
import * as m from '@hangar/core/src/paraglide/messages';

const pairRows = (rows: AggSession[]) => rows.filter((r) => r.outside || r.pair_externals || r.pair_external);

function announce(n: PairAccessNotice): void {
  if (n.kind === 'requested') {
    notify(m.pair_access_request_toast(), m.pair_access_request_title({ dono: n.owner }),
      { label: m.native_open(), onPress: () => openSession(n.serverId, n.name) });
  } else if (n.kind === 'granted') {
    toast.notice(m.pair_access_granted({ dono: n.owner }), m.pair_access_granted_body({ sessao: n.name }));
  } else if (n.kind === 'declined') {
    toast.notice(m.pair_access_declined({ dono: n.owner }), m.pair_access_declined_body());
  } else {
    toast.notice(m.pair_access_lowered({ dono: n.owner }), m.pair_access_lowered_body({ sessao: n.name }));
  }
}

/** Avisa as trocas de acesso do par em qualquer tela; a lista que chega primeiro só vira referência. */
export function PairAccessNotices() {
  useEffect(() => {
    let rows = pairRows(useSessions.getState().rows);
    let snapshot: PairAccessSnapshot = pairAccessNotices(null, rows).snapshot;
    return useSessions.subscribe((state, prev) => {
      if (state.rows === prev.rows) return;
      const next = pairRows(state.rows);
      if (shallow(next, rows)) return;
      rows = next;
      const r = pairAccessNotices(snapshot, rows);
      snapshot = r.snapshot;
      r.notices.forEach(announce);
    });
  }, []);
  return null;
}
