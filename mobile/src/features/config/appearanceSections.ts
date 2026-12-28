export const SECTIONS = ['theme', 'color', 'background', 'reading', 'text', 'conversation', 'list', 'tablet'] as const;
export type SectionKey = typeof SECTIONS[number];
export type SectionOffsets = Partial<Record<SectionKey, number>>;

// O final da página pode chegar antes que o título do último cartão alcance a barra.
export function visibleSection(offsets: SectionOffsets, top: number, atEnd: boolean): SectionKey {
  if (atEnd) return 'tablet';
  let current: SectionKey = 'theme';
  for (const key of SECTIONS) {
    const y = offsets[key];
    if (y !== undefined && y <= top + 1) current = key;
  }
  return current;
}

export function compactSections(current: SectionKey, narrow: boolean): readonly SectionKey[] {
  if (narrow) return [current];
  switch (current) {
    case 'theme': case 'color': case 'background': return SECTIONS.slice(0, 4);
    case 'reading': return SECTIONS.slice(2, 5);
    case 'text': return SECTIONS.slice(3, 6);
    default: return SECTIONS.slice(5);
  }
}
