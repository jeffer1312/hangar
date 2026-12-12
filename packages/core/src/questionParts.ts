export type QuestionPart = { kind: 'text' | 'code' | 'link'; text: string; href?: string };

/** Texto puro: só HTTP(S) ganha ação; os caracteres exibidos continuam intactos. */
export function httpTextParts(text: string): QuestionPart[] {
  return splitLinks(text, true);
}

function bareLinks(text: string): QuestionPart[] {
  const out: QuestionPart[] = [];
  let last = 0;
  for (const hit of text.matchAll(/https?:\/\/[^\s<>"`“”‘’]+/gi)) {
    if (hit.index > 0 && /[\w+.\-:/]/.test(text[hit.index - 1])) continue;
    let url = hit[0];
    const pairs = { ')': '(', ']': '[', '}': '{' };
    const balance = new Map<string, number>();
    for (const char of url) {
      if ('()[]{}'.includes(char)) balance.set(char, (balance.get(char) ?? 0) + 1);
    }
    let end = url.length;
    while (end) {
      const char = url[end - 1];
      if (char in pairs) {
        const opening = pairs[char as keyof typeof pairs];
        const closings = balance.get(char)!;
        if (closings <= (balance.get(opening) ?? 0)) break;
        balance.set(char, closings - 1);
      } else if (!/[.,;:!?'…]/.test(char)) break;
      end--;
    }
    url = url.slice(0, end);
    const mark = text.slice(Math.max(0, hit.index - 2), hit.index).match(/\*+$/)?.[0];
    if (mark && url.endsWith(mark)) url = url.slice(0, -mark.length);
    try { if (!new URL(url).hostname) continue; } catch { continue; }
    if (hit.index > last) out.push({ kind: 'text', text: text.slice(last, hit.index) });
    out.push({ kind: 'link', text: url });
    last = hit.index + url.length;
  }
  if (last < text.length) out.push({ kind: 'text', text: text.slice(last) });
  return out;
}

/** Parte a pergunta em texto, código e links, preservando rótulos Markdown. */
export function questionParts(question: string): QuestionPart[] {
  return splitLinks(question, false);
}

function splitLinks(question: string, plain: boolean): QuestionPart[] {
  const out: QuestionPart[] = [];
  const tokens = /(`+)([\s\S]*?)\1|\[([^\]\n]+)\]\(/g;
  let last = 0;
  for (const hit of question.matchAll(tokens)) {
    if (hit.index < last || (plain && hit[1])) continue;
    const target = hit[1] ? null : markdownTarget(question, hit.index + hit[0].length);
    if (!hit[1] && !target) continue;
    out.push(...bareLinks(question.slice(last, hit.index)));
    if (hit[1]) out.push({ kind: 'code', text: hit[2] });
    else if (target && plain) {
      // A mensagem digitada conserva até a sintaxe. Só o destino declarado vira link.
      const start = target.from;
      out.push({ kind: 'text', text: question.slice(hit.index, start) },
        { kind: 'link', text: target.href }, { kind: 'text', text: question.slice(start + target.href.length, target.end) });
    } else if (target) out.push({ kind: 'link', text: hit[3], href: target.href });
    last = target?.end ?? hit.index + hit[0].length;
  }
  out.push(...bareLinks(question.slice(last)));
  return out;
}

function markdownTarget(text: string, start: number): { href: string; from: number; end: number } | null {
  const angle = text[start] === '<';
  const from = start + (angle ? 1 : 0);
  if (!/^https?:\/\//i.test(text.slice(from))) return null;
  let depth = 0;
  for (let i = from; i < text.length; i++) {
    const char = text[i];
    const closes = angle ? char === '>' && text[i + 1] === ')' : char === ')' && depth === 0;
    if (closes) {
      const href = text.slice(from, i);
      try { if (!new URL(href).hostname) return null; } catch { return null; }
      return { href, from, end: i + (angle ? 2 : 1) };
    }
    if (/\s|[<>]/.test(char)) return null;
    if (char === '(') depth++;
    if (char === ')') depth--;
  }
  return null;
}
