import { startTransition, useState } from 'react';
import type { View } from 'react-native';
import { useShallow } from 'zustand/react/shallow';
import { machineLabel, serverColor, tagHex, type PlacementSuggestion, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { isDemoUrl } from '../../net/demo';
import { useSessions } from '../../stores/sessions';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';
import { ChoiceSheet, useLeave } from './ChoiceSheet';
import { MACHINE_TRIP_MS } from './ChoiceStage';
import { MachineMenu, type MachineEntry } from './MachineMenu';

/** Cada máquina com a etiqueta dela (ícone, nome e cor), como na lista de sessões; valor estável, sem redesenhar a cada evento. */
export function useMachineEntries(machines: readonly Server[]): MachineEntry[] {
  const allTags = useSessions(useShallow((s) => machines.map((sv) => s.tags?.[sv.id] ?? null)));
  const offline = useSessions(useShallow((s) => machines.map((sv) => s.byServer.find((b) => b.server.id === sv.id)?.error === 'offline')));
  return machines.map((sv, i) => {
    const tags = allTags[i];
    const label = machineLabel(sv, tags);
    return { id: sv.id, label, server: sv.label.trim() && sv.label !== label ? sv.label : undefined, color: tagHex(tags?.machine?.color) ?? serverColor(sv.id),
      icon: tags?.machine ? MACHINE_ICON_NAME[tags.machine.icon] : 'Laptop',
      accounts: tags?.accounts, demo: isDemoUrl(`${sv.baseUrl}/`), offline: offline[i] ?? false };
  });
}

/** A folha de máquinas da conversa nova. Mora fora do formulário, que remonta quando a máquina muda. */
export function MachineSheet({ machines, shown, suggested, open, anchor, onPick, onClose }: {
  machines: Server[]; shown: string; suggested: PlacementSuggestion | null; open: boolean; anchor?: View | null; onPick: (id: string) => void; onClose: () => void;
}) {
  const leave = useLeave(open, onClose);
  return <ChoiceSheet open={open} anchor={anchor} label={m.native_new_chat_machine()} onClose={onClose}>
    <MachineChoices machines={machines} shown={shown} suggested={suggested} onPick={(id, same) => {
      // A troca remonta o formulário: fora da vez do toque, para a marca e o arco saírem na hora.
      startTransition(() => onPick(id));
      leave(same ? 0 : MACHINE_TRIP_MS);
    }} />
  </ChoiceSheet>;
}

function MachineChoices({ machines, shown, suggested, onPick }: { machines: Server[]; shown: string; suggested: PlacementSuggestion | null; onPick: (id: string, same: boolean) => void }) {
  const entries = useMachineEntries(machines);
  const [picked, setPicked] = useState<string | null>(null);
  const active = picked ?? shown;
  return <MachineMenu machines={entries} active={active} suggested={suggested} onPick={(id) => { setPicked(id); onPick(id, id === active); }} />;
}
