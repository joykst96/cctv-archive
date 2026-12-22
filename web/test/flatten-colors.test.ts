import { expect, test } from "vitest";
import { flattenColors } from "../scripts/flatten-colors.mjs";

const TOKENS = `
:root { --red: #c0283c; --black: #000000; --white: #ffffff; --p: 10%;
  --fg: light-dark(var(--black), var(--white));
  --hover: color-mix(in oklab, var(--red), var(--black) var(--p));
  --soft: color-mix(in srgb, var(--fg) 35%, transparent);
  --softer: color-mix(in srgb, var(--soft) 50%, transparent);
  --shadow: 0 0 0 3px var(--soft); --alias: var(--fg); }
a { color: var(--alias); }`;

test("테마마다 계산한 값이 들어가고 최신 함수가 남지 않는다", () => {
  const css = flattenColors(TOKENS);
  expect(css).not.toMatch(/light-dark|color-mix/);
  const [dark, light] = [css.slice(0, css.indexOf("@media")), css.slice(css.indexOf("@media"))];
  expect(dark).toContain("--fg:#ffffff;");
  expect(light).toContain("--fg:#000000;");
  // 브라우저가 계산하는 값과 같다.
  expect(dark).toContain("--hover:#a72133;");
  expect(dark).toContain("--soft:rgba(255,255,255,0.35);");
  expect(dark).toContain("--softer:rgba(255,255,255,0.175);");
  expect(css).toContain("--alias: var(--fg)");
});

test("계산할 수 없으면 조용히 넘기지 않는다", () => {
  expect(() => flattenColors(":root{--a: color-mix(in hsl, #000000, #ffffff)}")).toThrow("모르는 color-mix");
  expect(() => flattenColors(":root{--a: light-dark(var(--b), #000000)}")).toThrow("--b");
  expect(() => flattenColors("a{color: light-dark(#000000, #ffffff)}")).toThrow("앱 토큰으로");
});
