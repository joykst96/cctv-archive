/** 이 기기에 기억하는 것. 저장이 막혀 있어도(사생활 모드) 화면은 돌아야 한다. */

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // 이번 화면에서만 쓴다.
  }
}

export const HOLD_RATES = [2, 4, 8, 16];
export const STAGE_VH = { min: 25, max: 85, initial: 58 };

const holdRate = Number(read("holdRate"));
const stageVh = Number(read("stageH"));

export const saved = {
  holdRate: HOLD_RATES.includes(holdRate) ? holdRate : 4,
  stageVh: stageVh >= STAGE_VH.min && stageVh <= STAGE_VH.max ? stageVh : STAGE_VH.initial,
  sidebar: read("sidebar") !== "off",
};

export const save = {
  holdRate: (r: number) => write("holdRate", String(r)),
  stageVh: (vh: number) => write("stageH", String(Math.round(vh))),
  sidebar: (open: boolean) => write("sidebar", open ? "on" : "off"),
};
