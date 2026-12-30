import { afterEach, beforeEach, expect, test, vi } from 'vitest';

const recorded = vi.hoisted(() => [] as Record<string, unknown>[]);
vi.mock('react-native', () => ({ Platform: { OS: 'ios', Version: '26.2' } }));
vi.mock('@hangar/core', () => ({ registrarDiag: (event: Record<string, unknown>) => { recorded.push(event); } }));

import { _resetBackGestureForTests, backGestureListDragged, backGestureListGliding, backGestureStill, backGestureTouch, backGestureTransition, SETTLE_MS, STUCK_MS } from './backGestureProbe';

const touch = backGestureTouch as Required<Extract<typeof backGestureTouch, { onTouchStart: unknown }>>;
const at = (pageX: number, pageY: number, fingers = 1) => ({ nativeEvent: { pageX, pageY, touches: Array.from({ length: fingers }) } });
const drag = (dx: number, dy: number) => { touch.onTouchStart(at(180, 400)); touch.onTouchMove(at(180 + dx, 400 + dy)); };

beforeEach(() => { vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] }); recorded.length = 0; _resetBackGestureForTests(); });
afterEach(() => { vi.useRealTimers(); });

test('a drag the list took is recorded as lost to the scroll', () => {
  drag(120, 30);
  backGestureListDragged();
  touch.onTouchEndCapture();
  vi.advanceTimersByTime(SETTLE_MS);
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ evento: 'chat.back_gesture', nivel: 'aviso', local_only: true });
  expect(recorded[0]!.detalhe).toContain('back=none touch=end scroll=1');
});

test('a back that started and was cancelled is told apart from one that finished', () => {
  drag(12, 0);
  touch.onTouchCancel();
  backGestureTransition('started');
  vi.advanceTimersByTime(SETTLE_MS);
  backGestureTransition('cancelled');
  drag(12, 0);
  touch.onTouchCancel();
  backGestureTransition('started');
  backGestureTransition('done');
  expect(recorded.map((line) => [line.nivel, String(line.detalhe).split(' ')[0]])).toEqual([['aviso', 'back=cancelled'], ['ok', 'back=done']]);
});

test('a back that never ends is recorded as stuck', () => {
  drag(12, 0);
  touch.onTouchCancel();
  backGestureTransition('started');
  vi.advanceTimersByTime(STUCK_MS);
  expect(recorded).toHaveLength(1);
  expect(recorded[0]!.detalhe).toContain('back=started');
});

test('the list taking the finger right after the touch is cancelled still counts as lost to it', () => {
  drag(12, 0);
  touch.onTouchCancel();
  backGestureListDragged();
  vi.advanceTimersByTime(SETTLE_MS);
  expect(recorded[0]!.detalhe).toContain('back=none touch=cancel scroll=1');
});

test('another finger during the back does not take its end', () => {
  drag(12, 0);
  touch.onTouchCancel();
  backGestureTransition('started');
  touch.onTouchStart(at(60, 60));
  backGestureTransition('done');
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ nivel: 'ok' });
});

test('vertical scroll, a screen opened by a tap and two fingers record nothing', () => {
  drag(10, 200);
  backGestureListDragged();
  touch.onTouchEndCapture();
  vi.advanceTimersByTime(SETTLE_MS);
  drag(0, 0);
  touch.onTouchEndCapture();
  backGestureTransition('done');
  touch.onTouchStart(at(100, 400));
  touch.onTouchStart(at(200, 400, 2));
  touch.onTouchMove(at(300, 400, 2));
  touch.onTouchEndCapture();
  vi.advanceTimersByTime(STUCK_MS);
  expect(recorded).toHaveLength(0);
});

test('says whether the list was still gliding when the finger landed', () => {
  backGestureListGliding(true);
  drag(80, 0);
  touch.onTouchEndCapture();
  vi.advanceTimersByTime(SETTLE_MS);
  backGestureListGliding(false);
  vi.advanceTimersByTime(300);
  drag(80, 0);
  touch.onTouchEndCapture();
  vi.advanceTimersByTime(SETTLE_MS);
  expect(recorded[0]!.detalhe).toContain('still=0 ');
  expect(recorded[1]!.detalhe).toContain('still=300 ');
  backGestureStill();
  drag(80, 0);
  touch.onTouchEndCapture();
  vi.advanceTimersByTime(SETTLE_MS);
  expect(recorded[2]!.detalhe).toContain('still=never ');
});
