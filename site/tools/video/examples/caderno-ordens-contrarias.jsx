import React from 'react';
import { Easing } from 'remotion';
import { bolt, Bot, go, ink, mix, Note, Page, play, S, Say, scrib, Trace, yellow } from '../templates/caderno.jsx';
const T = { plane: S(2.6), wait: S(5.8), look: S(9), one: S(11), two: S(12.6), fool: S(14.8), both: S(16.6), page2: S(19.4), write: S(20.4), found: S(26), pick: S(29.4), page3: S(33), end: S(38) };
const pairs = [[['envia', 'direto'], ['espera eu', 'mandar'], 1], [['tenta de', 'outro jeito'], ['para e', 'me avisa'], 0], [['pergunta', 'antes'], ['nem', 'pergunta'], 0]];
function Story({ q }) {
  const plane = go(q, T.plane + 26, 34, Easing.in(Easing.quad)), wait = q >= T.wait && q < T.look, dizzy = q < T.plane, notes = q >= T.one;
  const px = mix(730, 1300, plane), py = 1010 - Math.sin(plane * 2.4) * 430;
  const mood = dizzy ? 'dizzy' : q < T.wait ? 'happy' : wait ? 'flat' : q < T.one ? 'oh' : q < T.both ? 'sad' : 'dizzy';
  const look = q < T.wait ? [.8, -.7] : wait ? [Math.floor(q / 24) % 2 ? .9 : -.9, .1] : !notes ? [0, -1] : q < T.two ? [-1, -.7] : q < T.fool ? [1, -.7] : [Math.floor(q / 9) % 2 ? 1 : -1, -.6];
  const down = go(q, T.one - 8, 12), s = mix(1.42, 1, down), y = mix(1080, 1230, down);
  const throwing = q >= T.plane && q < T.wait, aR = throwing ? mix(150, 70, go(q, T.plane + 22, 8)) : q >= T.both ? 140 : dizzy ? 70 + Math.sin(q / 4) * 40 : 20;
  const aL = q >= T.both ? 140 : dizzy ? 70 - Math.sin(q / 4) * 40 : 20;
  const c = q - T.wait;
  return <Page q={q} svg={<>
    {dizzy && [0, 1, 2].map(i => { const a = q / 7 + i * 2.1; return <path key={i} transform={'translate(' + (540 + Math.cos(a) * 250) + ',' + (770 + Math.sin(a) * 46) + ') rotate(' + q * 4 + ')'} d="M0 -28L8 -8L28 0L8 8L0 28L-8 8L-28 0L-8 -8Z" fill={yellow}/>; })}
    <Bot x={540} y={y} s={s} q={q} mood={mood} look={look} aL={aL} aR={aR} tilt={dizzy || q >= T.both ? Math.sin(q / 5) * 7 : 0} hop={throwing ? Math.abs(Math.sin((q - T.plane) / 6)) * 24 * (1 - go(q, T.plane + 40, 10)) : 0}/>
    {throwing && q > T.plane + 6 && <><g transform={'translate(' + px + ',' + py + ') rotate(' + mix(-30, 20, plane) + ')'}><path d="M-80 10L90 -50L10 66L-14 24ZM90 -50L-14 24" fill="#fff"/></g>
      {plane > .12 && <path d={'M' + (px - 110) + ' ' + (py + 40) + 'l-60 40M' + (px - 90) + ' ' + (py + 84) + 'l-44 34'} strokeWidth="6"/>}</>}
    {wait && <g transform="translate(850,760)" opacity={Math.min(1, c / 4)}><circle r="104" fill="#fff"/><path d={'M0 0L' + Math.sin(c / 5) * 74 + ' ' + -Math.cos(c / 5) * 74 + 'M0 0L' + Math.sin(c / 60) * 46 + ' ' + -Math.cos(c / 60) * 46}/><path d="M0 -92v10M0 92v-10M92 0h-10M-92 0h10" strokeWidth="6"/></g>}
    <Note x={62} y={640} r={-5} at={T.one} q={q} lines={['“envia sem', 'perguntar”']}/><Note x={638} y={640} r={5} at={T.two} q={q} lines={['“só envia se', 'eu pedir”']}/>
    <Trace q={q} at={T.fool + 8} dur={20} d="M40 660C120 590 420 580 470 660C510 780 480 910 400 920C260 940 60 930 40 850C24 780 30 700 70 640"/>
    <Trace q={q} at={T.fool + 22} dur={20} d="M620 650C700 580 990 590 1040 670C1064 780 1040 910 960 922C820 940 640 930 616 850C600 780 606 700 650 636"/>
  </>}>
    <Say q={q} at={0} to={T.plane} instant size={168} text="minha IA ficou *doida*"/>
    <Say q={q} at={T.plane} to={T.wait} text="uma hora, enviava tudo *sem* *me* *perguntar*"/>
    <Say q={q} at={T.wait} to={T.look} text="na outra, ficava *parada* me esperando"/>
    <Say q={q} at={T.look} to={T.fool} text="fui ver as ordens que eu tinha dado"/>
    <Say q={q} at={T.fool} to={T.both} size={168} text="o doido era *eu*"/>
    <Say q={q} at={T.both} text="ela tentava obedecer *as* *duas*"/>
  </Page>;
}
function Ask({ q }) {
  const found = q >= T.found, up = go(q, T.found - 4, 12), done = q >= T.pick + 50;
  return <Page q={q} at={T.page2} svg={<>
    <g transform={'translate(0,' + up * -1500 + ')'}><path d="M64 560H1012V1040H900L950 1140L790 1040H64Z" fill="#fff"/></g>
    <Bot x={mix(300, 540, up)} y={mix(1320, 1400, up)} s={mix(1, .72, up)} q={q} mood={done ? 'happy' : found ? 'oh' : 'flat'} look={found ? [Math.sin(q / 8), -1] : [.7, -.9]} aL={done ? 150 + Math.sin(q / 3) * 14 : 20} aR={done ? 150 - Math.sin(q / 3) * 14 : found ? 120 : 20} hop={done ? Math.abs(Math.sin(q / 5)) * 40 : 0}/>
    {pairs.map(([a, b, lose], i) => { const y = 560 + i * 218, at = T.found + 10 + i * 14; return <g key={i}>
      <Note x={62} y={y} w={400} h={176} r={-2 + i} at={at} q={q} lines={a} size={56}/><Note x={618} y={y} w={400} h={176} r={2 - i} at={at + 5} q={q} lines={b} size={56}/>
      <Trace q={q} at={at + 10} dur={7} d={bolt(540, y + 88)} w={12}/><Trace q={q} at={T.pick + 14 + i * 13} dur={9} d={scrib(lose ? 640 : 84, y + 88, 356)} w={14}/></g>; })}
  </>}>
    <Say q={q} at={T.page2 + 8} to={T.found} text="aí eu pedi assim:"/>
    {!found && <Say q={q} at={T.write} family="Patrick Hand" size={82} top={610} left={116} width={870} lh={1.18} step={7} text="Leia as minhas regras e liste as que *se* *contradizem.* Não mude nada ainda."/>}
    <Say q={q} at={T.found} to={T.pick} text="ela achou *3* *brigas*"/>
    <Say q={q} at={T.pick} text="eu escolhi *uma* de cada"/>
  </Page>;
}
function Close({ q }) {
  const w = q - T.page3;
  return <Page q={q} at={T.page3} svg={<><path d="M64 620H1016V950H64Z" fill="#fff"/><Trace q={q} at={T.page3 + 34} dur={24} d="M50 640C300 570 860 580 1010 610C1064 700 1050 920 1000 962C700 990 220 984 60 950C20 860 26 720 84 604"/>
    <Bot x={540} y={1190} s={1} q={q} mood="happy" look={[0, .3]} aL={20} aR={148 + Math.sin(w / 3) * 22}/></>}>
    <Say q={q} at={T.page3 + 8} size={128} text="manda essa frase pra *sua* IA"/>
    <Say q={q} at={T.page3} instant family="Patrick Hand" size={66} top={662} left={112} width={870} lh={1.2} text="Leia as minhas regras e liste as que se contradizem. Não mude nada ainda."/>
    <div style={{ position: 'absolute', top: 1400, width: 1080, textAlign: 'center', fontFamily: 'Patrick Hand', fontSize: 60, color: ink }}>@hangar.dev.br</div>
  </Page>;
}
const Film = ({ q }) => <>{q < T.page2 + 18 && <Story q={q}/>}{q >= T.page2 && q < T.page3 + 18 && <Ask q={q}/>}{q >= T.page3 && <Close q={q}/>}</>;
// [efeito, segundo, volume]
const sounds = [['pop', .05, .3], ['whoosh-short', 3.4, .45], ['whoosh-short', 5.8, .25], ...[6.2, 6.8, 7.4, 8, 8.6].map(t => ['click-soft', t, .5]),
  ['pop', 11, .6], ['pop', 12.6, .6], ['impact-bass-1', 14.8, .5], ['whoosh', 19.4, .35], ...[20.5, 22, 23.4].map(t => ['typing', t, .28]), ['whoosh-short', 25.9, .3],
  ...[26.33, 26.8, 27.27].map(t => ['pop', t, .5]), ...[29.87, 30.3, 30.73].map(t => ['whoosh-short', t, .32]), ['chime', 31.1, .4], ['whoosh', 33, .35], ['sparkle', 34.2, .3]];
play(Film, { seconds: T.end / 30, sounds });
