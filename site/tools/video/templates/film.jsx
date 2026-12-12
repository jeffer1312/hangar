import React from 'react';
import {
  AbsoluteFill, Composition, Easing, getInputProps, interpolate, OffthreadVideo,
  registerRoot, Sequence, staticFile, useCurrentFrame, useVideoConfig,
} from 'remotion';

const ink = '#042E32';
const mint = '#87F6CA';
const center = { display: 'flex', alignItems: 'center', justifyContent: 'center' };
const enter = frame => interpolate(frame, [0, 17], [0, 1], {
  easing: Easing.out(Easing.cubic), extrapolateLeft: 'clamp', extrapolateRight: 'clamp',
});

function Mark({ size }) {
  return <svg width={size} height={size} viewBox="0 0 200 200" fill="none" stroke="currentColor"
    strokeWidth="17" strokeLinecap="round">
    <path d="M33.49 132.44A74 74 0 1 1 166.51 132.44M56.96 109.15A44 44 0 1 1 143.04 109.15"/>
  </svg>;
}

function Scene({ scene, id, index }) {
  const frame = useCurrentFrame();
  const vertical = id === 'vertical';
  const dark = index % 2 === 1;
  const accent = dark ? mint : '#00765D';
  const [, , w, h] = scene[id];
  const scale = Math.min((vertical ? 924 : 1050) / w, (vertical ? 916 : 738) / h);
  const progress = frame / scene.frames;
  const seconds = frame / useVideoConfig().fps;
  const cue = scene.starts
    ? scene.starts.findLastIndex(start => start <= seconds)
    : Math.floor(progress * scene.captions.length);
  const caption = seconds >= scene.voiceEnd ? null : scene.captions[cue];
  return <AbsoluteFill style={{
    color: dark ? 'white' : ink,
    background: dark ? 'radial-gradient(ellipse at 10% 110%,#09675b,#042e32 65%)'
      : 'radial-gradient(ellipse at 80% 110%,#a1ffdd,white 62%)',
  }}>
    <div style={{ ...center, position: 'absolute', left: 76, top: vertical ? 95 : 40,
      gap: 12, fontWeight: 705, fontSize: 48, letterSpacing: -2 }}><Mark size={68}/>Hangar</div>
    <div style={{ position: 'absolute', left: 78, top: vertical ? 252 : 382,
      width: vertical ? 935 : 640, fontWeight: 680, lineHeight: 1.04, letterSpacing: '-.05em' }}>
      {scene.title.map((line, i) => {
        const amount = enter(frame - i * 3);
        return <div key={i} style={{ color: i ? accent : undefined, opacity: amount,
          fontSize: Math.min(vertical ? 112 : 85, (vertical ? 1600 : 1090) / line.length),
          transform: `translateY(${(1 - amount) * 48}px)` }}>{line}</div>;
      })}
    </div>
    <div style={{ ...center, position: 'absolute', left: vertical ? 0 : 770, top: vertical ? 557 : 142,
      width: 1080, height: vertical ? 916 : 738 }}>
      <div style={{ width: w * scale, height: h * scale, borderRadius: 32, overflow: 'hidden',
        boxShadow: '0 30px 75px #001e2236', transform: `scale(${0.94 + enter(frame) * .06})` }}>
        <OffthreadVideo src={staticFile(`${id}-${index}.mp4`)} muted
          style={{ width: '100%', height: '100%', transform: `scale(${1 + .025 * progress})` }}/>
      </div>
    </div>
    {caption && <div style={{ ...center, position: 'absolute', bottom: vertical ? 244 : 61, width: '100%' }}>
      <div style={{ background: dark ? '#011D21' : ink, color: 'white', borderRadius: 26,
        maxWidth: '82%', padding: '17px 29px', textAlign: 'center', fontSize: 40,
        fontWeight: 510, letterSpacing: -1, textWrap: 'balance' }}>{caption}</div>
    </div>}
  </AbsoluteFill>;
}

function Closing() {
  const frame = useCurrentFrame();
  return <AbsoluteFill style={{ ...center, background: ink, color: mint }}>
    <Mark size={208}/>
    <div style={{ fontSize: 180, letterSpacing: -10, fontWeight: 690, color: 'white' }}>Hangar</div>
    <div style={{ fontSize: 56, fontWeight: 620, marginTop: 74, opacity: enter(frame - 8) }}>hangar.dev.br</div>
  </AbsoluteFill>;
}

function Film({ id, scenes }) {
  const { fps, durationInFrames } = useVideoConfig();
  return <AbsoluteFill style={{ fontFamily: 'Inter, sans-serif', background: ink }}>
    <style>{`@font-face{font-family:Inter;src:url("${staticFile('inter.woff2')}");font-weight:100 900}`}</style>
    {scenes.map((scene, index) => <Sequence key={index} from={scene.from} durationInFrames={scene.frames}>
      <Scene scene={scene} id={id} index={index}/>
    </Sequence>)}
    <Sequence from={durationInFrames - 3 * fps}><Closing/></Sequence>
  </AbsoluteFill>;
}

function Root() {
  const { width, height, fps, frames } = getInputProps();
  return <Composition id="Hangar" component={Film} width={width} height={height} fps={fps} durationInFrames={frames}/>;
}

registerRoot(Root);
