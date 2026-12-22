/**
 * 화면의 유일한 상태와 재생 제어.
 *
 * 두 `<video>`는 "주"와 "보조"다. 재생, 이동, 배속은 전부 주에만 건다. 보조는 주의 시각을 따라간다.
 * 초당 여러 번 바뀌는 값(재생 시각)은 상태에 넣지 않고 `onTick`으로 알린다.
 */
import { getCameras, getTimeline, LoginRequired, NoRecording, playlistUrl, probe, type Camera, type Timeline } from "../api/client.ts";
import { availableDate } from "../core/calendar.ts";
import { nextRecorded, SEEK_ABOVE_SEC, syncStep } from "../core/sync.ts";
import { clamp, DAY, dayStart, localOffset } from "../core/time.ts";
import { Player } from "../player/Player.ts";
import { save, saved, STAGE_VH } from "./settings.ts";
import { Store } from "./store.ts";

export type Side = "main" | "sub";
export type Flash = "play" | "pause" | "back" | "forward";
export const SEEK_STEP = 5;

interface State {
  cameras: Camera[];
  cam: string;
  /** YYYYMMDD */
  date: string;
  /** 멀티뷰 상대. 빈 문자열이면 끔. */
  subCam: string;
  /** 멀티뷰에서 크게 보는 쪽. */
  focus: Side | null;
  timeline: Timeline | null;
  subTimeline: Timeline | null;

  phase: "loading" | "ready" | "error";
  message: string;
  subError: string;
  breaks: number;
  drift: number | null;

  paused: boolean;
  rate: number;
  holding: boolean;
  holdRate: number;
  zoomed: boolean;
  /** 타임라인에 보이는 폭(초). */
  span: number;
  scrubbing: boolean;

  sidebar: boolean;
  stageVh: number;
}

const aborted = (e: unknown) => e instanceof DOMException && e.name === "AbortError";

export class Viewer {
  readonly store = new Store<State>({
    cameras: [], cam: "", date: "", subCam: "", focus: null, timeline: null, subTimeline: null,
    phase: "loading", message: "불러오는 중", subError: "", breaks: 0, drift: null,
    paused: true, rate: 1, holding: false, holdRate: saved.holdRate, zoomed: false, span: DAY, scrubbing: false,
    sidebar: saved.sidebar, stageVh: saved.stageVh,
  });

  private main!: Player;
  private sub!: Player;
  /** 끌거나 눌러서 가려는 곳(자정부터 초). 도착하면 비운다. */
  private target: number | null = null;
  private loading = new AbortController();
  private subLoading = new AbortController();
  private tickers = new Set<() => void>();
  private flashers = new Set<(kind: Flash) => void>();

  /** 두 `<video>`가 화면에 붙었다. */
  attach(mainEl: HTMLVideoElement, subEl: HTMLVideoElement): () => void {
    this.main = new Player(mainEl, {
      ready: (sec) => {
        this.store.set({ phase: "ready", message: `${(sec / 3600).toFixed(1)}시간 분량` });
        this.tick();
      },
      breaks: (breaks) => this.store.set({ breaks }),
      failed: (url) => void this.explain(url, this.loading.signal, (message) => this.store.set({ phase: "error", message })),
      unsupported: () => this.store.set({ phase: "error", message: "이 브라우저는 재생을 지원하지 않습니다" }),
    });
    this.sub = new Player(subEl, {
      failed: (url) => void this.explain(url, this.subLoading.signal, (m) => this.store.set({ subError: `${this.store.get().subCam}: ${m}` })),
      unsupported: () => {},
    });

    const stop = new AbortController();
    const on = (types: string, f: () => void) => types.split(" ").forEach((t) => mainEl.addEventListener(t, f, { signal: stop.signal }));
    on("play pause", () => {
      this.store.set({ paused: mainEl.paused });
      this.flash(mainEl.paused ? "pause" : "play");
    });
    on("seeked", () => this.arrive());
    on("timeupdate", () => this.tick());
    on("seeked play pause ratechange", () => this.sync());
    const timer = setInterval(() => this.sync(), 1000);

    void this.start();
    return () => {
      stop.abort();
      clearInterval(timer);
      this.loading.abort();
      this.subLoading.abort();
      this.main.unload();
      this.sub.unload();
    };
  }

  // ── 무엇을 볼지 ──

  private async start() {
    const { signal } = this.loading;
    try {
      const cameras = await getCameras(signal);
      const first = cameras[0];
      if (!first) return this.store.set({ phase: "error", message: "녹화된 카메라가 없습니다" });
      this.store.set({ cameras, cam: first.name, date: availableDate("", first.dates) });
      this.loadDay();
    } catch (e) {
      this.report(e, (m) => this.store.set({ phase: "error", message: `카메라 목록을 받지 못했습니다 (${m})` }));
    }
  }

