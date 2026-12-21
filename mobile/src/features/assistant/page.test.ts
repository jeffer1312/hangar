import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

vi.mock('../scheduledTasks/TaskRow', () => ({ taskWeekdays: () => ['dom', 'seg', 'ter', 'qua', 'qui', 'sex', 'sáb'] }));

import type { AssistantSettings } from '@hangar/core';
import { activityTime, carriedSettings, pendingWhen, relativeDayTime } from './page';

const now = new Date('2026-12-16T10:00:00');

it('o dia relativo conta pelo calendário, não por 24 horas', () => {
  expect(relativeDayTime('2026-12-15T23:59:00', now)).toMatchObject({ days: -1, time: '23:59' });
  expect(relativeDayTime('2026-12-17T00:01:00', now)).toMatchObject({ days: 1, time: '00:01' });
  expect(relativeDayTime('torto', now)).toBeNull();
});

it('a atividade diz a hora hoje, "ontem" e o dia da semana; a pendência leva a hora junto e a data quando longe', () => {
  expect(activityTime('2026-12-16T08:05:00', now)).toBe('08:05');
  expect(activityTime('2026-12-15T17:40:00', now)).toBe(m.assistant_page_yesterday());
  expect(activityTime('2026-12-14T14:12:00', now)).toBe('seg');
  expect(pendingWhen('2026-12-16T08:05:00', now)).toBe('08:05');
  expect(pendingWhen('2026-12-15T17:40:00', now)).toBe(m.assistant_pending_when_yesterday({ time: '17:40' }));
  expect(pendingWhen('2026-12-17T09:00:00', now)).toBe(m.assistant_pending_when_tomorrow({ time: '09:00' }));
  expect(pendingWhen('2026-12-14T14:12:00', now)).toBe('seg 14:12');
  expect(pendingWhen('2026-12-23T09:00:00', now)).not.toContain('09:00');
  expect(pendingWhen('torto', now)).toBe('');
});

it('a troca de máquina deixa na dona o que é dela: motores, voz da ligação e o número de agente', () => {
  const target = { instructions: '', engines: [], call_voice: 'gemini', whatsapp_notify: false, call_owner_urgent: false,
    watched_contacts: [] } as unknown as AssistantSettings;
  const owner = { ...target, instructions: 'seja breve', engines: [{ provider: 'codex', account: 'trabalho', model: '' }],
    call_voice: 'codex', call_voice_account: 'trabalho', whatsapp_notify: true, call_owner_urgent: true,
    watched_contacts: [{ number: 'agent', jid: '5511999990011@s.whatsapp.net', name: 'Ana', mode: 'notify' }] } as unknown as AssistantSettings;
  expect(carriedSettings(owner, target)).toEqual({ instructions: 'seja breve' });
});
