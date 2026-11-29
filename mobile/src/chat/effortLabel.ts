import * as m from '../paraglide/messages';

const LEVEL: Record<string, () => string> = {
  low: m.reasoning_level_low, medium: m.reasoning_level_medium, high: m.reasoning_level_high,
  xhigh: m.reasoning_level_xhigh, max: m.reasoning_level_max, ultra: m.reasoning_level_ultra,
};

export const effortLabel = (lv: string) => LEVEL[lv.toLowerCase()]?.() ?? lv.charAt(0).toUpperCase() + lv.slice(1);
