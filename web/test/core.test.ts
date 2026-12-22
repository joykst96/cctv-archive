import { beforeEach, describe, expect, test, vi } from "vitest";
import { availableDate, monthDays, monthOf, shiftMonth } from "../src/core/calendar.ts";
import { mediaTimeAt, wallAt } from "../src/core/fragments.ts";
import { DOUBLE_MS, HOLD_MS, StageGesture, TrackGesture } from "../src/core/gesture.ts";
import { fitStages } from "../src/core/layout.ts";
import { nextRecorded, syncStep } from "../src/core/sync.ts";
import { clockLabel, DAY, dayStart } from "../src/core/time.ts";
import { PRESETS, ratioAt, scrubTo, secAt, ticks, viewFor, zoomSpan } from "../src/core/timelineView.ts";
import { NO_ZOOM, panTo, zoomAt } from "../src/core/zoom.ts";

describe("시각", () => {
  test("하루의 끝은 24:00이다", () => {
    expect(clockLabel(0)).toBe("00:00");
    expect(clockLabel(DAY)).toBe("24:00");
    expect(clockLabel(43_303, true)).toBe("12:01:43");
  });
  test("하루 밖은 음수로 새지 않는다", () => {
    expect(clockLabel(-1200)).toBe("00:00");
    expect(clockLabel(DAY + 900)).toBe("24:00");
  });
  test("자정은 보는 기기가 아니라 녹화한 곳의 자정이다", () => {
    expect(new Date(dayStart("20260710", 9 * 3600)).toISOString()).toBe("2026-07-09T15:00:00.000Z");
    expect(new Date(dayStart("20260710", -5 * 3600)).toISOString()).toBe("2026-07-10T05:00:00.000Z");
  });
});

describe("타임라인", () => {
  test("확대하면 커서가 가운데, 하루 전체면 고정하지 않는다", () => {
    expect(viewFor(3600, 43_200)).toEqual({ from: 41_400, to: 45_000 });
    expect(viewFor(DAY, 43_200)).toEqual({ from: 0, to: DAY });
    expect(viewFor(3600, null)).toEqual({ from: 0, to: DAY });
  });
  test("자정 근처에서도 하루 밖의 눈금은 없다", () => {
    expect(ticks(viewFor(3600, 600))).toEqual([0, 900, 1800]);
    expect(ticks(viewFor(3600, DAY - 600))).toEqual([DAY - 1800, DAY - 900, DAY]);
  });
  test("눈금은 어느 확대에서나 열한 개를 넘지 않는다", () => {
    for (const span of [60, 90, 600, 5000, ...PRESETS]) {
      const n = ticks(viewFor(span, 43_200)).length;
      expect(n).toBeGreaterThan(2);
      expect(n).toBeLessThanOrEqual(11);
    }
  });
  test("누른 자리와 그려진 자리가 맞는다", () => {
    const v = viewFor(3600, 40_000);
    expect(secAt(ratioAt(41_234, v), v)).toBeCloseTo(41_234);
    expect(secAt(0, viewFor(3600, 60))).toBe(0);
  });
  test("왼쪽으로 끌면 나중 시각, 하루를 벗어나지 않는다", () => {
    expect(scrubTo(1000, -0.5, 3600)).toBe(2800);
    expect(scrubTo(1000, 0.5, 3600)).toBe(0);
    expect(zoomSpan(100, 0.1)).toBe(60);
    expect(zoomSpan(DAY, 2)).toBe(DAY);
  });
});

