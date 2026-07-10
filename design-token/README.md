# Design System

두 프로젝트(`1.html`, `2.html`)의 UI에서 뽑아낸 재사용 가능한 디자인 시스템입니다.
색·간격·타이포 등을 토큰으로 표준화하고, 자주 쓰는 컴포넌트를 클래스로 묶었습니다.
다크/라이트 두 테마를 지원하며 접근성(WCAG 대비)을 충족합니다.

## 파일 구성

| 파일 | 역할 |
|------|------|
| `tokens.css` | 디자인 토큰 — 색·폰트·간격·라운드·그림자 등을 CSS 변수로 정의 |
| `components.css` | 재사용 컴포넌트 — 버튼·카드·배지·입력창·모달 |
| `style-guide.html` | 시각적 참고용 — 모든 토큰과 컴포넌트를 브라우저에서 확인 (테마 토글 포함) |
| `README.md` | 이 문서 |

`1.html`, `2.html`는 시스템을 뽑아낸 원본 프로젝트입니다.

## 빠른 시작

새 프로젝트에 `tokens.css`와 `components.css`를 복사한 뒤 링크합니다.

```html
<link rel="stylesheet" href="tokens.css">
<link rel="stylesheet" href="components.css">
```

값은 CSS 변수로, 컴포넌트는 클래스로 사용합니다.

```html
<button class="btn btn-accent">확인</button>
<span class="badge badge-ok">정상</span>

<style>
  .my-box {
    background: var(--panel);
    padding: var(--space-16);
    border-radius: var(--radius-lg);
    color: var(--text);
  }
</style>
```

시스템을 눈으로 훑어보려면 `style-guide.html`을 브라우저에서 열면 됩니다.

## 테마 (다크 / 라이트)

- **기본값은 다크.**
- 사용자 OS가 라이트 모드면 **자동으로 라이트**로 전환됩니다 (`prefers-color-scheme`).
- 수동으로 강제하려면 `<html>`에 `data-theme` 속성을 지정합니다. OS 설정보다 우선합니다.

```html
<html data-theme="light">   <!-- 라이트 강제 -->
<html data-theme="dark">    <!-- 다크 강제 -->
<html>                      <!-- 속성 없음 = OS 설정 자동 -->
```

JS로 토글하는 예시:

```js
// 라이트로
document.documentElement.dataset.theme = 'light';
// OS 자동으로 되돌리기
delete document.documentElement.dataset.theme;
```

## 토큰 요약

단위 규칙: **폰트·간격·라운드는 rem**(1rem = 16px 기준, 사용자 글자 크기에 비례),
**테두리·그림자·포커스 링은 px**.

- **색상** — 배경(`--bg`, `--panel`, `--panel-2`, `--panel-3`), 텍스트(`--text`, `--text-dim`, `--text-mute`), 강조·상태(`--accent`, `--link`, `--ok`, `--warn`, `--err`, `--danger`), 솔리드 위 텍스트(`--on-accent` 등)
- **폰트 크기** — `--fs-caption`(12) · `--fs-body`(14) · `--fs-subtitle`(16) · `--fs-title`(20) · `--fs-heading`(26) · `--fs-display`(40)
- **간격** — 4px 스케일: `--space-4` · `-8` · `-12` · `-16` · `-24` · `-32` · `-48` (+`--space-2`는 미세 여백 예외)
- **라운드** — `--radius-sm`(4) · `--radius-md`(8) · `--radius-lg`(14) · `--radius-pill` · `--radius-circle`
- **그림자** — `--shadow-sm` · `--shadow-md` · `--shadow-lg` · `--ring-accent`
- **기타** — `--transition-fast`/`--transition`, `--z-*`(레이어), `--container-max`

전체 목록과 값은 `tokens.css` 상단 주석과 `style-guide.html`에서 확인하세요.

## 컴포넌트

`components.css`가 제공하는 주요 클래스:

- **버튼** — `.btn` + `.btn-accent` / `.btn-ok` / `.btn-warn` / `.btn-danger` / `.btn-ghost`, 크기 `.btn-sm` / `.btn-lg`
- **카드·패널** — `.card`(`.card-title`, `.card-body`), `.panel`
- **배지·태그** — `.badge` + `.badge-accent` / `.badge-ok` / `.badge-err` / `.badge-neutral`, `.tag`
- **폼** — `.field`, `.label`, `.input`, `.textarea`, `.select`
- **모달** — `.overlay` > `.modal`(`.modal-title`, `.modal-body`, `.modal-actions`)

## 접근성

- 모든 텍스트·상태색 조합이 WCAG 본문 기준 **4.5:1 이상** 대비를 충족합니다.
  (`--text-mute`만 예외로 대형 텍스트·플레이스홀더 전용)
- 포커스 링은 `:focus-visible` — 마우스 클릭 시엔 안 뜨고 키보드 탐색 시에만 표시됩니다.
- `prefers-reduced-motion`을 존중해, 모션 최소화를 켠 사용자에겐 트랜지션이 꺼집니다.
- `color-scheme`으로 스크롤바·기본 폼 컨트롤도 테마에 맞게 렌더됩니다.

## 유지보수 메모

- **라이트 팔레트는 `tokens.css` 안에 두 블록**으로 들어 있습니다 — 하나는 OS 자동용
  (`@media (prefers-color-scheme: light)`), 하나는 수동용 (`[data-theme="light"]`).
  CSS 특성상 중복이 불가피하니, **라이트 색을 바꿀 땐 두 블록 모두** 같은 값으로 수정하세요.
- 간격·라운드 토큰 이름의 숫자는 **px 기준**입니다(예: `--space-16`은 16px = 1rem).
  이름은 의도를 나타내고 실제 값은 rem이에요.
- 색을 바꾸려면 `tokens.css`의 값만 고치면 이 시스템을 쓰는 모든 요소에 반영됩니다.

## 출처

`1.html`, `2.html`의 공통 UI에서 추출. 팔레트는 Tokyo Night 계열 다크 테마 기반입니다.
