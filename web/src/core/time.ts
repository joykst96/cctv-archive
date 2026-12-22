/** 시각 계산. 하루 안의 위치는 언제나 "자정부터 초"로 다룬다. */

export const DAY = 86_400;

export const clamp = (x: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, x));
const pad = (n: number) => String(n).padStart(2, "0");

/** 자정부터 초 → "HH:MM" 또는 "HH:MM:SS". 하루의 끝은 "00:00"이 아니라 "24:00"이다. */
export function clockLabel(sec: number, seconds = false): string {
  const s = Math.round(clamp(sec, 0, DAY));
  const hm = `${pad(Math.floor(s / 3600))}:${pad(Math.floor(s / 60) % 60)}`;
  return seconds ? `${hm}:${pad(s % 60)}` : hm;
}

/**
 * 그날 자정의 epoch ms. 자정은 **녹화한 곳**의 자정이다.
 * 보는 기기의 시간대로 잡으면 해외에서 볼 때 타임라인이 통째로 어긋난다.
 */
export function dayStart(date: string, offsetSec: number): number {
  return Date.UTC(+date.slice(0, 4), +date.slice(4, 6) - 1, +date.slice(6, 8)) - offsetSec * 1000;
}

/** 서버가 시간대를 알려 주지 못했을 때 쓴다. */
export function localOffset(date: string): number {
  return -new Date(+date.slice(0, 4), +date.slice(4, 6) - 1, +date.slice(6, 8)).getTimezoneOffset() * 60;
}

export const isoDate = (date: string) => `${date.slice(0, 4)}-${date.slice(4, 6)}-${date.slice(6, 8)}`;
export const compactDate = (iso: string) => iso.replaceAll("-", "");
