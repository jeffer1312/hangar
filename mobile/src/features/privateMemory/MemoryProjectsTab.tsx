import { DreamReady } from './DreamFields';
import { DreamProjectsBlock } from './DreamProjectsBlock';
import { useMemory } from './MemoryModel';
import { MemoryTab } from './MemoryTab';

/** Projetos: quais o Sonho arruma e quem paga cada um. */
export function MemoryProjectsTab() {
  const { d } = useMemory();
  return <MemoryTab><DreamReady d={d}>{() => <DreamProjectsBlock d={d} />}</DreamReady></MemoryTab>;
}
