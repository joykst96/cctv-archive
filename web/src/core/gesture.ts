/**
 * 포인터 → 뜻. DOM을 모르므로 그대로 시험할 수 있다.
 *
 * 취소(전화가 옴, 손가락이 화면 밖으로 나감)는 **절대 탭이 아니다.** 눌러 둔 배속은 반드시 풀린다.
 */
export const HOLD_MS = 500;
export const DOUBLE_MS = 280;
const TAP_SLOP_PX = 10;
const DRAG_SLOP_PX = 6;

interface Point {
  x: number;
  y: number;
}
const distance = (a: Point, b: Point) => Math.max(1, Math.hypot(a.x - b.x, a.y - b.y));

export interface StageHandlers {
  tap(): void;
  doubleTap(x: number): void;
  hold(on: boolean): void;
  /** 누른 자리에서 움직인 거리. */
  pan(dx: number, dy: number, start: boolean): void;
  /** 직전 대비 배율과 두 손가락의 가운데. */
  pinch(factor: number, x: number, y: number): void;
  zoomed(): boolean;
}

/** 영상 위의 손짓. 탭, 더블탭, 꾹 누르기, 끌기, 핀치. */
export class StageGesture {
  private points = new Map<number, Point>();
  private origin: Point | null = null;
  private moved = false;
  private holding = false;
  private pinchDistance: number | null = null;
  private lastTap = -Infinity;
  private holdTimer: ReturnType<typeof setTimeout> | undefined;
  private tapTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(private on: StageHandlers) {}

  down(id: number, x: number, y: number) {
    clearTimeout(this.tapTimer);
    this.points.set(id, { x, y });
    if (this.points.size > 1) {
      this.release();
      this.origin = null;
      this.moved = true;
      const [a, b] = [...this.points.values()];
      this.pinchDistance = distance(a!, b!);
      return;
    }
    this.origin = { x, y };
    this.moved = false;
    if (this.on.zoomed()) this.on.pan(0, 0, true);
    this.holdTimer = setTimeout(() => {
      this.holding = true;
      this.on.hold(true);
    }, HOLD_MS);
  }

  move(id: number, x: number, y: number) {
    if (!this.points.has(id)) return;
    this.points.set(id, { x, y });
    if (this.points.size === 2 && this.pinchDistance !== null) {
      const [a, b] = [...this.points.values()];
      const d = distance(a!, b!);
      this.on.pinch(d / this.pinchDistance, (a!.x + b!.x) / 2, (a!.y + b!.y) / 2);
      this.pinchDistance = d;
      return;
    }
    if (!this.origin) return;
    if (!this.moved && Math.hypot(x - this.origin.x, y - this.origin.y) > TAP_SLOP_PX) {
      this.moved = true;
      if (this.on.zoomed()) clearTimeout(this.holdTimer); // 이동이면 배속이 아니다
    }
    if (this.on.zoomed() && !this.holding) this.on.pan(x - this.origin.x, y - this.origin.y, false);
  }

  up(id: number, now: number) {
    const point = this.points.get(id);
    const tapped = point !== undefined && this.origin !== null && !this.moved && !this.holding;
    this.cancel(id);
    if (!tapped) return;
    if (now - this.lastTap < DOUBLE_MS) {
      this.lastTap = -Infinity;
      this.on.doubleTap(point.x);
      return;
    }
    // 더블탭이 아님을 확인하고 나서 한 번 탭으로 친다.
    this.lastTap = now;
    this.tapTimer = setTimeout(() => this.on.tap(), DOUBLE_MS);
  }

  cancel(id: number) {
    this.points.delete(id);
    this.release();
    this.origin = null;
    this.pinchDistance = null;
  }

  /** 창을 벗어났거나 화면이 바뀌었다. */
  reset() {
    this.points.clear();
    this.cancel(-1);
    clearTimeout(this.tapTimer);
  }

  private release() {
    clearTimeout(this.holdTimer);
    if (!this.holding) return;
    this.holding = false;
    this.on.hold(false);
  }
}

export interface TrackHandlers {
  tap(x: number): void;
  /** 끄는 중. 여기서 seek하면 2MB 조각을 계속 받는다. */
  drag(dx: number): void;
  /** 손을 뗐다. seek은 여기서 한 번만. */
  drop(): void;
  cancel(): void;
  pinch(factor: number): void;
}

/** 타임라인 위의 손짓. 탭, 끌기, 핀치. */
export class TrackGesture {
  private points = new Map<number, number>();
  private from: number | null = null;
  private dragging = false;
  private pinchDistance: number | null = null;

  constructor(private on: TrackHandlers) {}

  down(id: number, x: number) {
    this.points.set(id, x);
    if (this.points.size === 1) {
      this.from = x;
      return;
    }
    if (this.dragging) this.on.cancel();
    this.from = null;
    this.dragging = false;
    this.pinchDistance = this.spread();
  }

  move(id: number, x: number) {
    if (!this.points.has(id)) return;
    this.points.set(id, x);
    if (this.points.size === 2 && this.pinchDistance !== null) {
      const d = this.spread();
      this.on.pinch(d / this.pinchDistance);
      this.pinchDistance = d;
    } else if (this.from !== null) {
      if (Math.abs(x - this.from) > DRAG_SLOP_PX) this.dragging = true;
      if (this.dragging) this.on.drag(x - this.from);
    }
  }

  up(id: number) {
    const x = this.points.get(id);
    const { from, dragging } = this;
    this.forget(id);
    if (x === undefined || from === null) return;
    if (dragging) this.on.drop();
    else this.on.tap(x);
  }

  cancel(id: number) {
    const dragging = this.dragging && this.points.has(id);
    this.forget(id);
    if (dragging) this.on.cancel();
  }

  private forget(id: number) {
    this.points.delete(id);
    this.pinchDistance = null;
    this.from = null;
    this.dragging = false;
  }

  private spread() {
    const [a, b] = [...this.points.values()];
    return Math.max(1, Math.abs(a! - b!));
  }
}
