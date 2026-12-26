// @vitest-environment happy-dom
import React from 'react';
import { afterEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../tutorials/TutorialLink', () => ({ TutorialLink: () => null }));

import { ConnectHero } from './ConnectHero';
import { mountElement, unmountAll } from '../../tests/dom';
import * as m from '@hangar/core/src/paraglide/messages';

afterEach(unmountAll);

it('a abertura avisa que precisa de um computador antes de criar a conta', async () => {
  const el = await mountElement(<ConnectHero onCreate={() => {}} onLogin={() => {}} />);
  const text = el.textContent!;
  expect(text).toContain(m.connect_needs_computer());
  expect(text.indexOf(m.connect_needs_computer())).toBeLessThan(text.indexOf(m.connect_create_free()));
});
