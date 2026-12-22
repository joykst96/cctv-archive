/** 타임라인에 보이는 구간과 눈금. 단위는 자정부터 초. */
import { clamp, DAY } from "./time.ts";

export const MIN_SPAN = 60;
export const PRESETS = [3600, 10_800, 21_600, 43_200, DAY];

export interface View {
  from: number;
  to: number;
}

/** 확대 중에는 커서를 가운데 고정한다. 하루 전체를 볼 때는 이미 다 보이므로 고정하지 않는다. */
export function viewFor(span: number, cursor: number | null): View {
  if (span >= DAY || cursor === null) return { from: 0, to: DAY };
  return { from: cursor - span / 2, to: cursor + span / 2 };
}

export const ratioAt = (sec: number, v: View) => (sec - v.from) / (v.to - v.from);
/** 하루 밖을 눌러도 하루 안으로. */
export const secAt = (ratio: number, v: View) => clamp(v.from + ratio * (v.to - v.from), 0, DAY);

export const zoomSpan = (span: number, factor: number) => clamp(span * factor, MIN_SPAN, DAY);
/** 테이프를 왼쪽으로 끌면 나중 시각이 가운데로 온다. */
export const scrubTo = (from: number, dxRatio: number, span: number) => clamp(from - dxRatio * span, 0, DAY);

const STEPS = [10, 30, 60, 300, 900, 1800, 3600, 10_800, 21_600];

/** 화면 폭에 열 개 이하가 오는 간격. */
export const tickStep = (span: number) => STEPS.find((s) => span / s <= 10) ?? 21_600;

/** 보이는 구간의 눈금. 하루 밖에는 녹화도 시각도 없으므로 긋지 않는다. */
export function ticks(v: View): number[] {
  const step = tickStep(v.to - v.from);
  const out: number[] = [];
  for (let t = Math.ceil(Math.max(0, v.from) / step) * step; t <= Math.min(DAY, v.to); t += step) out.push(t);
  return out;
}
