import type { ComponentType } from 'react';
import { Text, type ViewProps, type StyleProp, type TextProps, type TextStyle } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { httpTextParts, questionParts } from '@hangar/core';
import { openTextLink } from './openTextLink';

// O Text nativo recebe o fim do toque, mas a tipagem expõe o evento só na View.
const LinkText: ComponentType<TextProps & Pick<ViewProps, 'onTouchEnd'>> = Text;

interface Props extends Omit<TextProps, 'children'> {
  children: string;
  plain?: boolean;
  onLinkError?: (message: string) => void;
  onLinkLongPress?: () => void;
  linkColor?: string;
  codeStyle?: StyleProp<TextStyle>;
}

/** Texto selecionável: tocar num endereço não aciona o controle que o contém. */
export function InlineText({ children, plain, onLinkError, onLinkLongPress, linkColor, codeStyle, ...props }: Props) {
  const { theme } = useUnistyles();
  const parts = plain ? httpTextParts(children) : questionParts(children);
  if (parts.length === 1 && parts[0].kind === 'text') return <Text selectable {...props}>{children}</Text>;
  return <Text selectable {...props}>{parts.map((part, i) => {
    if (part.kind === 'text') return part.text;
    if (part.kind === 'code') return <Text key={i} style={[{ fontFamily: theme.base.fontMono }, codeStyle]}>{part.text}</Text>;
    return <LinkText key={i} accessibilityRole="link"
      onTouchEnd={event => event.stopPropagation()}
      style={{ color: linkColor ?? theme.tokens.accent.base, textDecorationLine: 'underline' }}
      onLongPress={(event) => { event.stopPropagation(); onLinkLongPress?.(); }}
      onPress={(event) => { event.stopPropagation(); openTextLink(part.href ?? part.text, onLinkError); }}
    >{part.text}</LinkText>;
  })}</Text>;
}