describe("재생 위치와 시각", () => {
  // 12:00:00부터 12초, 48초를 잃고 12:01:00부터 6초
  const T = Date.UTC(2026, 6, 10, 3);
  const frags = [[0, 0], [6, 6], [12, 60]].map(([start, wall]) => ({ start: start!, duration: 6, programDateTime: T + wall! * 1000 }));
  test("끊긴 만큼 건너뛴다", () => {
    expect(wallAt(frags, 7)).toBe(T + 7000);
    expect(wallAt(frags, 13)).toBe(T + 61_000);
    expect(mediaTimeAt(frags, T + 61_000)).toBe(13);
  });
  test("녹화가 없는 시각은 바로 앞 조각의 끝", () => {
    expect(mediaTimeAt(frags, T + 30_000)).toBe(12);
    expect(mediaTimeAt(frags, T - 5000)).toBe(0);
    expect(mediaTimeAt(frags, T + 999_000)).toBe(18);
  });
  test("아직 목록이 없다", () => {
    expect(wallAt([], 0)).toBeNull();
    expect(mediaTimeAt([], T)).toBeNull();
  });
});

describe("두 화면 맞추기", () => {
  test("작은 어긋남은 속도로, 큰 어긋남만 seek", () => {
    expect(syncStep(1000, 1020, 2)).toMatchObject({ seek: false, rate: 2 * 0.98 });
    expect(syncStep(1000, 700, 1)).toMatchObject({ seek: false, rate: 1.05 });
    expect(syncStep(1000, 1500, 4)).toEqual({ seek: true, rate: 4, drift: 0.5 });
  });
});

describe("보조 화면이 놓친 구간", () => {
  const day = { first: 100, last: 1000, gaps: [{ from: 200, to: 260 }, { from: 500, to: 500.5 }] };
  test("다음 녹화가 시작하는 때를 준다", () => {
    expect([50, 150, 200, 259.9, 260, 1000].map((s) => nextRecorded(day, s))).toEqual([100, 150, 260, 260, 260, 1000]);
    expect(nextRecorded(day, 1001)).toBeNull();
  });
});

describe("확대", () => {
  const box = { width: 800, height: 450 };
  test("커서 아래 지점이 제자리에 있다", () => {
    const at = (z: typeof NO_ZOOM, px: number) => (px - z.x) / z.scale;
    const a = zoomAt(NO_ZOOM, 1.5, 100, 50, box);
    const b = zoomAt(a, 1.5, 100, 50, box);
    expect(at(a, 100)).toBeCloseTo(100);
    expect(at(b, 100)).toBeCloseTo(100);
  });
  test("4배까지, 1배로 돌아오면 이동도 풀린다", () => {
    expect(zoomAt(NO_ZOOM, 99, 0, 0, box).scale).toBe(4);
    expect(zoomAt({ scale: 2, x: 300, y: 100 }, 0.1, 0, 0, box)).toEqual(NO_ZOOM);
  });
  test("영상 밖으로 끌 수 없다", () => {
    expect(panTo({ scale: 2, x: 0, y: 0 }, 9999, -9999, box)).toEqual({ scale: 2, x: 400, y: -225 });
  });
});

describe("배치", () => {
  test("높이나 폭 중 먼저 닿는 쪽에 맞춘다", () => {
    expect(fitStages(1600, 450, 1, 8)).toEqual({ width: 800, height: 450 });
    expect(fitStages(808, 900, 2, 8)).toEqual({ width: 400, height: 225 });
  });
});

describe("달력", () => {
  test("빈칸과 날수", () => {
    const days = monthDays({ year: 2026, month: 12 });
    expect(days.slice(0, 3)).toEqual([null, null, "20261201"]);
    expect(days[days.length - 1]).toBe("20261231");
    expect(monthDays({ year: 2028, month: 2 }).pop()).toBe("20280229");
  });
  test("해를 넘긴다", () => {
    expect(shiftMonth({ year: 2026, month: 1 }, -1)).toEqual({ year: 2025, month: 12 });
    expect(shiftMonth(monthOf("20261223"), 1)).toEqual({ year: 2027, month: 1 });
  });
  test("없는 날이면 가장 최근", () => {
    expect(availableDate("20260101", ["20260101", "20260103"])).toBe("20260101");
    expect(availableDate("20260102", ["20260101", "20260103"])).toBe("20260103");
  });
});

