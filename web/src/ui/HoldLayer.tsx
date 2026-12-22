import { useEffect, useRef } from "react";
import { StageGesture } from "../core/gesture.ts";
import { NO_ZOOM, panTo, zoomAt, type Zoom } from "../core/zoom.ts";
import { SEEK_STEP } from "../state/Viewer.ts";
import { useViewer, useViewerState } from "./context.ts";

const EDGE = 0.2;

/**
 * 영상 위에서 손짓을 받는 투명한 막. 아래쪽 띠는 비워 둔다. 거기 브라우저의 재생 막대가 있다.
 *
 * 확대는 `<video>`가 아니라 감싼 `target`에 건다. `<video>`에 직접 걸면 Chrome이 멈춘 화면을 검게 만든다.
 */
export function HoldLayer({ target, onCenterDoubleTap }: { target: { current: HTMLDivElement | null }; onCenterDoubleTap(): void }) {
  const viewer = useViewer();
  const zoomed = useViewerState((s) => s.zoomed);
  const layer = useRef<HTMLDivElement>(null);
  const center = useRef(onCenterDoubleTap);
  useEffect(() => {
    center.current = onCenterDoubleTap;
  });

  useEffect(() => {
    const el = layer.current!, wrap = target.current!;
    let zoom: Zoom = NO_ZOOM, panFrom = NO_ZOOM;
    const show = (z: Zoom) => {
      zoom = z;
      wrap.style.transform = z.scale > 1 ? `translate(${z.x}px, ${z.y}px) scale(${z.scale})` : "";
      viewer.setZoomed(z.scale > 1);
    };
    const size = () => ({ width: wrap.offsetWidth, height: wrap.offsetHeight });
    const zoomBy = (factor: number, clientX: number, clientY: number) => {
      const box = wrap.parentElement!.getBoundingClientRect();
      show(zoomAt(zoom, factor, clientX - box.left - box.width / 2, clientY - box.top - box.height / 2, size()));
    };
    const gesture = new StageGesture({
      tap: () => viewer.togglePlay(),
      doubleTap(x) {
        const box = el.getBoundingClientRect();
        const at = (x - box.left) / box.width;
        if (at < EDGE) viewer.nudge(-SEEK_STEP);
        else if (at > 1 - EDGE) viewer.nudge(SEEK_STEP);
        else center.current();
      },
      hold: (on) => viewer.hold(on),
      pan(dx, dy, start) {
        if (start) panFrom = zoom;
        else show(panTo(zoom, panFrom.x + dx, panFrom.y + dy, size()));
      },
      pinch: zoomBy,
      zoomed: () => zoom.scale > 1,
    });

    const stop = new AbortController();
    const { signal } = stop;
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      el.setPointerCapture(e.pointerId);
      gesture.down(e.pointerId, e.clientX, e.clientY);
    }, { signal });
    el.addEventListener("pointermove", (e) => gesture.move(e.pointerId, e.clientX, e.clientY), { signal });
    el.addEventListener("pointerup", (e) => {
      viewer.focusVideo(); // 이어서 방향키로 5초씩 옮길 수 있게
      gesture.up(e.pointerId, e.timeStamp);
    }, { signal });
    // 전화가 오거나 창을 벗어나면 배속이 걸린 채로 남으면 안 된다.
    el.addEventListener("pointercancel", (e) => gesture.cancel(e.pointerId), { signal });
    el.addEventListener("lostpointercapture", (e) => gesture.cancel(e.pointerId), { signal });
    window.addEventListener("blur", () => gesture.reset(), { signal });
    // 꾹 누르면 뜨는 영상 저장 메뉴를 막는다.
    el.addEventListener("contextmenu", (e) => e.preventDefault(), { signal });
    el.addEventListener("wheel", (e) => {
      e.preventDefault();
      zoomBy(e.deltaY < 0 ? 1.1 : 1 / 1.1, e.clientX, e.clientY);
    }, { signal, passive: false });
    return () => {
      stop.abort();
      gesture.reset();
      show(NO_ZOOM);
    };
  }, [viewer, target]);

  return <div ref={layer} className="hold-layer" data-zoomed={zoomed} />;
}
