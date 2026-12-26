import { describe, expect, it } from 'vitest';
import fixtures from './dictationSegments.fixtures.json';
import { appendDictation, dictationParts, editDictationSegments, removeDictationText, replaceDictationText, type DictationSegment } from './dictationSegments';

type Step = { append?: string[]; edit?: string; remove?: string; replace?: string[] };

describe('dictationSegments: casos compartilhados', () => {
  for (const c of fixtures.cases) {
    it(c.name, () => {
      let field: { text: string; segments: DictationSegment[] } = { text: c.start, segments: [] };
      for (const step of c.steps as Step[]) {
        if (step.append) field = appendDictation(field.text, field.segments, step.append[1], { id: step.append[0] });
        else if (step.edit !== undefined) field = { text: step.edit, segments: editDictationSegments(field.text, step.edit, field.segments) };
        else if (step.remove !== undefined) field = removeDictationText(field.text, field.segments, step.remove);
        else field = replaceDictationText(field.text, field.segments, step.replace![0], step.replace![1]);
      }
      expect(field.text).toBe(c.field);
      expect(Object.fromEntries(field.segments.map((s) => [s.id, dictationParts(field.text, s).map((p) => [p.kind, p.text])]))).toEqual(c.parts);
    });
  }
});
