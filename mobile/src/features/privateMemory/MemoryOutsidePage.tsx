import { useMemo, useRef, useState } from 'react';
import { DREAM_MORE_PAGE, dreamProjectsByNotes, intlLocale, isDreaming, sharedDreamNames, splitDreamProjects, tildePath, type DreamProject } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useDream, type Dream } from '../dream/useDream';
import { DreamReady, DreamStatusRow } from './DreamFields';
import { dreamLine, PayerSheet, ProjectRow } from './DreamProjectsBlock';
import { useSheet } from './MemorySheets';
import { MemoryScreen } from './MemoryTab';
import { Foot, Group, LinkRow, StateRow } from './pageParts';
import { useMemoryPage } from './useMemoryPage';
import { useProjectChanges } from './useProjectChanges';

const BLOCKS = ['places'] as const;

/** "Fora destas pastas": os projetos que as pastas escolhidas deixam de fora da lista; ligado, ele volta para ela. */
export function MemoryOutsidePage() {
  const d = useDream();
  return <MemoryScreen title={m.dream_folders_outside()}><DreamReady d={d}>{(_, status) => (status ? <Outside d={d} /> : <DreamStatusRow d={d} />)}</DreamReady></MemoryScreen>;
}

function Outside({ d }: { d: Dream }) {
  const { projects, change } = useProjectChanges(d);
  const { places } = useMemoryPage(d.dreamer, BLOCKS);
  const payer = useSheet<DreamProject>();
  const [shown, setShown] = useState(DREAM_MORE_PAGE);
  const shared = useMemo(() => sharedDreamNames(projects), [projects]);
  const notes = useMemo(() => new Map<string, number>(places.kind === 'ok' ? places.data.projects.map((x) => [`memory:${x.id}`, x.count] as const) : []), [places]);
  // A ordem fica a da primeira contagem: releitura muda o número da linha, não o lugar dela.
  const firstNotes = useRef<typeof notes | null>(null);
  if (places.kind === 'ok') firstNotes.current ??= notes;
  const order = firstNotes.current ?? notes;
  const list = useMemo(() => dreamProjectsByNotes(splitDreamProjects(projects).outside, order), [projects, order]);
  const locale = intlLocale();
  const running = isDreaming(d);
  const rest = list.length - shown;
  const paying = payer.value;
  // Sem a contagem das notas (memória desligada ou leitura que falhou), a linha diz o último sonho, como na lista principal.
  const line = (x: DreamProject) => {
    const count = notes.get(x.id);
    return x.last_error || count === undefined ? dreamLine(x) : count === 1 ? m.mobile_memory_notes_one() : m.mobile_memory_notes_many({ n: count.toLocaleString(locale) });
  };
  return <>
    {running ? <Foot>{m.mobile_memory_dream_running_note()}</Foot> : null}
    {list.length ? <Group plain>
      {list.slice(0, shown).map((x) => <ProjectRow key={x.id} project={x} path={shared.has(x.name) && x.path ? tildePath(x.path) : ''} line={line(x)}
        error={!!x.last_error} locked={running} onPay={() => payer.show(x)} onEnabled={(enabled) => change([x.id], { enabled })} />)}
      {rest > 0 ? <LinkRow label={m.mobile_memory_dream_more({ n: rest })} onPress={() => setShown((n) => n + DREAM_MORE_PAGE)} /> : null}
    </Group> : <StateRow text={m.dream_folders_outside_empty()} />}
    {list.length ? <Foot>{m.dream_folders_outside_foot()}</Foot> : null}
    {paying ? <PayerSheet sheet={payer} title={paying.name} mode={projects.find((x) => x.id === paying.id)?.mode ?? null}
      onPick={(mode) => change([paying.id], { mode })} /> : null}
  </>;
}
