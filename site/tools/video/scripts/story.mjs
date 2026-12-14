export const fps = 30;
export const formats = { horizontal: [1920, 1080], vertical: [1080, 1920] };

function inside(rect, [left, top, width, height]) {
  if (!Array.isArray(rect) || rect.length !== 4 || !rect.every(Number.isSafeInteger)) return false;
  const [x, y, w, h] = rect;
  return x >= left && y >= top && w > 0 && h > 0 && x + w <= left + width && y + h <= top + height;
}

const lines = value => Array.isArray(value) && value.length && value.every(s => typeof s === 'string' && s.trim());

export function prepare(scenes, catalog, inspect) {
  if (!Array.isArray(scenes) || !scenes.length) throw new Error('Roteiro sem cenas');
  let from = 0;
  return scenes.map((scene, index) => {
    const { clip, start, duration, title, captions } = scene;
    const fail = reason => { throw new Error(`Cena ${index + 1} (${clip}): ${reason}`); };
    if (!Object.hasOwn(catalog, clip)) fail('tomada inexistente');
    const source = catalog[clip];
    const frames = Math.round(duration * fps);
    if (!Number.isFinite(duration) || frames < 1) fail('duração inválida');
    if (!lines(title) || title.length > 2 || !lines(captions)) fail('título ou legendas inválidos');
    if (scene.style !== undefined && !lines([scene.style])) fail('estilo de voz inválido');
    const media = inspect(source.file);
    if (![source.duration, media.duration].every(Number.isFinite) ||
        Math.abs(source.duration - media.duration) > 1 / fps) fail('duração mudou, revise o catálogo');
    if (!Number.isFinite(start) || start < 0 || start + frames / fps > media.duration + 0.0001) {
      fail('intervalo fora da gravação');
    }
    if (!inside(source.safe, [0, 0, media.width, media.height])) fail('área segura inválida');
    for (const format of Object.keys(formats)) {
      if (!inside(scene[format], source.safe)) fail(`recorte ${format} fora da área segura`);
    }
    const result = { ...scene, from, frames, file: source.file };
    from += frames;
    return result;
  });
}
