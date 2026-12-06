import { describe, expect, it } from 'vitest';
import { normalizeOrgJoinCode } from './orgs';

describe('normalizeOrgJoinCode', () => {
  it('strips hangar://org/ deep link prefix and uppercases', () => {
    expect(normalizeOrgJoinCode('  hangar://org/org-pm82k9x4t2q1/ ')).toBe('ORG-PM82K9X4T2Q1');
    expect(normalizeOrgJoinCode('ORG-AB12CD34EF56')).toBe('ORG-AB12CD34EF56');
  });
});
