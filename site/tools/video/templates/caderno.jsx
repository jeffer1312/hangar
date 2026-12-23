import React from 'react';
import { AbsoluteFill, cancelRender, Composition, continueRender, delayRender, Easing, interpolate, registerRoot, useCurrentFrame } from 'remotion';
export const ink = '#1f2a44', red = '#d5412f', mint = '#8fe3b8', yellow = '#ffd84d';
const hold = delayRender('fontes');
const css = document.createElement('link');
css.rel = 'stylesheet'; css.href = 'https://fonts.googleapis.com/css2?family=Caveat+Brush&family=Patrick+Hand&display=block';
css.onload = () => Promise.all([document.fonts.load('80px "Caveat Brush"', 'ação'), document.fonts.load('60px "Patrick Hand"', 'ação')]).then(() => continueRender(hold), cancelRender);
css.onerror = () => cancelRender(new Error('Não foi possível baixar as fontes do caderno'));
document.head.appendChild(css);
const clamp = { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' };
export const S = s => Math.round(s * 30);
export const go = (q, a, d = 12, e = Easing.out(Easing.cubic)) => interpolate(q, [a, a + d], [0, 1], { ...clamp, easing: e });
export const mix = (a, b, t) => a + (b - a) * t;
export const back = Easing.out(Easing.back(1.8));

const Boil = ({ q, id, n = 7 }) => <filter id={id} x="-10%" y="-10%" width="120%" height="120%"><feTurbulence baseFrequency=".016" numOctaves="1" seed={1 + Math.floor(q / 5) % 4}/><feDisplacementMap in="SourceGraphic" scale={n}/></filter>;
function Eye({ x, q, mood, look, blink }) {
  if (mood === 'dizzy') return <g transform={'translate(' + x + ',-20) rotate(' + q * 14 + ')'}><circle r="33" fill="#fff"/><path d="M0 0c6-8 16 0 10 10c-8 12-28 4-24-12c4-20 34-20 38 2" fill="none" strokeWidth="6"/></g>;
  if (blink) return <path d={'M' + (x - 28) + ' -18h56'}/>;
  return <><circle cx={x} cy="-20" r="33" fill="#fff"/><circle cx={x + look[0] * 14} cy={-20 + look[1] * 14} r="11" fill={ink} stroke="none"/></>;
}
const mouths = { happy: 'M-54 38c26 46 82 46 108 0', sad: 'M-50 66c28-28 72-28 100 0', flat: 'M-42 54h84', dizzy: 'M-58 54q14-20 29 0t29 0t29 0t29 0', oh: 'M-16 56a16 20 0 1 0 32 0a16 20 0 1 0-32 0' };
export function Bot({ x, y, s = 1, q, mood = 'flat', look = [0, 0], aL = 20, aR = 20, tilt = 0, hop = 0 }) {
  const arm = (d, a) => { const r = a * Math.PI / 180, hx = d * (130 + Math.sin(r) * 100), hy = 10 + Math.cos(r) * 100; return <><path d={'M' + d * 130 + ' 10Q' + d * (150 + Math.sin(r) * 40) + ' ' + (30 + Math.cos(r) * 40) + ' ' + hx + ' ' + hy}/><circle cx={hx} cy={hy} r="15" fill={mint}/></>; };
  const sway = Math.sin(q / 9) * 7 + tilt * -0.8;
  return <g transform={'translate(' + x + ',' + (y - hop) + ') scale(' + s + ') rotate(' + tilt + ')'}>
    <path d="M-66 100v66h-26M66 100v66h26"/>{arm(-1, aL)}{arm(1, aR)}
    <g transform={'rotate(' + sway + ',0,-100)'}><path d="M0 -100v-56"/><circle cy="-174" r="19" fill={red}/></g>
    <path d="M-128 -102L130 -98L127 101L-131 99Z" fill={mint}/>
    <Eye x={-56} {...{ q, mood, look }} blink={q % 84 < 5}/><Eye x={56} {...{ q, mood, look }} blink={q % 84 < 5}/>
    <path d={mouths[mood]}/></g>;
}
export function Note({ x, y, w = 380, h = 250, r = 0, at, q, lines, size = 62, color = '#fff', out }) {
  const t = go(q, at, 9, back); if (q < at) return null;
  const o = out ? go(q, out, 10, Easing.in(Easing.cubic)) : 0;
  return <g transform={'translate(' + (x + w / 2) + ',' + (y + h / 2 + o * 1500) + ') rotate(' + (r + o * 30) + ') scale(' + mix(1.5, 1, t) + ')'} opacity={Math.min(1, (q - at) / 3 + 0.3)}>
    <path d={'M' + -w / 2 + ' ' + -h / 2 + 'h' + w + 'v' + h + 'h' + -w + 'z'} fill={color}/>
    {lines.map((l, i) => <text key={i} x="0" y={(i - (lines.length - 1) / 2) * size * 1.08 + size * 0.3} textAnchor="middle" fontFamily="Patrick Hand" fontSize={size} fill={ink} stroke="none">{l}</text>)}</g>;
}
export const Trace = ({ d, at, q, dur = 14, c = red, w = 11 }) => q < at ? null : <path d={d} pathLength="1" strokeDasharray="1" strokeDashoffset={1 - go(q, at, dur, Easing.inOut(Easing.quad))} stroke={c} strokeWidth={w}/>;
export function Say({ q, at, to = 1e9, text, size = 122, top = 285, instant, step = 5, color = ink, family = 'Caveat Brush', left = 70, width = 950, lh = 0.98 }) {
  if (q < at || q >= to) return null;
  let n = 0;
  return <div style={{ position: 'absolute', left, top, width, fontFamily: family, fontSize: size, lineHeight: lh, color }}>{text.split(' ').map((w, i) => {
    const m = w.startsWith('*'), t = instant ? 1 : go(q, at + n++ * step, 6), word = w.replaceAll('*', '');
    const sweep = instant ? 1 : go(q, at + i * step + 8, 9);
    return <span key={i} style={{ display: 'inline-block', marginRight: '.24em', clipPath: t < 1 ? 'inset(-20% ' + (1 - t) * 100 + '% -20% -5%)' : undefined, background: m ? 'linear-gradient(' + yellow + ',' + yellow + ') 0 74%/' + sweep * 100 + '% 42% no-repeat' : undefined }}>{word}</span>; })}</div>;
}
export const Page = ({ children, q, at, svg }) => {
  const t = at ? go(q, at, 16, Easing.inOut(Easing.cubic)) : 1; if (t <= 0) return null;
  return <AbsoluteFill style={{ background: '#fbf7ec', backgroundImage: 'linear-gradient(#d5e4ec 2px,transparent 2px),linear-gradient(90deg,#d5e4ec 2px,transparent 2px)', backgroundSize: '54px 54px', transformOrigin: '0% 100%', transform: t < 1 ? 'translateX(' + (1 - t) * 1180 + 'px) rotate(' + (1 - t) * 9 + 'deg)' : undefined, boxShadow: t < 1 ? '-30px 0 60px #1f2a4455' : undefined }}>
    <svg width="1080" height="1920" style={{ position: 'absolute', overflow: 'visible' }} fill="none" stroke={ink} strokeWidth="8" strokeLinecap="round" strokeLinejoin="round"><defs><Boil q={q} id={'b' + (at || 0)}/></defs><g filter={'url(#b' + (at || 0) + ')'}>{svg}</g></svg>{children}</AbsoluteFill>;
};
export const bolt = (x, y) => 'M' + (x + 14) + ' ' + (y - 58) + 'L' + (x - 26) + ' ' + (y + 6) + 'H' + (x + 20) + 'L' + (x - 16) + ' ' + (y + 60);
export const scrib = (x, y, w) => 'M' + x + ' ' + (y + 30) + 'L' + (x + w * .3) + ' ' + (y - 36) + 'L' + (x + w * .36) + ' ' + (y + 40) + 'L' + (x + w * .66) + ' ' + (y - 40) + 'L' + (x + w * .7) + ' ' + (y + 36) + 'L' + (x + w) + ' ' + (y - 34);

export function play(Film, { seconds, sounds }) {
  // Desenho a 15 quadros por segundo, como animação feita à mão. O tempo `q` continua em 30 por segundo.
  const Paper = () => <AbsoluteFill><Film q={useCurrentFrame() * 2}/></AbsoluteFill>;
  registerRoot(() => <Composition id="Caderno" component={Paper} width={1080} height={1920} fps={15} durationInFrames={Math.round(seconds * 15)} defaultProps={{ sounds }}/>);
}
