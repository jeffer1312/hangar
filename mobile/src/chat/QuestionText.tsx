import { Text, type StyleProp, type TextStyle } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { questionParts } from '@hangar/core';

export interface QuestionTextProps {
  children: string;
  style: StyleProp<TextStyle>;
  codeStyle?: StyleProp<TextStyle>;
  onLinkPress?: (url: string) => void;
}

export function QuestionText({ children, style, codeStyle, onLinkPress }: QuestionTextProps) {
  const { theme } = useUnistyles();
  if (!onLinkPress) return <Text selectable style={style}>{children}</Text>;
  return <Text selectable style={style}>{questionParts(children).map((part, i) => {
    if (part.kind === 'code') return <Text key={i} style={codeStyle}>{part.text}</Text>;
    if (part.kind === 'link') return <Text key={i} accessibilityRole="link"
      style={{ color: theme.tokens.accent.base, textDecorationLine: 'underline' }}
      onLongPress={(e) => e.stopPropagation()}
      onPress={(e) => { e.stopPropagation(); onLinkPress(part.text); }}>{part.text}</Text>;
    return part.text;
  })}</Text>;
}
