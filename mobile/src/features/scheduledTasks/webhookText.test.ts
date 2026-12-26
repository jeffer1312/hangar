// @vitest-environment node
import { CI_FIELDS } from '@hangar/core';
import { expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { conditionText } from './webhookText';

it('a condição que não bateu usa os nomes da tela e mantém o que não conhece', () => {
  expect(conditionText(`${CI_FIELDS.result} in failure, timed_out`))
    .toBe(`${m.scheduled_webhook_field_result()} ${m.scheduled_webhook_op_in()} failure, timed_out`);
  expect(conditionText('body.x exists')).toBe(`body.x ${m.scheduled_webhook_op_exists()}`);
  expect(conditionText('body.x novo 1')).toBe('body.x novo 1');
});
