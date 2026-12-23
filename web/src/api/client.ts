/** 서버와의 약속. 응답 형식은 server/tests/golden이 고정한다. */

export interface Camera {
  name: string;
  /** YYYYMMDD, 오래된 것부터. */
  dates: string[];
}

export interface Gap {
  /** 자정부터 초. */
  from: number;
  to: number;
  /** stall = 카메라가 영상을 안 보냄, restart = 녹화기가 다시 켜짐 */
  kind: "stall" | "restart";
}

export interface Timeline {
  cam: string;
  first: number;
  last: number;
  /** 녹화한 곳의 시간대(UTC와의 차이, 초). */
  utc_offset: number;
  gaps: Gap[];
}

/** 로그인이 끝났다. 화면을 로그인으로 보낸다. */
export class LoginRequired extends Error {}
/** 그날 녹화가 없다. */
export class NoRecording extends Error {}

async function get(path: string, signal?: AbortSignal): Promise<Response> {
  const r = await fetch(path, { headers: { Accept: "application/json" }, ...(signal && { signal }) });
  if (r.status === 401) throw new LoginRequired();
  if (r.status === 404) throw new NoRecording();
  if (!r.ok) throw new Error(`서버 응답 ${r.status}`);
  return r;
}

export const playlistUrl = (cam: string, date: string) => `/${encodeURIComponent(cam)}/${date}/index.m3u8`;

export const getCameras = async (signal?: AbortSignal): Promise<Camera[]> => (await get("/cameras.json", signal)).json();

export const getTimeline = async (cam: string, date: string, signal?: AbortSignal): Promise<Timeline> =>
  (await get(`/${encodeURIComponent(cam)}/${date}/timeline.json`, signal)).json();

/** 재생이 멈춘 까닭을 알아낸다. 재생기는 "안 된다"고만 한다. */
export const probe = async (url: string, signal?: AbortSignal): Promise<void> => void (await get(url, signal));
