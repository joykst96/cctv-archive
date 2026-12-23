/**
 * 토큰의 light-dark()와 color-mix()를 빌드할 때 계산해 테마별 값으로 바꾼다.
 *
 * TV 브라우저는 몇 년씩 묵는다. 모르는 함수가 든 토큰은 통째로 무효가 되어 색이 사라진다.
 * 토큰 원본은 고치지 않는다. 개발 서버는 원본 그대로 돌고, 배포하는 CSS만 바뀐다.
 */
const DECLARATION = /(--[\w-]+)\s*:\s*([^;{}]+);?/g;
const MODERN = /light-dark\(|color-mix\(/;

/** `s[open]`이 여는 괄호일 때 짝의 위치. */
function closing(s, open) {
  for (let i = open, depth = 0; i < s.length; i++) {
    if (s[i] === "(") depth++;
    else if (s[i] === ")" && --depth === 0) return i;
  }
  throw new Error(`괄호가 닫히지 않았다: ${s}`);
}

function splitArgs(s) {
  const out = [""];
  let depth = 0;
  for (const c of s) {
    if (c === "(") depth++;
    if (c === ")") depth--;
    if (c === "," && depth === 0) out.push("");
    else out[out.length - 1] += c;
  }
  return out.map((x) => x.trim());
}

/** `name(…)`을 안쪽부터 `replace(인자들)`로 바꾼다. */
function mapCalls(s, name, replace) {
  for (let at; (at = s.lastIndexOf(name + "(")) !== -1; ) {
    const open = at + name.length, end = closing(s, open);
    s = s.slice(0, at) + replace(splitArgs(s.slice(open + 1, end))) + s.slice(end + 1);
  }
  return s;
}

// ── color-mix ──
// lightningcss에 맡기지 않는다. 1.33.0은 oklab 섞기를 틀리게 계산한다(#c0283c를 검정과 10% 섞으면
// rgb(167,33,51)인데 rgb(173,11,45)를 낸다). 토큰이 쓰는 형태만 계산하고 나머지는 빌드를 멈춘다.

const toLinear = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const toGamma = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);
const times = (m, v) => m.map((row) => row[0] * v[0] + row[1] * v[1] + row[2] * v[2]);
const RGB_LMS = [[0.4122214708, 0.5363325363, 0.0514459929], [0.2119034982, 0.6806995451, 0.1073969566], [0.0883024619, 0.2817188376, 0.6299787005]];
const LMS_LAB = [[0.2104542553, 0.793617785, -0.0040720468], [1.9779984951, -2.428592205, 0.4505937099], [0.0259040371, 0.7827717662, -0.808675766]];
const LAB_LMS = [[1, 0.3963377774, 0.2158037573], [1, -0.1055613458, -0.0638541728], [1, -0.0894841775, -1.291485548]];
const LMS_RGB = [[4.0767416621, -3.3077115913, 0.2309699292], [-1.2684380046, 2.6097574011, -0.3413193965], [-0.0041960863, -0.7034186147, 1.707614701]];
const SPACES = {
  srgb: { from: (c) => c, to: (c) => c },
  oklab: {
    from: (c) => times(LMS_LAB, times(RGB_LMS, c.map(toLinear)).map(Math.cbrt)),
    to: (c) => times(LMS_RGB, times(LAB_LMS, c).map((x) => x ** 3)).map(toGamma),
  },
};

/** → { rgb: 0–1 셋, alpha } */
function parseColor(s) {
  if (s === "transparent") return { rgb: [0, 0, 0], alpha: 0 };
  const hex = /^#([0-9a-f]{6})$/i.exec(s);
  if (hex) return { rgb: [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16) / 255), alpha: 1 };
  const rgba = /^rgba\(([\d.]+),([\d.]+),([\d.]+),([\d.]+)\)$/.exec(s);
  if (rgba) return { rgb: rgba.slice(1, 4).map((x) => x / 255), alpha: +rgba[4] };
  throw new Error(`모르는 색: ${s}`);
}

function computeMix([method, first, second]) {
  const space = SPACES[/^in (\w+)$/.exec(method)?.[1]];
  const part = (s) => {
    const m = /^(.*?)(?:\s+([\d.]+)%)?$/.exec(s);
    return { color: parseColor(m[1]), share: m[2] === undefined ? null : m[2] / 100 };
  };
  const a = part(first), b = part(second);
  if (!space || (a.share !== null && b.share !== null)) throw new Error(`모르는 color-mix: ${[method, first, second]}`);
  const p = a.share ?? 1 - (b.share ?? 0.5);
  const alpha = a.color.alpha * p + b.color.alpha * (1 - p);
  // 투명도를 곱한 채로 섞는다(CSS Color 5). 그래야 transparent와 섞어도 색이 검어지지 않는다.
  const [x, y] = [space.from(a.color.rgb), space.from(b.color.rgb)];
  const mixed = x.map((v, i) => (alpha === 0 ? 0 : (v * a.color.alpha * p + y[i] * b.color.alpha * (1 - p)) / alpha));
  const rgb = space.to(mixed).map((c) => Math.round(Math.min(1, Math.max(0, c)) * 255));
  return alpha === 1 ? "#" + rgb.map((c) => c.toString(16).padStart(2, "0")).join("") : `rgba(${rgb},${+alpha.toFixed(4)})`;
}

export function flattenColors(css) {
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const values = new Map();
  for (const [, name, value] of plain.matchAll(DECLARATION)) if (!values.has(name)) values.set(name, value.trim());

  const resolve = (value, theme) => {
    let v = mapCalls(value, "var", ([name, fallback]) => {
      const inner = values.get(name) ?? fallback;
      if (inner === undefined) throw new Error(`정의되지 않은 토큰 ${name}`);
      return resolve(inner, theme);
    });
    v = mapCalls(v, "light-dark", ([light, dark]) => (theme === "light" ? light : dark));
    return mapCalls(v, "color-mix", computeMix);
  };

  const names = [...values.keys()].filter((n) => MODERN.test(values.get(n)));
  const block = (theme) => names.map((n) => `${n}:${resolve(values.get(n), theme)};`).join("");
  const rest = plain.replace(DECLARATION, (all, name, value) => (MODERN.test(value) ? "" : all));
  if (MODERN.test(rest)) throw new Error("토큰이 아닌 곳에 light-dark()나 color-mix()가 있다. 앱 토큰으로 옮긴다");

  const light = block("light");
  return `:root{${block("dark")}}
@media (prefers-color-scheme: light){:root:not([data-theme="dark"]){${light}}}
[data-theme="light"]{${light}}
${rest}`;
}
