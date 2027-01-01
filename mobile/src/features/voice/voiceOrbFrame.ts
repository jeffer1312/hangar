// A orbe da voz: 104 pontos que trocam de forma conforme o que a chamada está fazendo. Tudo aqui roda na thread de UI, sem
// medida de tela: a caixa vai de -`ORB_BOX` a `ORB_BOX`, e o raio da orbe é `ORB_R`.
import { misturar } from '../../theme/paleta';

export type VoiceOrbForm = 'spin' | 'idle' | 'listen' | 'think' | 'act' | 'speak' | 'ok' | 'warn' | 'mute';

export const ORB_R = 64;
/** Metade da caixa: o brilho passa da orbe. */
export const ORB_BOX = ORB_R * 1.7;
/** Quantas vezes por ponto: x, y, raio, opacidade e quanto puxa para a cor clara. */
export const DOT = 5;
export const DOTS = 104;
const REACH = ORB_R * 0.94;
const MIN_RADIUS = 0.5;
const TAU = Math.PI * 2;
// Raio, abertura em graus e pontos de cada arco da marca, na frente e no verso.
const ARCS = [[0.96, 28, 24], [0.65, 19, 17], [0.36, 8, 11]] as const;
/** Volume com quem fala em silêncio: a forma continua legível. */
const FLOOR = 0.12;

/** As formas que se mexem enquanto duram; as outras ficam paradas depois da troca. */
export const MOVING_FORMS: ReadonlySet<VoiceOrbForm> = new Set<VoiceOrbForm>(['spin', 'think', 'act', 'listen', 'speak']);

function clamp01(v: number): number {
  'worklet';
  return Math.min(1, Math.max(0, v));
}

function mix(a: number, b: number, t: number): number {
  'worklet';
  return a + (b - a) * t;
}

function wrap1(v: number): number {
  'worklet';
  return v - Math.floor(v);
}

/** Uma volta inteira que desacelera quando a marca passa de frente. */
function fullTurn(q: number): number {
  'worklet';
  const f = wrap1(q);
  return TAU * (f - (0.72 * Math.sin(TAU * f)) / TAU);
}

function put(out: number[], x: number, y: number, r: number, alpha: number, light: number): void {
  'worklet';
  out.push(x * REACH, -y * REACH, Math.max(MIN_RADIUS, r), clamp01(alpha), clamp01(light));
}

function markDots(form: VoiceOrbForm, sec: number): number[] {
  'worklet';
  const think = form === 'think';
  const act = form === 'act';
  const yaw = form === 'spin' ? fullTurn(sec / 4.2) : form === 'idle' ? 0.42 : fullTurn(sec / (act ? 1.1 : 2.1));
  const pitch = think ? fullTurn(sec / 4.2) : form === 'idle' ? -0.1 : 0.12 * Math.sin(sec * 0.9);
  const size = act ? 0.4 : think ? 0.82 : 1;
  const [cy, sy, cp, sp] = [Math.cos(yaw), Math.sin(yaw), Math.cos(pitch), Math.sin(pitch)];
  const out: number[] = [];
  for (let k = 0; k < ARCS.length; k++) {
    const [radius, gap, n] = ARCS[k];
    const depth = Math.cos(Math.asin(radius));
    for (let side = 1; side >= -1; side -= 2) {
      for (let i = 0; i < n; i++) {
        const u = i / (n - 1);
        const a = ((-gap + (180 + 2 * gap) * u) * Math.PI) / 180;
        const x0 = radius * Math.cos(a);
        const y0 = radius * Math.sin(a);
        const z0 = depth * side;
        const x = x0 * cy + z0 * sy;
        const z1 = -x0 * sy + z0 * cy;
        const y = y0 * cp - z1 * sp;
        const near = clamp01((y0 * sp + z1 * cp + 1) / 2);
        let r = 1.5 + 2.2 * near;
        let glow = 0;
        if (think) {
          // Dois cometas correm cada arco, um arco para cada lado.
          const way = k % 2 ? -1 : 1;
          const along = side > 0 ? u / 2 : 1 - u / 2;
          const head = sec * 0.42 * way + k * 0.31;
          glow = Math.max(Math.exp(-wrap1((head - along) * way) * 8), Math.exp(-wrap1((head + 0.5 - along) * way) * 8));
          r *= 0.6 + 1.15 * glow;
        }
        put(out, x * size, y * size, act ? r * 0.8 : r, (think ? 0.6 + 0.4 * glow : 1) * (0.22 + 0.78 * near), 0.5 * near * near + 0.6 * glow);
      }
    }
  }
  return out;
}

