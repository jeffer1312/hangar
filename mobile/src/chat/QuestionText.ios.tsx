import { StyleSheet, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { openTextLink } from './openTextLink';
import { questionParts } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import type { QuestionTextProps } from './QuestionText';

// O Text do iOS copia o parágrafo inteiro. A conversa já usa UITextView para selecionar trechos.
export function QuestionText({ children, style, codeStyle, onLinkError, linkColor }: QuestionTextProps) {
  const { theme } = useUnistyles();
  const { color, fontFamily, fontSize, fontWeight, lineHeight, flex } = StyleSheet.flatten(style) ?? {};
  const code = StyleSheet.flatten(codeStyle);
  const markdown = questionParts(children).map((part) => {
    if (part.kind === 'code') return inlineCode(part.text);
    if (part.kind === 'link') return '[' + literal(part.text) + '](<' + literal(part.href ?? part.text) + '>)';
    return literal(part.text);
  }).join('');
  const text = <EnrichedMarkdownText selectable markdown={markdown}
    selectionMenuConfig={{ copy: { label: m.selection_copy() }, copyAsMarkdown: { enabled: false } }}
    markdownStyle={{
      paragraph: { color: String(color), fontFamily, fontSize, fontWeight: String(fontWeight ?? 'normal'), lineHeight, marginTop: 0, marginBottom: 0 },
      link: { color: linkColor ?? theme.tokens.accent.base, underline: true },
      code: { fontFamily: code?.fontFamily, fontSize: code?.fontSize, color: String(color), backgroundColor: String(code?.backgroundColor ?? 'transparent') },
    }}
    onLinkPress={({ url }) => openTextLink(url, onLinkError)}
  />;
  return flex ? <View style={{ flex }}>{text}</View> : text;
}

// Uma crase interna não pode encerrar o exemplo e transformar seu conteúdo em link.
function inlineCode(text: string) {
  let length = 1;
  for (const run of text.matchAll(/`+/g)) length = Math.max(length, run[0].length + 1);
  const fence = '`'.repeat(length);
  const pad = /^`|`$/.test(text) || (text.startsWith(' ') && text.endsWith(' ') && text.trim()) ? ' ' : '';
  return fence + pad + text + pad + fence;
}

// O conteúdo da pergunta é literal, inclusive marcação, caminhos e recuo de código.
function literal(text: string) {
  return text.replace(/[!-/:-@\[-`{-~]/g, '\\$&').replace(/^ +/gm, (s) => '&#32;'.repeat(s.length)).replace(/\r?\n/g, '  \n');
}
