import { useRouter } from 'expo-router';
import { useMemory } from './MemoryModel';
import { MemoryFilesBlock } from './MemoryFilesBlock';
import { MemoryPlacesBlock, type PlaceTarget } from './MemoryPlacesBlock';
import { MemoryStatsBlock } from './MemoryStatsBlock';
import { MemoryTab } from './MemoryTab';
import { MemoryTransferBlock } from './MemoryTransferBlock';

/** Notas: os números da semana, o que a memória guardou, trazer e levar e onde ficam os arquivos. */
export function MemoryNotesTab() {
  const router = useRouter();
  const { server, page, places } = useMemory();
  const open = ({ place, name, dir, team }: PlaceTarget) => router.push({ pathname: '/config/memoria-place',
    params: { place, name, ...(dir ? { dir } : {}), ...(team ? { team: '1' } : {}) } } as never);
  const storageDir = places?.storage_dir ?? (page.config.kind === 'ok' ? page.config.data.effective_storage_dir : undefined);
  return (
    <MemoryTab>
      <MemoryStatsBlock stats={page.stats} onRetry={page.reloadData} />
      <MemoryPlacesBlock places={page.places} onRetry={page.reloadData} onOpen={open} />
      {server && places ? <MemoryTransferBlock server={server} places={places} onChanged={page.reloadData} /> : null}
      {storageDir ? <MemoryFilesBlock dir={storageDir} /> : null}
    </MemoryTab>
  );
}
