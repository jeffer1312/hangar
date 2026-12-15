import { Pressable, Text } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import { openTextLink } from '../../chat/openTextLink';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';

const titles = {
  tutorials: m.tutorials_all,
  'tutorial-first-chat': m.tutorials_first_chat,
  'tutorial-connect': m.tutorials_connect,
};

export function TutorialLink({ topic }: { topic: keyof typeof titles }) {
  const { accentText } = useSettingsColors();
  const label = titles[topic]();
  const open = () => {
    const path = getLocale() === 'en' ? '/en/' : '/';
    openTextLink(`https://hangar.dev.br${path}#${topic}`);
  };
  return (
    <Pressable accessibilityRole="link" accessibilityLabel={label} onPress={open}
      style={({ pressed }) => [styles.link, pressed && styles.pressed]}>
      <Icon name="Play" size={15} color={accentText} />
      <Text style={[styles.label, { color: accentText }]}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  link: { alignSelf: 'center', flexDirection: 'row', alignItems: 'center', justifyContent: 'center',
    minHeight: 44, gap: theme.base.space[2], paddingHorizontal: theme.base.space[2] },
  label: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, textAlign: 'center' },
  pressed: { opacity: 0.6 },
}));