  chooseCamera(cam: string) {
    const { cameras, date, subCam } = this.store.get();
    const dates = cameras.find((c) => c.name === cam)?.dates ?? [];
    this.store.set({ cam, date: availableDate(date, dates), subCam: subCam === cam ? "" : subCam });
    this.loadDay();
  }

  chooseDate(date: string) {
    if (!date) return;
    this.store.set({ date });
    this.loadDay();
  }

  /** 주는 그대로 둔다. 보던 위치도 타임라인 확대도 바뀌지 않는다. */
  chooseSub(subCam: string) {
    this.store.set({ subCam });
    this.setFocus(null);
    this.loadSub();
  }

  /** 오늘은 녹화가 계속 늘어난다. 보던 자리에서 새로 받는다. */
  async refresh() {
    if (!this.store.get().cam) return this.start();
    const at = this.main.el.currentTime;
    const playing = !this.main.el.paused;
    this.loadDay(at);
    if (playing) this.play();
    try {
      this.store.set({ cameras: await getCameras(this.loading.signal) });
    } catch (e) {
      this.report(e, () => {}); // 재생이 되면 목록은 옛것이어도 된다
    }
  }

  /** `keepAt`을 주면 같은 날을 그 위치에서 다시 받는다. 확대와 배치도 그대로 둔다. */
  private loadDay(keepAt?: number) {
    const { cam, date } = this.store.get();
    this.loading.abort();
    this.loading = new AbortController();
    this.target = null;
    this.store.set({ phase: "loading", message: "불러오는 중", breaks: 0, scrubbing: false });
    if (keepAt === undefined) {
      this.store.set({ span: DAY, timeline: null });
      this.setFocus(null);
    }
    this.main.load(playlistUrl(cam, date), keepAt);
    this.tick();
    void this.loadTimeline(cam, date, this.loading.signal, (timeline) => this.store.set({ timeline }));
    this.loadSub();
  }

  private loadSub() {
    const { subCam, date } = this.store.get();
    this.subLoading.abort();
    this.subLoading = new AbortController();
    this.store.set({ subTimeline: null, subError: "", drift: null });
    if (!subCam) return this.sub.unload();
    this.sub.load(playlistUrl(subCam, date));
    void this.loadTimeline(subCam, date, this.subLoading.signal, (subTimeline) => this.store.set({ subTimeline }));
  }

  /** 늦게 온 이전 응답은 `signal`이 버린다. 새 날짜를 덮으면 안 된다. */
  private async loadTimeline(cam: string, date: string, signal: AbortSignal, done: (t: Timeline) => void) {
    try {
      const t = await getTimeline(cam, date, signal);
      if (signal.aborted) return;
      done(t);
      this.tick();
    } catch (e) {
      this.report(e, () => {}); // 재생 쪽이 같은 까닭을 이미 보여 준다
    }
  }

  private async explain(url: string, signal: AbortSignal, show: (message: string) => void) {
    try {
      await probe(url, signal);
      show("재생하지 못했습니다");
    } catch (e) {
      this.report(e, show);
    }
  }

  private report(e: unknown, show: (message: string) => void) {
    if (aborted(e)) return;
    if (e instanceof LoginRequired) return location.assign("/login");
    if (e instanceof NoRecording) return show("이날은 녹화가 없습니다");
    show(e instanceof TypeError ? "서버에 연결하지 못했습니다" : e instanceof Error ? e.message : String(e));
  }

  // ── 재생 ──

  play() {
    this.main.el.play().catch(() => {}); // 새 영상을 올리면 앞선 play()가 취소된다
  }

  togglePlay() {
    if (this.main.el.paused) this.play();
    else this.main.el.pause();
  }

  setRate(rate: number) {
    this.store.set({ rate });
    if (!this.store.get().holding) this.main.el.playbackRate = rate;
  }

  setHoldRate(holdRate: number) {
    save.holdRate(holdRate);
    this.store.set({ holdRate });
  }

  /** 누르고 있는 동안만 빠르게. */
  hold(holding: boolean) {
    const { rate, holdRate } = this.store.get();
    this.store.set({ holding });
    this.main.el.playbackRate = holding ? holdRate : rate;
    if (holding) this.play();
  }

  nudge(delta: number) {
    const { el } = this.main;
    if (!el.duration) return;
    this.cancelScrub();
    el.currentTime = clamp(el.currentTime + delta, 0, el.duration);
    this.flash(delta < 0 ? "back" : "forward");
  }

