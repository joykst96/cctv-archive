import { isoDate } from "../core/time.ts";
import { useViewer, useViewerState } from "./context.ts";
import { Icon } from "./Icon.tsx";

export function TopBar() {
  const viewer = useViewer();
  const { cam, subCam, date, sidebar } = useViewerState((s) => s);
  const label = sidebar ? "사이드바 접기" : "사이드바 펼치기";
  return (
    <header className="topbar">
      <h1 className="topbar-title">CCTV 아카이브</h1>
      <span className="topbar-now">{cam && `${subCam ? `${cam} + ${subCam}` : cam} · ${isoDate(date)}`}</span>
      <button className="btn btn-ghost btn-sm topbar-sidebar" type="button" aria-pressed={!sidebar} aria-label={label} title={label} onClick={() => viewer.toggleSidebar()}>
        <Icon name="sidebar" />
      </button>
      {/* 눌렀을 때의 동작과 문구는 theme.js가 맡는다. */}
      <button className="btn btn-ghost btn-sm theme-toggle" type="button" data-theme-toggle>
        <Icon name="sun" className="theme-icon-sun" />
        <Icon name="moon" className="theme-icon-moon" />
      </button>
      {/* GET이면 링크 미리 읽기나 이미지 태그로 남을 로그아웃시킬 수 있다. */}
      <form method="post" action="/logout">
        <button className="btn btn-ghost btn-sm" type="submit">로그아웃</button>
      </form>
    </header>
  );
}
