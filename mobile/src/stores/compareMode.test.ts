import { expect, it } from 'vitest';
import { prefs } from './prefs';

it('the chosen comparison is kept on the device, and an unknown saved value is not used', async () => {
  prefs.set('pages.compare', 'sideways');
  const first = (await import('./compareMode')).useCompareMode;
  expect(first.getState().mode).toBeNull();
  first.getState().choose('side');
  expect(first.getState().mode).toBe('side');
  expect(prefs.getString('pages.compare')).toBe('side');
});
