import { HangarMark } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import { MemoryMark } from '../../ui/MemoryMark';
import { toolIcon, toolMark } from './toolIcon';

/** O ícone de uma ferramenta: marca da memória, marca do Hangar ou o ícone do verbo. */
export function ToolGlyph({ name, size = 18, color }: { name?: string | null; size?: number; color: string }) {
  const mark = toolMark(name);
  if (mark === 'memory') return <MemoryMark size={size} color={color} />;
  if (mark === 'hangar') return <HangarMark size={size} color={color} />;
  return <Icon name={toolIcon(name)} size={size} color={color} />;
}
