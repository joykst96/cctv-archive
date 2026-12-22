import { useEffect } from "react";
import { SEEK_STEP, type Viewer } from "../state/Viewer.ts";
import { useStore } from "../state/store.ts";
import { ViewerContext } from "./context.ts";
import { SettingsPanel } from "./SettingsPanel.tsx";
import { SourcePanel } from "./SourcePanel.tsx";
import { Stages } from "./Stages.tsx";
import { Timeline } from "./Timeline.tsx";
import { TopBar } from "./TopBar.tsx";
import { Transport } from "./Transport.tsx";

/** 영상이나 타임라인에 초점이 있을 때만 좌우 방향키로 옮긴다. 버튼 사이를 다닐 때는 건드리지 않는다. */
function useArrowKeys(viewer: Viewer) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.key !== "ArrowLeft" && e.key !== "ArrowRight") || e.ctrlKey || e.altKey || e.metaKey) return;
      if (!document.activeElement?.closest(".stages, .timeline-track")) return;
      e.preventDefault();
      e.stopPropagation();
      viewer.nudge(e.key === "ArrowLeft" ? -SEEK_STEP : SEEK_STEP);
    };
    // capture로 먼저 잡는다. 브라우저 재생 막대가 먼저 받으면 크게 건너뛰고 이벤트를 삼킨다.
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [viewer]);
}

export function App({ viewer }: { viewer: Viewer }) {
  const sidebar = useStore(viewer.store, (s) => s.sidebar);
  useArrowKeys(viewer);
  return (
    <ViewerContext value={viewer}>
      <TopBar />
      <main className="viewer" data-sidebar={sidebar ? "on" : "off"}>
        <SourcePanel />
        <section className="playback" aria-label="재생">
          <Stages />
          <Transport />
          <Timeline />
        </section>
        <SettingsPanel />
      </main>
    </ViewerContext>
  );
}
