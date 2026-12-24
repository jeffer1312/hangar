// A bolinha da linha "trabalhando": os arcos da marca feitos de pontos, em volume, com um movimento por atividade.
// O mesmo desenho do app de PC (`desktop-native/src/app/working_orb.rs`), conferido pelos quadros de
// `workingOrb.fixtures.json`. Tudo aqui roda na thread de UI.
//
// A projeção, o cubo que se resolve e as ondas são adaptados do Thinking Orbs (github.com/Jakubantalik/thinking-orbs),
// sob esta licença:
//
//   MIT License
//
//   Copyright (c) 2026 Jakub Antalik
//
//   Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//   documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//   the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//   to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//
//   The above copyright notice and this permission notice shall be included in all copies or substantial portions of
//   the Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//   THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//   AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
//   CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//   IN THE SOFTWARE.

export type OrbActivity = 'think' | 'search' | 'edit' | 'run' | 'write';
export interface OrbDot { x: number; y: number; z: number; r: number; white: number; a: number; l: number }

/** Lado da bolinha: abaixo disso os pontos se juntam e o volume some. */
export const ORB = 20;
/** Uma passada da luz pela bolinha, a mesma do app de PC. */
export const ORB_PASS_MS = 2600;
const TAU = Math.PI * 2;
// Raio, abertura em graus e pontos de cada arco, na frente e no verso.
const ARCS = [[0.96, 28, 13], [0.5, 14, 7]] as const;
// Uma volta na horizontal; a vertical leva o dobro.
const TURN = 3.8;
// Ritmo do movimento próprio e do giro.
const RATES = { think: [3.9, 1], search: [2.665, 1.1], edit: [1.95, 0.8], run: [3.998, 1.3], write: [3.12, 0.9] } as const;
// Viradas do cubo: eixo, faixa que gira e sentido.
const MOVES = [[0, 0.5, 1.01, -1], [2, -0.5, 0, 1], [2, -1, -0.5, -1], [2, -0.5, 0, 1], [1, -1, -0.5, 1], [1, -0.5, 0, 1], [2, 0.5, 1.01, 1]] as const;
const SLOT = 0.42;
const REST = 2.2;

function clamp01(v: number): number {
  'worklet';
  return Math.min(1, Math.max(0, v));
}

function wrap1(v: number): number {
  'worklet';
  return v - Math.floor(v);
}

/** Uma volta inteira que desacelera quando a marca passa de frente. */
function fullTurn(q: number): number {
  'worklet';
  const f = wrap1(q);
  return TAU * (f - (0.6 * Math.sin(TAU * f)) / TAU);
}

function rotate(p: number[], axis: number, [c, s]: readonly number[]): number[] {
  'worklet';
  if (axis === 0) return [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c];
  if (axis === 1) return [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c];
  return [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]];
}

function cosSin(angle: number): number[] {
  'worklet';
  return [Math.cos(angle), Math.sin(angle)];
}

/** Quanto de cada virada está feito e qual está em curso: embaralha, desfaz na ordem inversa e descansa montado. */
function solve(t: number): { done: number[]; active: number } {
  'worklet';
  const n = MOVES.length;
  const turning = 2 * n * SLOT;
  const cycle = turning + REST;
  const at = wrap1((t - 1.6) / cycle) * cycle;
  const done = [0, 0, 0, 0, 0, 0, 0];
  if (at >= turning) return { done, active: -1 };
  const slot = Math.floor(at / SLOT);
  const eased = 1 - Math.pow(1 - Math.min(1, (at - slot * SLOT) / SLOT / 0.7), 3);
  const active = slot < n ? slot : 2 * n - 1 - slot;
  for (let i = 0; i < active; i++) done[i] = 1;
  done[active] = slot < n ? eased : 1 - eased;
  return { done, active };
}

/** Os pontos no instante `sec`, numa caixa de `ORB`. `light` é onde está a luz, em lados da caixa desde a borda
 *  esquerda; sem luz, null. */
