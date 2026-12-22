/** 영상 확대와 이동. 좌표는 영상 칸의 가운데를 원점으로 한 px. */
import { clamp } from "./time.ts";

export const MAX_ZOOM = 4;

export interface Zoom {
  scale: number;
  x: number;
  y: number;
}
export interface Box {
  width: number;
  height: number;
}

export const NO_ZOOM: Zoom = { scale: 1, x: 0, y: 0 };

/** 영상 가장자리가 칸 안으로 들어오지 않게 묶는다. */
function bound(z: Zoom, box: Box): Zoom {
  if (z.scale <= 1) return NO_ZOOM;
  const maxX = ((z.scale - 1) * box.width) / 2, maxY = ((z.scale - 1) * box.height) / 2;
  return { scale: z.scale, x: clamp(z.x, -maxX, maxX), y: clamp(z.y, -maxY, maxY) };
}

/** (px, py) 아래에 있던 지점을 그 자리에 둔 채 배율을 `factor`배. */
export function zoomAt(z: Zoom, factor: number, px: number, py: number, box: Box): Zoom {
  const scale = clamp(z.scale * factor, 1, MAX_ZOOM);
  const f = scale / z.scale;
  return bound({ scale, x: z.x + (px - z.x) * (1 - f), y: z.y + (py - z.y) * (1 - f) }, box);
}

export const panTo = (z: Zoom, x: number, y: number, box: Box): Zoom => bound({ scale: z.scale, x, y }, box);
