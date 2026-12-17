import { useUnistyles } from 'react-native-unistyles';
import { HangarMark } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import { MemoryMark } from '../../ui/MemoryMark';
import { toolIcon, toolMark } from './toolIcon';

/**
 * O ícone de uma ferramenta: o da ação de memória, a marca do Hangar ou o ícone do verbo. `revision`: a da nota que o
 * `memory_save` gravou, que acima de 1 vira o de atualizar. Esquecer leva a cor de erro do tema.
 */
export function ToolGlyph({ name, revision, size = 18, color }: { name?: string | null; revision?: number | null; size?: number; color: string }) {
  const { theme } = useUnistyles();
  const mark = toolMark(name, revision);
  if (mark === 'hangar') return <HangarMark size={size} color={color} />;
  if (mark) return <MemoryMark action={mark} size={size} color={mark === 'forget' ? theme.tokens.status.error : color} />;
  return <Icon name={toolIcon(name)} size={size} color={color} />;
}