export function orbFrame(activity: OrbActivity, sec: number, light: number | null): OrbDot[] {
  'worklet';
  const [own, spin] = RATES[activity];
  const et = sec * own;
  const half = ORB / 2;
  const scale = Math.pow(ORB / 300, 0.6);
  const [ct, st] = cosSin(0.1 + 0.07 * Math.sin(sec * 0.7));
  const cube = activity === 'edit' ? solve(et * 0.8) : null;
  const turns = cube ? cube.done.map((done, j) => cosSin((MOVES[j][3] * Math.PI * done) / 2)) : [];
  const yaw = cosSin(fullTurn((sec * spin) / TURN));
  const pitch = cosSin(fullTurn((sec * spin) / (2 * TURN)));
  const dots: OrbDot[] = [];
  for (let k = 0; k < ARCS.length; k++) {
    const [radius, gap, n] = ARCS[k];
    const base = Math.asin(radius);
    let rad = 1;
    let swell = 0;
    if (activity === 'run') {
      const ring = (2 - k) * 2.2;
      const w = 0.62 * Math.sin(et * 2.1 - ring * 0.95) + 0.38 * Math.sin(et * 1.27 + ring * 0.6);
      rad = 0.92 + 0.13 * w;
      swell = Math.max(0, w);
    }
    for (let side = 1; side >= -1; side -= 2) {
      for (let i = 0; i < n; i++) {
        const u = i / (n - 1);
        const a = ((-gap + (180 + 2 * gap) * u) * Math.PI) / 180;
        let col = base;
        let grow = 0.45 * swell;
        let ink = 0.12 * swell;
        let alpha = 1;
        if (activity === 'write') {
          const w = 0.16 * Math.sin(a * 3 - et * 1.7 + k * 0.8) + 0.07 * Math.sin(a * 5 + et * 1.1);
          col = Math.max(0.05, col + w * 0.8);
          grow = 1.4 * Math.max(0, w);
        }
        let p = [Math.sin(col) * Math.cos(a) * rad, Math.sin(col) * Math.sin(a) * rad, Math.cos(col) * side * rad];
        if (cube) {
          for (let j = 0; j < MOVES.length; j++) {
            const [axis, lo, hi] = MOVES[j];
            if (cube.done[j] <= 0 || p[axis] < lo || p[axis] >= hi) continue;
            if (j === cube.active) {
              grow = 0.18;
              ink = 0.14;
            }
            p = rotate(p, axis, turns[j]);
          }
        }
        p = rotate(rotate(p, 1, yaw), 0, pitch);
        const x = half + p[0] * half * 0.86;
        const y = half + ORB * 0.01 - (p[1] * ct - p[2] * st) * half * 0.86;
        const z = p[1] * st + p[2] * ct;
        const depth = clamp01((z + 1) / 2);
        let r = (0.6 + 1.7 * depth) * 2 * 1.12;
        if (activity === 'think') {
          // Dois cometas correm cada arco, um arco para cada lado.
          const way = k % 2 ? -1 : 1;
          const along = side > 0 ? u / 2 : 1 - u / 2;
          const head = et * 0.085 * way + k * 0.31;
          const glow = Math.max(Math.exp(-wrap1((head - along) * way) * 9), Math.exp(-wrap1((head + 0.5 - along) * way) * 9));
          r *= 0.68 + glow;
          alpha = 0.72 + 0.28 * glow;
          ink = 0.12 * glow;
        } else if (activity === 'search') {
          // Um facho varre a volta.
          const off = Math.atan2(p[0], p[2]) - et * 1.5;
          const wrapped = Math.atan2(Math.sin(off), Math.cos(off));
          const beam = Math.exp(-(wrapped * wrapped) / 0.2) * Math.max(0, z + 0.15);
          r *= 0.84 + 0.7 * Math.min(1, beam);
          alpha = 0.68 + 0.32 * Math.min(1, beam);
          ink = 0.1 * beam;
        }
        const l = light === null ? 0 : Math.exp(-Math.pow((x / ORB - light) / 0.17, 2));
        dots.push({
          x, y, z, l,
          r: Math.max(0.26, r * (1 + grow) * (1 + 0.42 * l) * scale),
          white: clamp01(0.6 - 0.54 * depth - ink - 0.34 * l),
          a: alpha + (1 - alpha) * l,
        });
      }
    }
  }
  return dots;
}

/** Tons do desenho, do ponto do fundo ao aceso: quanto puxa para a cor clara e a opacidade. Um `Path` por tom sai bem
 *  mais barato que um por ponto. */
export const ORB_TONES = [[0, 0.28], [0.01, 0.44], [0.06, 0.6], [0.2, 0.76], [0.4, 0.92], [0.55, 1], [0.95, 1]] as const;
const DEPTH_TONES = 5;

function toneOf(dot: OrbDot): number {
  'worklet';
  if (dot.l > 0.65) return DEPTH_TONES + 1;
  if (dot.l > 0.3) return DEPTH_TONES;
  const alpha = dot.a * (0.3 + 0.7 * clamp01(1 - dot.white / 0.62));
  return Math.min(DEPTH_TONES - 1, Math.max(0, Math.floor((alpha - 0.2) / 0.16)));
}

/** O desenho pronto: um `d` por tom, os de trás primeiro. Com `from`, os pontos estão a `t` do caminho entre as duas
 *  atividades. */
export function orbPaths(activity: OrbActivity, sec: number, light: number | null, from: OrbActivity | null = null, t = 1): string[] {
  'worklet';
  const dots = orbFrame(activity, sec, light);
  const old = from !== null && t < 1 ? orbFrame(from, sec, light) : null;
  const paths = ORB_TONES.map(() => '');
  for (let i = 0; i < dots.length; i++) {
    const dot = dots[i];
    if (old) {
      const was = old[i];
      dot.x = was.x + (dot.x - was.x) * t;
      dot.y = was.y + (dot.y - was.y) * t;
      dot.r = was.r + (dot.r - was.r) * t;
      dot.white = was.white + (dot.white - was.white) * t;
      dot.a = was.a + (dot.a - was.a) * t;
      dot.l = was.l + (dot.l - was.l) * t;
    }
    const r = dot.r.toFixed(2);
    const d = (dot.r * 2).toFixed(2);
    paths[toneOf(dot)] += `M${(dot.x - dot.r).toFixed(2)} ${dot.y.toFixed(2)}a${r} ${r} 0 1 0 ${d} 0a${r} ${r} 0 1 0 -${d} 0`;
  }
  // Tom sem ponto: caminho vazio e válido, que o SVG do Android aceita.
  return paths.map((path) => path || 'M0 0');
}