/** Os pontos da forma no instante `sec`; `since` é há quanto tempo ela entrou e `level`, o volume de quem fala (0 a 1). */
export function voiceOrbDots(form: VoiceOrbForm, sec: number, since: number, level: number): number[] {
  'worklet';
  if (form === 'spin' || form === 'idle' || form === 'think' || form === 'act') return markDots(form, sec);
  const lv = FLOOR + (1 - FLOOR) * clamp01(level);
  const out: number[] = [];
  const shake = form === 'warn' && since < 0.6 ? 0.12 * Math.sin(since * 42) * (1 - since / 0.6) : 0;
  for (let j = 0; j < DOTS; j++) {
    if (form === 'listen') {
      const inner = j >= 64;
      const th = ((inner ? j - 64 : j) / (inner ? 40 : 64)) * TAU;
      const w = Math.abs(0.62 * Math.sin(th * 3 + sec * 2.2) + 0.38 * Math.sin(th * 7 - sec * 3.4));
      const r = inner ? 0.42 + 0.06 * lv : 0.62 + 0.46 * lv * w;
      put(out, Math.cos(th) * r, Math.sin(th) * r, inner ? 2.1 : 2.7 + 3 * lv * w, inner ? 0.5 : 1, inner ? 0 : 0.2 + 0.8 * lv * w);
    } else if (form === 'speak') {
      const col = j % 9;
      const at = (Math.floor(j / 9) / ((col < 5 ? 12 : 11) - 1)) * 2 - 1;
      const h = 0.1 + 0.95 * lv * (0.4 + 0.6 * Math.sin(((col + 0.5) / 9) * Math.PI)) * (0.45 + 0.55 * Math.abs(Math.sin(sec * 6.5 - Math.abs(col - 4) * 0.8)));
      put(out, (col - 4) * 0.27, at * h, 2.9, 1, 0.35 + 0.5 * (1 - Math.abs(at)));
    } else if (form === 'ok') {
      const line = (j % 3) - 1;
      const u = Math.floor(j / 3) / 34;
      const bend = 0.34;
      const v = u < bend ? u / bend : (u - bend) / (1 - bend);
      const x = u < bend ? mix(-0.72, -0.2, v) : mix(-0.2, 0.76, v);
      const y = u < bend ? mix(0.02, -0.5, v) : mix(-0.5, 0.56, v);
      put(out, x + line * 0.055, y + line * 0.065, 3.2, 1, 0.5);
    } else if (form === 'warn') {
      if (j < 78) {
        const u = Math.floor(j / 3) / 25;
        put(out, ((j % 3) - 1) * mix(0.13, 0.08, u) + shake, mix(0.95, -0.28, u), 3.3, 1, 0.5);
      } else {
        const q = j - 78;
        const r = 0.17 * Math.sqrt(q / 26);
        put(out, Math.cos(q * 2.4) * r + shake, -0.74 + Math.sin(q * 2.4) * r, 3.2, 1, 0.5);
      }
    } else {
      put(out, mix(-1.05, 1.05, (j % 52) / 51), j < 52 ? 0.05 : -0.05, 3.6, 1, 0.1);
    }
  }
  return out;
}

/** Os pontos a `t` do caminho entre dois desenhos. */
export function blendDots(from: readonly number[], to: readonly number[], t: number): number[] {
  'worklet';
  const out: number[] = [];
  for (let i = 0; i < to.length; i++) out.push(from[i] + (to[i] - from[i]) * t);
  return out;
}

/** Tons do desenho, do fundo ao aceso: quanto puxa para a cor clara e a opacidade. Um `Path` por tom sai bem mais barato que
 *  um por ponto. */
export const VOICE_ORB_TONES = [[0.02, 0.34], [0.08, 0.56], [0.25, 0.78], [0.1, 1], [0.35, 1], [0.6, 1], [0.9, 1]] as const;

function toneOf(alpha: number, light: number): number {
  'worklet';
  if (alpha < 0.45) return 0;
  if (alpha < 0.67) return 1;
  if (alpha < 0.9) return 2;
  return light < 0.22 ? 3 : light < 0.48 ? 4 : light < 0.75 ? 5 : 6;
}

/** Um `d` por tom, os de trás primeiro. */
export function voiceOrbPaths(dots: readonly number[]): string[] {
  'worklet';
  const paths = VOICE_ORB_TONES.map(() => '');
  for (let i = 0; i < dots.length; i += DOT) {
    const r = dots[i + 2].toFixed(1);
    const d = (dots[i + 2] * 2).toFixed(1);
    paths[toneOf(dots[i + 3], dots[i + 4])] += `M${(dots[i] - dots[i + 2]).toFixed(1)} ${dots[i + 1].toFixed(1)}a${r} ${r} 0 1 0 ${d} 0a${r} ${r} 0 1 0 -${d} 0`;
  }
  // Tom sem ponto: caminho vazio e válido, que o SVG do Android aceita.
  return paths.map((path) => path || 'M0 0');
}

export type VoiceOrbSkin = 'blue' | 'act' | 'you' | 'ok' | 'warn' | 'mute';
type Pair = readonly [string, string];
/** Cor funda e cor clara de cada estado, no tema escuro e no claro. */
const COLORS: Record<'dark' | 'light', Record<Exclude<VoiceOrbSkin, 'act'>, Pair>> = {
  dark: { blue: ['#5cacff', '#e2f2ff'], you: ['#9296fc', '#e8e8ff'], ok: ['#54d692', '#ceffe2'], warn: ['#ffb048', '#ffe4b0'], mute: ['#807e8e', '#a5a3b2'] },
  light: { blue: ['#3460e0', '#1c38b0'], you: ['#6062d6', '#3e40a8'], ok: ['#16844a', '#0e5c32'], warn: ['#c8700c', '#964e00'], mute: ['#8a8896', '#6e6c7a'] },
};

const SKINS: Partial<Record<VoiceOrbForm, VoiceOrbSkin>> = { act: 'act', listen: 'you', ok: 'ok', warn: 'warn', mute: 'mute' };
/** Pele da forma: as que dividem a mesma cor e o mesmo brilho não trocam de camada. */
export const orbSkin = (form: VoiceOrbForm): VoiceOrbSkin => SKINS[form] ?? 'blue';

/** `accent`: a cor escolhida na Aparência do Assistente, no lugar do azul. */
export function orbColors(skin: VoiceOrbSkin, dark: boolean, accent?: string): { low: string; high: string; glow: number } {
  const [low, high] = accent && skin === 'blue' ? [accent, misturar(accent, dark ? '#ffffff' : '#000000', dark ? 0.8 : 0.35)]
    : COLORS[dark ? 'dark' : 'light'][skin === 'act' ? 'blue' : skin];
  return { low, high, glow: (dark ? 0.3 : 0.13) * (skin === 'act' ? 1.5 : skin === 'mute' ? 0.15 : 1) };
}
