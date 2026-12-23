/**
 * 앱 스타일 검사.
 *  1) 토큰 사본의 검사기: 색·시간 날 값, 정의 안 된 토큰, 1층 팔레트 직접 참조
 *  2) 길이 날 값은 app.tokens.css에만
 *  3) 검사기가 못 잡는 것: 색 이름, 굵기·크기 개별 지정, 포커스 표시 제거, TS 안의 색
 */
import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const src = fileURLToPath(new URL("../src", import.meta.url));
const TOKENS = "app.tokens.css";
const styles = readdirSync(join(src, "styles")).map((f) => join(src, "styles", f));
const errors = [];

const checked = spawnSync(process.execPath, [join(src, "design-tokens/scripts/check.mjs"), ...styles], { encoding: "utf8" });
for (const line of checked.stdout.split("\n")) {
  // 덮어쓰기는 app.tokens.css의 손가락 크기만 허용한다. 앱 토큰끼리 겹친 경고도 여기서 드러난다.
  if (line.startsWith("실패") || (/^(고유 치수|경고 {2}토큰 덮어쓰기)/.test(line) && !line.includes(TOKENS))) errors.push(line);
}
if (checked.status !== 0 && !errors.length) errors.push(checked.stdout + checked.stderr);

const FORBIDDEN = [
  [/:\s*[^;]*\b(?:white|black|red|green|blue|gray|grey)\b(?![-\w])/g, "색 이름"],
  [/\b(?:font-size|font-weight|font-family|line-height)\s*:/g, "글자는 역할 묶음(font: var(--font-…))으로"],
  [/\boutline\s*:\s*(?:none|0)\b/g, "포커스 표시를 지우지 않는다"],
];
for (const file of styles) {
  const css = readFileSync(file, "utf8").replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, ""));
  for (const [re, why] of FORBIDDEN)
    for (const m of css.matchAll(re)) errors.push(`실패  ${why}: ${m[0].trim()}  (${file}:${css.slice(0, m.index).split("\n").length})`);
}
for (const f of readdirSync(join(src, "ui")))
  for (const m of readFileSync(join(src, "ui", f), "utf8").matchAll(/["'`]#[0-9a-f]{3,8}["'`]|\brgba?\(/gi)) errors.push(`실패  TS 안의 색: ${m[0]}  (${f})`);

errors.forEach((e) => console.log(e));
console.log(`앱 스타일 검사: 실패 ${errors.length}`);
process.exit(errors.length ? 1 : 0);
