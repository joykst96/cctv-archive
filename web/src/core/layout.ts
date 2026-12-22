/** 영상 칸 크기. */
const ASPECT = 16 / 9;

/** 폭 `width`, 높이 `height` 안에 16:9 영상 `count`개를 나란히, 가장 크게. */
export function fitStages(width: number, height: number, count: number, gap: number) {
  const each = (width - (count - 1) * gap) / count;
  const h = Math.min(height, each / ASPECT);
  return { width: h * ASPECT, height: h };
}
