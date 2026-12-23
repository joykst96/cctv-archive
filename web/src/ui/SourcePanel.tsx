import { compactDate, isoDate } from "../core/time.ts";
import { Calendar } from "./Calendar.tsx";
import { useViewer, useViewerState } from "./context.ts";
import { Icon } from "./Icon.tsx";

/** 무엇을 볼지. 고르면 바로 불러온다. */
export function SourcePanel() {
  const viewer = useViewer();
  const { cameras, cam, subCam, date } = useViewerState((s) => s);
  const dates = cameras.find((c) => c.name === cam)?.dates ?? [];
  const [first, last] = [dates[0], dates[dates.length - 1]];
  return (
    <section className="source" aria-label="녹화 선택">
      <div className="source-row">
        <label className="field">
          <span className="label">카메라</span>
          <select className="input source-cam" value={cam} onChange={(e) => viewer.chooseCamera(e.target.value)}>
            {cameras.map((c) => <option key={c.name} value={c.name}>{c.name} ({c.dates.length}일)</option>)}
          </select>
        </label>
        {/* 좁은 화면 전용. 폰은 기기의 날짜 고르기가 달력보다 낫다. */}
        <label className="field source-date">
          <span className="label">날짜</span>
          <input className="input" type="date" value={date && isoDate(date)} min={first && isoDate(first)} max={last && isoDate(last)} onChange={(e) => viewer.chooseDate(compactDate(e.target.value))} />
        </label>
        <button className="btn btn-secondary source-refresh" type="button" aria-label="새로고침" title="새로 녹화된 것까지 다시 불러오기" onClick={() => void viewer.refresh()}>
          <Icon name="refresh" /><span className="source-refresh-text">새로고침</span>
        </button>
      </div>
      {/* 넓은 화면 전용. 1440p 두 개를 동시에 푸는 것은 폰에 무리다. */}
      <label className="field wide-only">
        <span className="label">멀티뷰 (오른쪽)</span>
        <select className="input source-sub" value={subCam} onChange={(e) => viewer.chooseSub(e.target.value)}>
          <option value="">끄기</option>
          {cameras.map((c) => <option key={c.name} value={c.name} disabled={c.name === cam}>{c.name}</option>)}
        </select>
      </label>
      {date && <div className="wide-only"><Calendar key={date} dates={dates} selected={date} onSelect={(d) => viewer.chooseDate(d)} /></div>}
    </section>
  );
}
