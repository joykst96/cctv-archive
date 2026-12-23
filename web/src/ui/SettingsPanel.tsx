import { HOLD_RATES } from "../state/settings.ts";
import { useViewer, useViewerState } from "./context.ts";

export function SettingsPanel() {
  const viewer = useViewer();
  const { holdRate, phase, message, subError, drift } = useViewerState((s) => s);
  return (
    <section className="settings" aria-label="재생 설정">
      <div className="settings-status" role="status">
        <span className={phase === "ready" ? "badge badge-success" : phase === "error" ? "badge badge-danger" : "badge"}>{message}</span>
        {subError && <span className="badge badge-danger">{subError}</span>}
        {drift !== null && <span className="badge" title="두 화면의 시각 차이">차이 {drift.toFixed(2)}초</span>}
      </div>
      <label className="settings-hold">
        <span className="label">영상을 꾹 누르면</span>
        <select className="input" value={holdRate} onChange={(e) => viewer.setHoldRate(+e.target.value)}>
          {HOLD_RATES.map((r) => <option key={r} value={r}>{r}배속</option>)}
        </select>
      </label>
      <p className="settings-note">16배속은 데이터를 많이 씁니다. 멀리 갈 때는 타임라인을 누르는 편이 빠릅니다.</p>
    </section>
  );
}
