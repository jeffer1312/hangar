import { useCallback, useMemo, useState } from 'react';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { memoryTeamOwner, type TeamBinding, type TeamRequest } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../../src/features/config/Pagina';
import { DecisionPanel } from '../../src/features/privateMemory/DecisionPanel';
import { StateRow } from '../../src/features/privateMemory/pageParts';
import { useMemoryServer } from '../../src/features/privateMemory/useMemoryPage';
import { teamFailure } from '../../src/features/privateMemory/notesModel';
import { toast } from '../../src/ui/Toast';

// A equipe de um projeto pela página do dono: criar, entrar, quem vê e o que cada um pode, com o painel que já existia.
export default function MemoriaTeamAccess() {
  const router = useRouter();
  const { project, name } = useLocalSearchParams<{ project?: string; name?: string }>();
  const server = useMemoryServer();
  const [busy, setBusy] = useState(false);
  const api = useMemo(() => (server && project ? {
    team: (request: TeamRequest, binding: TeamBinding | null) => memoryTeamOwner(server).run(project, request, binding),
  } : null), [server, project]);
  const request = useCallback(async (action: () => Promise<void>) => {
    setBusy(true);
    try { await action(); } catch (e) { toast.erro(teamFailure(e)); } finally { setBusy(false); }
  }, []);
  return <Pagina>
    <Stack.Screen options={{ title: name || m.mobile_memory_team() }} />
    {api ? <DecisionPanel key={project} api={api} busy={busy} request={request} onBack={() => router.back()} seed={null} />
      : <StateRow error text={m.memory_page_place_unknown()} />}
  </Pagina>;
}
