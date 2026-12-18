import { useId, type ReactElement } from 'react';
import Svg, { Circle, Defs, G, Mask, Path, Rect } from 'react-native-svg';

/** A ação da ferramenta de memória; `update` é o `memory_save` que revisou uma nota que já existia. */
export type MemoryMarkAction = 'save' | 'update' | 'search' | 'read' | 'forget';

// O useId do React traz caracteres que o url(#id) do SVG não aceita.
const svgId = (raw: string) => raw.replace(/[^a-zA-Z0-9_-]/g, '');

const LINES = 'M7.7 11.8h5.2M7.7 14.7h5.2M7.7 17.6h3';
const CUT = { stroke: '#000', strokeWidth: 1.5, strokeLinecap: 'round', strokeLinejoin: 'round', fill: 'none' } as const;

// O símbolo de cada ação, recortado do selo. Os desenhos são os de desktop-native/assets/memory-<ação>.svg.
const SYMBOL: Record<MemoryMarkAction, ReactElement> = {
  save: <Path d="M17.6 15.5v4.2M15.5 17.6h4.2" {...CUT} />,
  update: (
    <>
      <Path d="M19.4 16.6a2.1 2.1 0 1 0 .1 1.9" {...CUT} />
      <Path d="M19.6 15.2v1.6h-1.6" {...CUT} />
    </>
  ),
  search: (
    <>
      <Circle cx={17.2} cy={17.2} r={1.5} {...CUT} />
      <Path d="m18.4 18.4 1.3 1.3" {...CUT} />
    </>
  ),
  read: (
    <>
      <Path d="M15.2 17.6s.9-1.6 2.4-1.6 2.4 1.6 2.4 1.6-.9 1.6-2.4 1.6-2.4-1.6-2.4-1.6z" {...CUT} strokeWidth={1.2} />
      <Circle cx={17.6} cy={17.6} r={0.55} fill="#000" />
    </>
  ),
  forget: <Path d="m16.1 16.1 3 3M19.1 16.1l-3 3" {...CUT} />,
};

/** Ícone de uma ferramenta de memória: as fichas da Memória das Configurações com o selo da ação no canto. */
export function MemoryMark({ action, size = 18, color }: { action: MemoryMarkAction; size?: number; color: string }) {
  // Ids por instância: duas marcas na mesma tela não podem dividir a máscara.
  const id = svgId(useId());
  const cards = `memory-cards-${id}`;
  const badge = `memory-badge-${id}`;
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Defs>
        <Mask id={cards} maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">
          <Rect x="0" y="0" width="24" height="24" fill="#fff" />
          <Path d={LINES} fill="none" stroke="#000" strokeWidth={1.6} strokeLinecap="round" />
          <Circle cx={17.6} cy={17.6} r={5.6} fill="#000" />
        </Mask>
        <Mask id={badge} maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">
          <Rect x="0" y="0" width="24" height="24" fill="#fff" />
          {SYMBOL[action]}
        </Mask>
      </Defs>
      <G mask={`url(#${cards})`}>
        <Rect x="8.6" y="3.4" width="11.2" height="13.4" rx="2.8" fill={color} fillOpacity={0.42} />
        <Rect x="4.4" y="7.2" width="11.8" height="13.6" rx="2.8" fill={color} />
      </G>
      <Circle cx={17.6} cy={17.6} r={4.4} fill={color} mask={`url(#${badge})`} />
    </Svg>
  );
}
