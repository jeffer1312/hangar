import {
  ASSISTANT_VIDEO_LENGTH, ASSISTANT_VIDEO_POSTER, ASSISTANT_VIDEO_URL,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { TutorialVideo } from '../privateMemory/MemoryVideo';
import { useAssistantVideoSeen } from '../privateMemory/memoryVideoSeen';

/** O tutorial de como configurar o Assistente, no "Como funciona" de Configurações › Assistente. */
export function AssistantVideo() {
  const seen = useAssistantVideoSeen((s) => s.seen);
  return <TutorialVideo clip={{ url: ASSISTANT_VIDEO_URL, poster: ASSISTANT_VIDEO_POSTER, length: ASSISTANT_VIDEO_LENGTH, seen,
    title: m.assistant_video_title, caption: m.mobile_assistant_video_caption, pill: m.mobile_assistant_video_pill,
    label: m.mobile_assistant_video_label, pillLabel: m.mobile_assistant_video_pill_label }} />;
}
