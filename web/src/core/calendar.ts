/** 달력. 날짜는 YYYYMMDD 문자열. */
export interface Month {
  year: number;
  /** 1–12 */
  month: number;
}

export const monthOf = (date: string): Month => ({ year: +date.slice(0, 4), month: +date.slice(4, 6) });

export function shiftMonth({ year, month }: Month, delta: number): Month {
  const n = year * 12 + (month - 1) + delta;
  return { year: Math.floor(n / 12), month: (n % 12) + 1 };
}

/** 일요일부터 센 칸. 1일 앞의 빈칸은 null. */
export function monthDays({ year, month }: Month): (string | null)[] {
  const lead = new Date(Date.UTC(year, month - 1, 1)).getUTCDay();
  const count = new Date(Date.UTC(year, month, 0)).getUTCDate();
  const prefix = `${year}${String(month).padStart(2, "0")}`;
  return [...Array<null>(lead).fill(null), ...Array.from({ length: count }, (_, i) => prefix + String(i + 1).padStart(2, "0"))];
}

/** 고른 날짜가 이 카메라에 없으면 가장 최근 날짜. */
export const availableDate = (wanted: string, dates: readonly string[]) =>
  dates.includes(wanted) ? wanted : (dates[dates.length - 1] ?? wanted);
