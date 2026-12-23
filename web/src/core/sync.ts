/**
 * 두 화면을 같은 시각에 맞춘다.
 *
 * 작은 어긋남을 seek으로 고치면 안 된다. seek 한 번이 2MB 조각을 다시 받는다.
 * 크게 벌어졌을 때만 seek하고, 나머지는 재생 속도를 살짝 틀어 흡수한다.
 */
import { clamp } from "./time.ts";

export const SEEK_ABOVE_SEC = 0.4;
export const MAX_NUDGE = 0.05;

export interface SyncStep {
  seek: boolean;
  rate: number;
  /** 양수면 따라가는 쪽이 앞섰다. */
  drift: number;
}

export function syncStep(leadMs: number, followMs: number, rate: number): SyncStep {
  const drift = (followMs - leadMs) / 1000;
  if (Math.abs(drift) > SEEK_ABOVE_SEC) return { seek: true, rate, drift };
  return { seek: false, rate: rate * (1 - clamp(drift, -MAX_NUDGE, MAX_NUDGE)), drift };
}

/** 하루 중 녹화가 있는 범위. 단위는 자정부터 초. */
export interface Recorded {
  first: number;
  last: number;
  gaps: readonly { from: number; to: number }[];
}

/**
 * `sec` 이후 처음으로 녹화가 있는 시각. 녹화 중이면 그대로, 더 없으면 null.
 *
 * 재생목록만 봐서는 모른다. 빈 구간도 재생 시간에는 들어 있어 "있다"고 나온다.
 */
export function nextRecorded(r: Recorded, sec: number): number | null {
  if (sec < r.first) return r.first;
  if (sec > r.last) return null;
  return r.gaps.find((g) => g.from <= sec && sec < g.to)?.to ?? sec;
}