describe("영상 위의 손짓", () => {
  let log: string[], g: StageGesture, zoomed: boolean, now: number;
  beforeEach(() => {
    vi.useFakeTimers();
    log = []; zoomed = false; now = 1000;
    g = new StageGesture({
      tap: () => log.push("tap"), doubleTap: (x) => log.push(`double ${x}`), hold: (on) => log.push(on ? "hold" : "release"),
      pan: (dx, dy, start) => log.push(start ? "pan start" : `pan ${dx},${dy}`), pinch: (f) => log.push(`pinch ${f}`), zoomed: () => zoomed,
    });
  });
  const wait = (ms: number) => { now += ms; vi.advanceTimersByTime(ms); };
  const click = (x = 5) => { g.down(1, x, 5); wait(50); g.up(1, now); };

  test("탭은 더블탭이 아님을 확인한 뒤에", () => {
    click();
    expect(log).toEqual([]);
    wait(DOUBLE_MS);
    expect(log).toEqual(["tap"]);
  });
  test("더블탭은 탭을 부르지 않고, 세 번째는 다시 탭이다", () => {
    click(); wait(100); click(77);
    expect(log).toEqual(["double 77"]);
    wait(50); click(); wait(DOUBLE_MS);
    expect(log).toEqual(["double 77", "tap"]);
  });
  test("꾹 눌렀다 떼면 배속만 풀리고 탭이 아니다", () => {
    g.down(1, 5, 5); wait(HOLD_MS); wait(300); g.up(1, now); wait(1000);
    expect(log).toEqual(["hold", "release"]);
  });
  test("취소와 창 이탈은 배속을 풀고 탭이 되지 않는다", () => {
    g.down(1, 5, 5); wait(HOLD_MS); g.cancel(1); wait(1000);
    g.down(1, 5, 5); wait(HOLD_MS); g.reset(); wait(1000);
    g.down(1, 5, 5); wait(50); g.cancel(1); wait(1000);
    expect(log).toEqual(["hold", "release", "hold", "release"]);
  });
  test("확대 중 끌면 이동이고 배속이 걸리지 않는다", () => {
    zoomed = true;
    g.down(1, 0, 0); g.move(1, 30, 40); wait(1000); g.up(1, now); wait(1000);
    expect(log).toEqual(["pan start", "pan 30,40"]);
  });
  test("핀치는 탭도 배속도 아니다", () => {
    g.down(1, 0, 0); g.down(2, 100, 0); g.move(2, 200, 0); g.move(2, 100, 0); wait(1000); g.up(2, now); g.up(1, now); wait(1000);
    expect(log).toEqual(["pinch 2", "pinch 0.5"]);
  });
});

describe("타임라인 위의 손짓", () => {
  let log: string[], g: TrackGesture;
  beforeEach(() => {
    log = [];
    g = new TrackGesture({ tap: (x) => log.push(`tap ${x}`), drag: (d) => log.push(`drag ${d}`), drop: () => log.push("drop"), cancel: () => log.push("cancel"), pinch: (f) => log.push(`pinch ${f}`) });
  });
  test("살짝 흔들린 것은 탭", () => {
    g.down(1, 100); g.move(1, 104); g.up(1);
    expect(log).toEqual(["tap 104"]);
  });
  test("끌면 놓을 때 한 번", () => {
    g.down(1, 100); g.move(1, 80); g.move(1, 98); g.up(1);
    expect(log).toEqual(["drag -20", "drag -2", "drop"]);
  });
  test("취소된 터치는 어디로도 뛰지 않는다", () => {
    g.down(1, 100); g.cancel(1);
    g.down(1, 100); g.move(1, 50); g.cancel(1); g.cancel(1);
    expect(log).toEqual(["drag -50", "cancel"]);
  });
  test("핀치 뒤 남은 손가락은 탭이 아니다", () => {
    g.down(1, 0); g.down(2, 100); g.move(2, 50); g.up(2); g.up(1);
    expect(log).toEqual(["pinch 0.5"]);
  });
});
