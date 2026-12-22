import { useState } from "react";
import { monthDays, monthOf, shiftMonth } from "../core/calendar.ts";
import { Icon } from "./Icon.tsx";

const WEEKDAYS = ["일", "월", "화", "수", "목", "금", "토"];

/** 녹화가 있는 날만 누를 수 있다. 없는 날은 눌러도 볼 것이 없다. */
export function Calendar({ dates, selected, onSelect }: { dates: readonly string[]; selected: string; onSelect(date: string): void }) {
  // 달은 넘겨 보는 동안만 따로 논다. 날짜가 바뀌면 부모가 key로 다시 만든다.
  const [month, setMonth] = useState(() => monthOf(selected));
  const recorded = new Set(dates);
  return (
    <div className="calendar">
      <div className="calendar-head">
        <button className="icon-btn" type="button" aria-label="이전 달" onClick={() => setMonth(shiftMonth(month, -1))}><Icon name="previous" /></button>
        <span className="calendar-title" aria-live="polite">{month.year}년 {month.month}월</span>
        <button className="icon-btn" type="button" aria-label="다음 달" onClick={() => setMonth(shiftMonth(month, 1))}><Icon name="next" /></button>
      </div>
      <div className="calendar-grid">
        {WEEKDAYS.map((d) => <span key={d} className="calendar-weekday">{d}</span>)}
        {monthDays(month).map((date, i) =>
          date === null ? <span key={i} /> : (
            <button key={date} type="button" className="calendar-day" disabled={!recorded.has(date)} aria-pressed={date === selected} onClick={() => onSelect(date)}>
              {+date.slice(6)}
            </button>
          ),
        )}
      </div>
    </div>
  );
}
