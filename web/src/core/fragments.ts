/**
 * 재생 위치(초) ↔ 벽시계(ms).
 *
 * 단순 뺄셈이면 안 된다. 녹화가 끊긴 곳에서 잃은 시간만큼 재생 위치가 앞당겨져 있다.
 * 프래그먼트마다 적힌 시각으로 찾는다.
 */
import { clamp } from "./time.ts";

export interface Fragment {
  /** 재생 위치(초). */
  start: number;
  duration: number;
  /** 시작 시각(epoch ms). */
  programDateTime: number | null;
}

/** `key(f) <= x`인 마지막 조각. 모두 뒤에 있으면 첫 조각. */
function lastUpTo(frags: readonly Fragment[], x: number, key: (f: Fragment) => number): Fragment | null {
  let lo = 0, hi = frags.length - 1, hit = 0;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (key(frags[mid]!) <= x) { hit = mid; lo = mid + 1; } else hi = mid - 1;
  }
  return frags[hit] ?? null;
}

export function wallAt(frags: readonly Fragment[], t: number): number | null {
  const f = lastUpTo(frags, t, (f) => f.start);
  return f?.programDateTime == null ? null : f.programDateTime + (t - f.start) * 1000;
}

/** 녹화가 없는 시각이면 바로 앞 조각의 끝. */
export function mediaTimeAt(frags: readonly Fragment[], wallMs: number): number | null {
  const f = lastUpTo(frags, wallMs, (f) => f.programDateTime ?? 0);
  if (f?.programDateTime == null) return null;
  return f.start + clamp((wallMs - f.programDateTime) / 1000, 0, f.duration);
}
