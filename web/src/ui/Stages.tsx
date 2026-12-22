import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { fitStages } from "../core/layout.ts";
import type { Flash, Side } from "../state/Viewer.ts";
import { useViewer, useViewerState } from "./context.ts";
import { HoldLayer } from "./HoldLayer.tsx";
import { Icon } from "./Icon.tsx";

/** app.css의 넓은 화면 기준과 같다. */
const WIDE = "(min-width: 64rem)";
/** 가로로 눕힌 폰에서 영상이 화면을 넘지 않게. */
const NARROW_MAX = 0.85;

type AppleVideo = HTMLVideoElement & { webkitEnterFullscreen?(): void };

export function Stages() {
  const viewer = useViewer();
  const { cam, subCam, date, focus, zoomed, phase, message, holding, holdRate, stageVh } = useViewerState((s) => s);
  const root = useRef<HTMLDivElement>(null);
  const mainVideo = useRef<HTMLVideoElement>(null), subVideo = useRef<HTMLVideoElement>(null);
  const mainWrap = useRef<HTMLDivElement>(null), subWrap = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const active: Side = focus ?? "main";
  const count = subCam && !focus ? 2 : 1;

  // 자식의 effect(HoldLayer)보다 늦게 돌아도 된다. 재생기는 누르기 전까지 쓰이지 않는다.
  useEffect(() => viewer.attach(mainVideo.current!, subVideo.current!), [viewer]);

  useLayoutEffect(() => {
    const el = root.current!;
    const fit = () => {
      const fixedHeight = matchMedia(WIDE).matches || document.fullscreenElement === el;
      const height = fixedHeight ? el.clientHeight : window.innerHeight * NARROW_MAX;
      const next = fitStages(el.clientWidth, height, count, parseFloat(getComputedStyle(el).columnGap) || 0);
      setSize((now) => (now.width === next.width && now.height === next.height ? now : next));
    };
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(el);
    window.addEventListener("resize", fit);
    document.addEventListener("fullscreenchange", fit);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", fit);
      document.removeEventListener("fullscreenchange", fit);
    };
  }, [count, stageVh]);

  /** 언제나 한 단계 크게: 2분할 → 한쪽 → 전체화면. 전체화면에서는 한 단계 되돌린다. */
  const enlarge = () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (count === 2) viewer.setFocus(active);
    else if (document.fullscreenEnabled) root.current!.requestFullscreen().catch(() => {});
    else (mainVideo.current as AppleVideo).webkitEnterFullscreen?.(); // iPhone은 영상만 전체화면이 된다
  };

  const overlay = (side: Side) => side === active && (
    <>
      {/* 화면이 바뀌면 확대도 풀린다. */}
      <HoldLayer key={`${side} ${cam} ${date} ${subCam}`} target={side === "main" ? mainWrap : subWrap} onCenterDoubleTap={enlarge} />
      <FlashMark />
      {holding && <div className="stage-pill stage-hold"><Icon name="forward" /> {holdRate}배속</div>}
      {phase === "error" && (
        <div className="stage-error" role="alert">
          <p>{message}</p>
          <button className="btn btn-secondary" type="button" onClick={() => void viewer.refresh()}>다시 시도</button>
        </div>
      )}
    </>
  );

  const vars = { "--stage-vh": `${stageVh}vh`, "--video-width": `${size.width}px`, "--video-height": `${size.height}px` } as CSSProperties;
  return (
    <>
      <div className="stages" ref={root} tabIndex={-1} style={vars} data-focus={focus ?? undefined}>
        <div className="stage" hidden={focus === "sub"} onDoubleClick={() => active !== "main" && viewer.setFocus("main")}>
          <div className="stage-zoom" ref={mainWrap}>
            {/* 확대 중에는 브라우저 재생 막대도 함께 커져 화면을 가린다. */}
            <video className="stage-video" ref={mainVideo} controls={!zoomed} playsInline preload="metadata" />
          </div>
          <CameraTag name={cam} sound={active === "main"} />
          {overlay("main")}
        </div>
        <div className="stage" hidden={!subCam || focus === "main"} onDoubleClick={() => active !== "sub" && viewer.setFocus("sub")}>
          <div className="stage-zoom" ref={subWrap}>
            <video className="stage-video" ref={subVideo} playsInline preload="metadata" muted tabIndex={-1} />
          </div>
          <CameraTag name={subCam} sound={active === "sub"} />
          {overlay("sub")}
        </div>
        {focus && (
          <button className="btn btn-secondary btn-sm stage-unfocus" type="button" onClick={() => viewer.setFocus(null)}>
            <Icon name="split" /> 2분할
          </button>
        )}
      </div>
      <Splitter />
    </>
  );
}

function CameraTag({ name, sound }: { name: string; sound: boolean }) {
  return name && <span className="stage-pill stage-tag">{name}{sound && <Icon name="sound" />}</span>;
}

/** 방금 한 일을 잠깐 보여 준다. */
function FlashMark() {
  const viewer = useViewer();
  const [mark, setMark] = useState<{ kind: Flash; n: number } | null>(null);
  useEffect(() => viewer.onFlash((kind) => setMark((m) => ({ kind, n: (m?.n ?? 0) + 1 }))), [viewer]);
  return mark && (
    <div key={mark.n} className="stage-flash" data-kind={mark.kind} aria-hidden="true">
      <Icon name={mark.kind} />
      {(mark.kind === "back" || mark.kind === "forward") && "5초"}
    </div>
  );
}

/** 영상과 타임라인 사이. 세로로 끌어 영상 높이를 바꾼다. 넓은 화면 전용. */
function Splitter() {
  const viewer = useViewer();
  const vh = useViewerState((s) => s.stageVh);
  const from = useRef<{ y: number; vh: number } | null>(null);
  const end = () => void (from.current = null);
  return (
    <div className="splitter" role="separator" aria-orientation="horizontal" aria-label="영상 높이 조절"
      onPointerDown={(e: PointerEvent<HTMLDivElement>) => {
        e.preventDefault(); // 끄는 동안 글자가 선택되지 않게
        e.currentTarget.setPointerCapture(e.pointerId);
        from.current = { y: e.clientY, vh };
      }}
      onPointerMove={(e) => from.current && viewer.setStageVh(from.current.vh + ((e.clientY - from.current.y) / window.innerHeight) * 100)}
      onPointerUp={end} onPointerCancel={end} />
  );
}