  /** 방향키가 먹도록 영상에 초점을 둔다. 주 영상이 가려져 있으면 영상 칸 전체에. */
  focusVideo() {
    const { el } = this.main;
    (this.store.get().focus === "sub" ? el.closest<HTMLElement>(".stages") : el)?.focus({ preventScroll: true });
  }

  // ── 타임라인 ──

  /** 그날 자정(epoch ms). */
  get midnight(): number {
    const { date, timeline, subTimeline } = this.store.get();
    return dayStart(date, (timeline ?? subTimeline)?.utc_offset ?? localOffset(date));
  }

  /** 커서가 가리키는 시각(자정부터 초). 끄는 중이면 그 목표. */
  get cursor(): number | null {
    if (this.target !== null) return this.target;
    const wall = this.main?.wallAt() ?? null;
    return wall === null ? null : (wall - this.midnight) / 1000;
  }

  /** 화면에만 보인다. 영상은 `commitScrub`에서 한 번만 옮긴다. */
  scrub(sec: number) {
    this.target = sec;
    this.store.set({ scrubbing: true });
    this.tick();
  }

  commitScrub() {
    if (this.target === null) return;
    const t = this.main.mediaTimeAt(this.midnight + this.target * 1000);
    // 영상이 아직 없거나 이미 그 자리면 `seeked`가 오지 않는다.
    if (t === null || Math.abs(this.main.el.currentTime - t) < 0.05) this.arrive();
    else this.main.el.currentTime = t;
  }

  cancelScrub() {
    if (this.target !== null) this.arrive();
  }

  private arrive() {
    this.target = null;
    this.store.set({ scrubbing: false });
    this.tick();
  }

  setSpan(span: number) {
    this.store.set({ span });
  }

  // ── 멀티뷰 ──

  /** 소리는 언제나 한쪽만. 크게 보는 쪽이 갖는다. */
  setFocus(side: Side | null) {
    const focus = this.store.get().subCam ? side : null;
    this.store.set({ focus, zoomed: false });
    this.main.el.muted = focus === "sub";
    this.sub.el.muted = focus !== "sub";
  }

  setZoomed(zoomed: boolean) {
    this.store.set({ zoomed });
  }

  private sync() {
    const { subCam, subTimeline } = this.store.get();
    if (!subCam) return;
    const lead = this.main.el, follow = this.sub.el;
    const leadWall = this.main.wallAt(), followWall = this.sub.wallAt();
    if (lead.paused && !follow.paused) follow.pause();
    if (leadWall === null || followWall === null) return;

    // 보조만 녹화를 놓친 구간이면 다음 녹화의 첫 장면에서 기다린다.
    const sec = (leadWall - this.midnight) / 1000;
    const resume = subTimeline ? nextRecorded(subTimeline, sec) : sec;
    if (resume === null || resume - sec > SEEK_ABOVE_SEC) {
      this.store.set({ drift: null });
      follow.pause();
      if (resume !== null) this.moveSub(leadWall + (resume - sec) * 1000);
      return;
    }

    const { seek, rate, drift } = syncStep(leadWall, followWall, lead.playbackRate);
    this.store.set({ drift: Math.round(Math.abs(drift) * 100) / 100 });
    if (seek) this.moveSub(leadWall);
    follow.playbackRate = rate;
    if (!lead.paused && follow.paused) follow.play().catch(() => {});
  }

  /** 이미 그 자리거나 가는 중이면 두지 않는다. 다시 seek할 때마다 조각을 새로 받는다. */
  private moveSub(wallMs: number) {
    const { el } = this.sub;
    const t = this.sub.mediaTimeAt(wallMs);
    if (t !== null && !el.seeking && Math.abs(t - el.currentTime) > SEEK_ABOVE_SEC) el.currentTime = t;
  }

  // ── 배치 ──

  toggleSidebar() {
    const sidebar = !this.store.get().sidebar;
    save.sidebar(sidebar);
    this.store.set({ sidebar });
  }

  setStageVh(vh: number) {
    const stageVh = clamp(vh, STAGE_VH.min, STAGE_VH.max);
    save.stageVh(stageVh);
    this.store.set({ stageVh });
  }

  // ── 알림 ──

  onTick(f: () => void) {
    this.tickers.add(f);
    return () => void this.tickers.delete(f);
  }

  onFlash(f: (kind: Flash) => void) {
    this.flashers.add(f);
    return () => void this.flashers.delete(f);
  }

  private tick() {
    this.tickers.forEach((f) => f());
  }

  private flash(kind: Flash) {
    this.flashers.forEach((f) => f(kind));
  }
}
