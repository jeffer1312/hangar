import { useLocalSearchParams } from 'expo-router';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../../src/features/config/Pagina';
import { NotePage } from '../../src/features/privateMemory/NotePage';
import { StateRow } from '../../src/features/privateMemory/pageParts';
import { placeParam } from '../../src/features/privateMemory/notesModel';

export default function MemoriaNote() {
  const params = useLocalSearchParams<{ place?: string; id?: string; name?: string; dir?: string; team?: string; server?: string }>();
  const place = placeParam(params.place);
  if (!place || !params.id) return <Pagina><StateRow error text={m.memory_page_place_unknown()} /></Pagina>;
  return <NotePage key={`${place}:${params.id}`} place={place} id={params.id} name={params.name || m.memory_page_place_unknown()}
    dir={params.dir || undefined} team={params.team === '1'} serverId={params.server || undefined} />;
}
