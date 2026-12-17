import Svg, { Circle, Path } from 'react-native-svg';

// Marca das ferramentas de memória, à parte da marca do Hangar: o desenho mora só aqui para ser trocado.
export function MemoryMark({ size = 18, color }: { size?: number; color: string }) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} strokeWidth={2.1} strokeLinecap="round">
      <Path d="M 4.00 15.40 A 8.90 8.90 0 1 1 20.00 15.40" />
      <Path d="M 6.82 12.60 A 5.30 5.30 0 1 1 17.18 12.60" />
      <Circle cx={12} cy={15.2} r={1.9} fill={color} stroke="none" />
    </Svg>
  );
}
