import { useEffect, useRef } from "react";
import { clockLabel, isoDate } from "../core/time.ts";
import { useViewer, useViewerState } from "./context.ts";
import { Icon } from "./Icon.tsx";

const RATES = [1, 2, 4, 16];

export function Transport() {
  const viewer = useViewer();
  const { paused, rate, breaks, date } = useViewerState((s) => s);
  const clock = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const show = () => {
      const sec = viewer.cursor;
      clock.current!.textContent = sec === null ? "--:--:--" : clockLabel(sec, true);
    };
    show();
    return viewer.onTick(show);
  }, [viewer]);

  return (
    <div className="transport">
      {/* 손짓도 마우스도 없는 TV 리모컨에서 재생을 켤 유일한 길이다. 진짜 버튼이어야 확인 키가 먹는다. */}
      <button className="btn transport-play" type="button" onClick={() => viewer.togglePlay()}>
        <Icon name={paused ? "play" : "pause"} /> {paused ? "재생" : "일시정지"}
      </button>
      <span className="transport-clock">
        <span className="transport-date">{date && isoDate(date)}</span> <span className="transport-time" ref={clock} />
      </span>
      {breaks > 0 && <span className="badge badge-warning" title="여기까지 녹화가 끊긴 횟수">끊김 {breaks}회</span>}
      <div className="chip-group transport-rates" role="group" aria-label="재생 속도">
        {RATES.map((r) => (
          <button key={r} className="chip" type="button" data-rate={r} aria-pressed={r === rate} onClick={() => viewer.setRate(r)}>{r}배</button>
        ))}
      </div>
    </div>
  );
}
