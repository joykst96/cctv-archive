import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Timeline as Data } from "../api/client.ts";
import { TrackGesture } from "../core/gesture.ts";
import { clockLabel, DAY } from "../core/time.ts";
import { PRESETS, ratioAt, scrubTo, secAt, tickStep, ticks, viewFor, zoomSpan } from "../core/timelineView.ts";
import { useViewer, useViewerState } from "./context.ts";

const percent = (x: number) => `${x * 100}%`;
const LEGEND = [["recorded", "녹화"], ["stall", "공백"], ["restart", "재시작"]] as const;

/** 카메라 하나의 하루. 하루 전체 좌표로 한 번만 그리고, 재생 중에는 바깥의 테이프만 민다. */
function Lane({ data }: { data: Data }) {
  return (
    <div className="lane">
      <span className="lane-bar" data-kind="recorded" style={{ left: percent(data.first / DAY), width: percent((data.last - data.first) / DAY) }} />
      {data.gaps.map((g) => (
        <span key={g.from} className="lane-bar" data-kind={g.kind} style={{ left: percent(g.from / DAY), width: percent((g.to - g.from) / DAY) }}
          title={`${data.cam} ${clockLabel(g.from, true)} · ${(g.to - g.from).toFixed(1)}초 ${g.kind === "restart" ? "재시작" : "공백"}`} />
      ))}
    </div>
  );
}

export function Timeline() {
  const viewer = useViewer();
  const { timeline, subTimeline, span, scrubbing } = useViewerState((s) => s);
  const [marks, setMarks] = useState<number[]>([]);
  const root = useRef<HTMLDivElement>(null);
  const track = useRef<HTMLDivElement>(null);
  const range = useRef<HTMLSpanElement>(null);
  const bubble = useRef<HTMLDivElement>(null);

  // 재생 중 초당 네 번 돈다. React를 거치지 않고 위치만 바꾼다. 눈금은 새 것이 들어올 때만 다시 그린다.
  useLayoutEffect(() => {
    const place = () => {
      const { cursor } = viewer;
      const view = viewFor(span, cursor);
      const style = root.current!.style;
      style.setProperty("--tape-left", percent(ratioAt(0, view)));
      style.setProperty("--tape-width", percent(DAY / span));
      style.setProperty("--cursor", percent(cursor === null ? -1 : ratioAt(cursor, view)));
      range.current!.textContent = `${clockLabel(view.from, span < 1800)} – ${clockLabel(view.to, span < 1800)}`;
      const slider = track.current!;
      slider.setAttribute("aria-valuenow", String(Math.round(cursor ?? 0)));
      slider.setAttribute("aria-valuetext", cursor === null ? "재생 전" : clockLabel(cursor, true));
      bubble.current!.textContent = cursor === null ? "" : clockLabel(cursor, true);
      const next = ticks(view);
      setMarks((now) => (now.length === next.length && now[0] === next[0] && now[1] === next[1] ? now : next));
    };
    place();
    return viewer.onTick(place);
  }, [viewer, span, timeline, subTimeline]);

  useEffect(() => {
    const el = track.current!;
    let from = 0;
    const span = () => viewer.store.get().span;
    const zoom = (factor: number) => viewer.setSpan(zoomSpan(span(), factor));
    const gesture = new TrackGesture({
      tap(x) {
        const box = el.getBoundingClientRect();
        viewer.scrub(secAt((x - box.left) / box.width, viewFor(span(), viewer.cursor)));
        viewer.commitScrub();
      },
      drag: (dx) => viewer.scrub(scrubTo(from, dx / el.clientWidth, span())),
      drop: () => viewer.commitScrub(),
      cancel: () => viewer.cancelScrub(),
      pinch: (factor) => zoom(1 / factor),
    });
    const stop = new AbortController();
    const { signal } = stop;
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      el.setPointerCapture(e.pointerId);
      from = viewer.cursor ?? DAY / 2;
      gesture.down(e.pointerId, e.clientX);
    }, { signal });
    el.addEventListener("pointermove", (e) => gesture.move(e.pointerId, e.clientX), { signal });
    el.addEventListener("pointerup", (e) => gesture.up(e.pointerId), { signal });
    el.addEventListener("pointercancel", (e) => gesture.cancel(e.pointerId), { signal });
    el.addEventListener("wheel", (e) => {
      e.preventDefault();
      zoom(e.deltaY > 0 ? 1.25 : 0.8);
    }, { signal, passive: false });
    return () => stop.abort();
  }, [viewer]);

  const withSeconds = tickStep(span) < 60;
  return (
    <div className="timeline" ref={root}>
      <div className="timeline-bubble" ref={bubble} hidden={!scrubbing} />
      <div className="timeline-track" ref={track} tabIndex={0} role="slider" aria-label="재생 시각. 좌우 방향키로 5초씩 이동" aria-valuemin={0} aria-valuemax={DAY}>
        <div className="timeline-tape timeline-lanes">
          {timeline && <Lane data={timeline} />}
          {subTimeline && <Lane data={subTimeline} />}
        </div>
        <div className="timeline-cursor" />
      </div>
      <div className="timeline-ruler" aria-hidden="true">
        <div className="timeline-tape">
          {marks.map((t) => <span key={t} className="timeline-tick" style={{ left: percent(t / DAY) }}>{clockLabel(t, withSeconds)}</span>)}
        </div>
      </div>
      <div className="timeline-foot">
        <div className="chip-group timeline-presets" role="group" aria-label="타임라인 확대">
          {PRESETS.map((s) => (
            <button key={s} className="chip" type="button" data-span={s} aria-pressed={s === span} onClick={() => viewer.setSpan(s)}>{s / 3600}시간</button>
          ))}
        </div>
        <div className="timeline-meta">
          <span className="timeline-range" ref={range} />
          {timeline && subTimeline && <span>위 {timeline.cam} / 아래 {subTimeline.cam}</span>}
          {LEGEND.map(([kind, name]) => <span key={kind} className="legend"><i className="legend-swatch" data-kind={kind} />{name}</span>)}
        </div>
      </div>
    </div>
  );
}
