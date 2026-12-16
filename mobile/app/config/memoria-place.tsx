import { useLocalSearchParams } from 'expo-router';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../../src/features/config/Pagina';
import { PlaceNotes } from '../../src/features/privateMemory/PlaceNotes';
import { TeamPage } from '../../src/features/privateMemory/TeamPage';
import { StateRow } from '../../src/features/privateMemory/pageParts';
import { placeParam } from '../../src/features/privateMemory/notesModel';

export default function MemoriaPlace() {
  const params = useLocalSearchParams<{ place?: string; name?: string; dir?: string; team?: string }>();
  if (params.place === 'equipe') return <TeamPage />;
  const place = placeParam(params.place);
  if (!place) return <Pagina><StateRow error text={m.memory_page_place_unknown()} /></Pagina>;
  return <PlaceNotes key={place} place={place} name={params.name || m.memory_page_place_unknown()} dir={params.dir || undefined} team={params.team === '1'} />;
}
