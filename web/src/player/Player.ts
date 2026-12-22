/**
 * 카메라 한 대의 재생. 멀티뷰에서는 두 개를 만든다.
 *
 * hls.js가 안 되는 브라우저(MSE가 없던 iPhone Safari)는 `<video>`가 재생목록을 직접 읽는다.
 * 그쪽은 조각 목록을 볼 수 없어, 녹화가 끊긴 날에는 시각이 어긋날 수 있다.
 */
import Hls from "hls.js";
import workerPath from "hls.js/dist/hls.worker.js?url";
import * as fragments from "../core/fragments.ts";
import { clamp } from "../core/time.ts";

export interface PlayerHooks {
  /** 재생목록을 읽었다. 전체 길이(초). */
  ready?(seconds: number): void;
  /** 지금 조각까지 녹화가 끊긴 횟수. */
  breaks?(count: number): void;
  /** 재생을 이어 갈 수 없다. */
  failed(url: string): void;
  unsupported(): void;
}

type SafariVideo = HTMLVideoElement & { getStartDate?(): Date };

export class Player {
  private hls: Hls | null = null;
  private native: AbortController | null = null;
  private frags: readonly fragments.Fragment[] = [];

  constructor(
    readonly el: HTMLVideoElement,
    private hooks: PlayerHooks,
  ) {}

  /** `startAt`은 재생 위치(초). */
  load(url: string, startAt = 0) {
    this.unload();
    if (Hls.isSupported()) this.loadHls(url, startAt);
    else if (this.el.canPlayType("application/vnd.apple.mpegurl")) this.loadNative(url, startAt);
    else this.hooks.unsupported();
  }

  unload() {
    this.hls?.destroy();
    this.hls = null;
    this.native?.abort();
    this.native = null;
    this.frags = [];
    this.el.removeAttribute("src");
    this.el.load();
  }

  /** 재생 위치(초) → 벽시계(epoch ms). */
  wallAt(t = this.el.currentTime): number | null {
    if (!this.native) return fragments.wallAt(this.frags, t);
    const start = this.nativeStart();
    return start === null ? null : start + t * 1000;
  }

  /** 벽시계(epoch ms) → 재생 위치(초). */
  mediaTimeAt(wallMs: number): number | null {
    if (!this.native) return fragments.mediaTimeAt(this.frags, wallMs);
    const start = this.nativeStart();
    return start === null ? null : clamp((wallMs - start) / 1000, 0, this.el.duration || 0);
  }

  private loadHls(url: string, startAt: number) {
    const hls = (this.hls = new Hls({ enableWorker: true, workerPath, startPosition: startAt }));
    hls.on(Hls.Events.LEVEL_LOADED, (_, { details }) => {
      this.frags = details.fragments;
      this.hooks.ready?.(details.totalduration);
    });
    hls.on(Hls.Events.FRAG_CHANGED, (_, { frag }) => this.hooks.breaks?.(frag.cc));
    hls.on(Hls.Events.ERROR, (_, { fatal, response }) => {
      // 거절(4xx)은 다시 물어도 같다. 그런데 hls.js는 조각이 거절되면 조용히 되풀이한다.
      const code = response?.code ?? 0;
      const refused = code >= 400 && code < 500;
      if (fatal || refused) this.hooks.failed(url);
    });
    hls.loadSource(url);
    hls.attachMedia(this.el);
  }

  private loadNative(url: string, startAt: number) {
    const { el } = this;
    const { signal } = (this.native = new AbortController());
    el.addEventListener("loadedmetadata", () => {
      if (startAt) el.currentTime = startAt;
      this.hooks.ready?.(el.duration);
    }, { once: true, signal });
    el.addEventListener("error", () => this.hooks.failed(url), { once: true, signal });
    el.src = url;
  }

  private nativeStart(): number | null {
    const t = (this.el as SafariVideo).getStartDate?.().getTime();
    return t === undefined || Number.isNaN(t) ? null : t;
  }
}
