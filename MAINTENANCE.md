# 유지보수

설치와 사용법은 [README.md](README.md)에 있습니다. 여기에는 운영하고 고치는 사람에게 필요한 것을 적습니다.

특정 서버에만 해당하는 내용(호스트 이름, 주소, 마운트, 도메인)은 `MAINTENANCE.local.md`에 적습니다.
`*.local`과 `*.local.*`는 git이 무시합니다.

## 운영

### 컨테이너

| 서비스 | 하는 일 |
|---|---|
| `go2rtc` | 카메라 RTSP를 받아 나눠 준다 |
| `recorder-cam*` | ffmpeg. 10분 조각으로 저장한다 |
| `archive-server` | 유일한 입구. 로그인, 뷰어, HLS, 감시와 알림 |
| `archive-indexer` | 5분마다 키프레임 인덱스(`.idx`)를 만든다. 없어도 재생되지만 첫 요청이 느리다 |
| `archive-flusher` | 매시간 이관하고 보존기간이 지난 것을 지운다 |

### 자주 하는 일

| 할 일 | 명령 |
|---|---|
| 비밀번호 변경 | `./scripts/set-password.sh && docker compose restart archive-server`. 로그인해 있던 기기는 전부 끊긴다 |
| 전체 로그아웃 | `rm state/sessions && docker compose restart archive-server` |
| 로그인 차단 풀기 | `docker compose exec archive-server archive-server unlock` |
| 로그인 실패 보기 | `docker compose logs archive-server \| grep 로그인` |
| 알림 시험 | `docker compose exec archive-server archive-server notify-test` |
| 돌고 있는 코드 확인 | `docker compose exec archive-server archive-server --version`. 소스가 같으면 끝의 지문이 같다 |
| 이관 미리 보기 | `docker compose exec archive-flusher archive-server flush --dry-run` |
| 지금 잘못된 것 | 로그인 후 `/health`. 문제가 있으면 503이고 `problems`에 이유가 나온다 |
| go2rtc 화면 보기 | `docker compose run --rm -p 127.0.0.1:1984:1984 go2rtc` |

비밀번호를 바꾼 뒤에는 `up -d`가 아니라 `restart`를 써야 한다. 설정이 그대로면 `up -d`는 아무것도 하지 않아 옛 비밀번호로 계속 돈다.

### 녹화가 제대로 되는지 볼 때

- **컨테이너 상태가 아니라 조각의 수정 시각을 본다.** 연결은 살아 있고 데이터만 안 오면 상태는 `Up`인데 녹화는 없다.
- **`docker stats`로 메모리 누수를 판단하지 않는다.** 조각을 쓰면서 생긴 페이지 캐시까지 잡힌다. 프로세스의 RSS를 본다.
- 자정 경계는 00:00:00이 아니라 00:00:01쯤이다. 새 날짜의 첫 1~2초는 전날 마지막 조각 안에 있다.
- ffmpeg의 `Non-monotonic DTS`, `Queue input is backward in time` 경고는 카메라가 패킷을 몰아 보낼 때 나온다. 결과물에는 문제가 없었다.

### 알림

서버가 1분마다 녹화 폴더를 보고, 아래 상황을 알린다. 받을 곳을 정하지 않으면 로그에만 남는다(`[알림]`).

| 상황 | 기준 |
|---|---|
| 녹화가 멈췄다 | 조각이 5분 동안 자라지 않음 (`CCTV_STALL_MINUTES`) |
| 이관이 실패했다 | 마지막 이관에 오류가 있거나, 3시간 넘게 성공하지 못함 |
| 누군가 비밀번호를 찾고 있다 | 로그인 실패가 한 시간에 100번을 넘음 |

켜려면 주소를 `secrets/notify_url`에 한 줄로 넣고(`chmod 600`), `docker-compose.yml`에서 `notify_url`과 `CCTV_NOTIFY_` 주석을 푼다.
서버 자체가 꺼지면 알릴 수도 없다. 그것까지 보려면 바깥에서 `/healthz`를 주기적으로 확인한다.

없앤 카메라는 `record/` 아래 폴더도 옮긴다. 남아 있으면 멈춘 카메라로 알고 매일 알린다.

### 로그인 제한

- 한 주소가 다섯 번 틀리면 15분 막는다. 되풀이하면 두 배씩, 최대 하루. IPv6는 /64를 한 주소로 센다.
- 비밀번호 검사는 한 번에 하나만 한다. 몰리면 검사하지 않고 429로 돌려보낸다.
- 전체 실패가 한 시간에 100번을 넘으면 알리고 틀린 응답을 10초 늦춘다. **막지는 않는다.** 막으면 남이 일부러 틀려서 주인을 막을 수 있다.
- 이미 로그인한 기기는 어떤 경우에도 영향받지 않는다.

### 네트워크 스토리지로 이관할 때

- **`CCTV_ARCHIVE_MARKER`를 켠다.** 아카이브 폴더에 그 이름의 빈 파일을 한 번 만들어 둔다.
  NAS가 안 붙으면 그 자리는 로컬의 빈 폴더다. 표시 파일이 없으면 거기에 옮기고 원본을 지우게 된다.
- NFS는 **공유의 루트를** 컨테이너에 연결하고 `CCTV_ARCHIVE_DIR`로 하위 폴더를 가리킨다.
  하위 폴더를 직접 연결하면 도커가 소유자를 바꾸려다 `root_squash`에 막히고, 그 폴더를 지워 버린 적이 있다.
- 보존 삭제는 카메라당 한 번에 7일치까지만 한다. 더 많으면 시계나 설정이 잘못된 것으로 보고 멈춘 뒤 알린다.
  보존일을 줄였거나 오래 꺼 뒀던 경우처럼 맞는 삭제라면 한 번 직접 실행한다:
  `docker compose exec archive-flusher archive-server flush --allow-bulk-delete`
- 이관이 멈추면 로컬 디스크가 찬다. 하루 용량과 남은 공간으로 며칠 버티는지 계산해 둔다.

### 고치면 안 되는 것

`docker-compose.yml`의 녹화 옵션은 실측으로 정한 값이다.

| 하지 말 것 | 이유 |
|---|---|
| `-f hls` | 세그먼트를 통째로 메모리에 쌓는다 |
| `-af aresample=async=1` | 로그는 깨끗해지지만 소리가 1초마다 끊긴다 |
| `-ar 48000` | 오디오 타임스탬프가 거꾸로 간다 |
| `exec` 빼기 | 종료 신호가 ffmpeg에 닿지 않아 마지막 조각이 잘린다 |
| `-timeout` 빼기 | 카메라가 조용히 멈춰도 다시 시작하지 않는다 |
| go2rtc 포트 열기, `archive-server`를 go2rtc와 같은 네트워크에 넣기 | go2rtc는 카메라 비밀번호를 인증 없이 내준다 |
| 비밀번호 해시를 환경변수로 | compose가 `$`를 변수로 해석해 해시가 깨지고, `docker inspect`에도 보인다 |

## 설계

### 디스크

```
record/{cam}/seg_YYYYMMDD_HHMMSS.ts              오늘
archive/{cam}/{YYYYMMDD}/seg_YYYYMMDD_HHMMSS.ts  과거
             └ 각각 옆에 .idx/{조각 이름}.idx
```

DB는 없다. 파일시스템이 유일한 상태다. "아카이브에 같은 바이트로 있는가"는 보면 안다.

조각마다 로컬과 아카이브를 합쳐 하루를 만든다. 이관이 삭제 도중에 끊겨도 빠지는 시간이 없다.
녹화 중인 날의 재생목록은 아카이브를 읽지 않는다. 다만 카메라 목록은 읽으므로, NAS가 오류도 없이 멈추면 뷰어 첫 화면이 뜨지 않는다.

이관 순서는 **복사 → 다시 읽어 바이트 비교 → 로컬 삭제**이고, 바꾸면 안 된다.
보존기간이 지난 것은 이관보다 먼저, 이관의 성패와 상관없이 지운다. 아카이브가 가득 차서 이관이 실패할 때 지우지 않으면 영영 회복되지 않는다.
같은 이름의 다른 녹화가 아카이브에 이미 있으면(시계가 뒤로 간 경우) 덮어쓰지 않고 `.conflict-`를 붙여 둘 다 남긴다.

### 재생

- **저장 단위와 재생 단위가 다르다.** 디스크는 600초 조각이지만 플레이어에는 `#EXT-X-BYTERANGE`로 6초씩 준다.
  통째로 주면 조각 하나(수백 MB)를 다 받아야 첫 화면이 나온다.
- **길이는 PCR로 잰다.** `EXTINF = 다음 키프레임 PCR − 현재 키프레임 PCR`. 조각 안의 `last − first`를 쓰면 하루 몇 초가 쌓인다.
- **프래그먼트는 키프레임 앞의 PAT에서 자른다.** 키프레임부터 주면 hls.js가 앞부분을 버린다.
- **PCR이 뒤로 가면 ffmpeg가 재시작한 것이다.** `#EXT-X-DISCONTINUITY`를 넣고 시각을 다시 박는다.
  PCR은 26.5시간마다 한 바퀴 도는데, 이것과는 구분한다.
- 불연속이 있는 날의 재생은 **브라우저로** 확인한다. ffmpeg의 HLS 입력은 불연속을 넘어 정확히 탐색하지 못한다.

### 코드

의존 방향은 한쪽뿐이다: `cli → http → auth, jobs, hls → library, media`

| `server/src/` | 맡은 일 |
|---|---|
| `cli.rs` | 서브커맨드 |
| `config.rs` | 환경변수. 여기서만 읽는다 |
| `http/` | 라우팅, 조각 전송, 화면 자산 |
| `auth/` | 로그인, 세션, 시도 제한. 로그인 없이 열리는 경로는 `OPEN` 목록이 전부다 |
| `jobs/` | 이관·보존 삭제, 인덱서, 감시. **녹화를 지우는 코드는 `jobs/flush.rs`뿐이다** |
| `hls/` | 재생목록과 타임라인 |
| `library/` | 어떤 녹화가 어디 있나. 디스크 배치를 아는 곳 |
| `media/` | TS 파싱과 키프레임 인덱스 |
| `notify.rs` | 알림 전송. `curl`에 맡긴다 |
| `clock.rs` | 날짜. 시스템의 `date`에 맡긴다 |

카메라 이름, 날짜, 조각 이름은 `library`의 `CamId`, `Day`, `SegmentName`으로 다룬다.
검사를 통과해야만 만들어지므로 경로 조작이 끼어들 자리가 없다. 새 경로를 받을 때도 이 타입을 쓴다.

화면은 React와 TypeScript다. 빌드한 결과를 서버 바이너리에 박으므로 보는 기기에 인터넷이 없어도 된다.

| `web/src/` | 맡은 일 |
|---|---|
| `core/` | 시각, 타임라인, 동기화, 제스처 계산. 화면도 네트워크도 모른다. 테스트는 여기에 몰려 있다 |
| `player/` | `<video>`와 hls.js |
| `api/` | 서버 응답. 로그인이 끝난 것(401)과 녹화가 없는 것(404)을 구분한다 |
| `state/` | 화면 상태와 조작. 두 화면의 시각을 여기서 맞춘다 |
| `ui/` | React 컴포넌트 |
| `design-tokens/` | 디자인 토큰 사본. **고치지 않는다**([출처](web/src/design-tokens/SOURCE.md)) |
| `styles/` | 앱 스타일. 이 앱만의 토큰은 `app.tokens.css` |

- **재생 시각은 React 상태에 넣지 않는다.** 초마다 여러 번 바뀌어 화면 전체를 다시 그리게 된다. `viewer.onTick`으로 받아 직접 쓴다.
- **시각은 녹화한 곳의 시간대로 계산한다.** 타임라인 응답의 `utc_offset`을 쓴다. 브라우저 시간대를 쓰면 해외에서 어긋난다.
- **인라인 스크립트와 `<style>`은 못 쓴다.** 보안 정책(CSP)이 막는다.
- 로그인 화면이 새 파일을 부르면 서버의 `auth::OPEN`에도 넣어야 한다. 테스트가 알려 준다.
- `light-dark()`와 `color-mix()`는 빌드가 미리 계산한다(`web/scripts/flatten-colors.mjs`). TV의 오래된 브라우저가 모르기 때문이다.

## 개발

Rust, Node 22, `date`, `curl`이 필요하다. Windows에서는 Git Bash에서 돌린다.

```bash
(cd web && npm ci && npm run build)                # 서버보다 먼저. 결과가 바이너리에 박힌다
cargo build --release --manifest-path server/Cargo.toml
./scripts/set-password.sh                          # 비밀번호 없이는 뜨지 않는다
./server/target/release/archive-server             # http://127.0.0.1:8081/
```

화면을 고칠 때는 서버를 띄워 둔 채 `cd web && npm run dev`로 연다. 저장하면 바로 보이고, 데이터는 8081의 서버에서 받는다.

### 테스트

```bash
(cd web && npm test)                               # 타입, 토큰 규칙, 계산
cargo test --manifest-path server/Cargo.toml

# 로그인 없이 닿는 경로가 없는지 실제 입구로 확인
docker build -f server/Dockerfile -t cctv-archive-server:test .
scripts/test-gateway.sh cctv-archive-server:test
scripts/test-gateway.sh server/target/release/archive-server   # 도커 없이
```

`server/tests/`는 빌드된 바이너리를 밖에서만 다룬다. 안쪽 구조를 바꿔도 그대로 통과해야 한다.
재생목록 출력은 `tests/golden/`과 바이트까지 비교한다. 의도해서 바꿨을 때만 다시 쓰고, `git diff`를 읽어 본다.

```bash
UPDATE_GOLDEN=1 cargo test --manifest-path server/Cargo.toml --test playback
```

### 이미지 빌드

Dockerfile은 의존성을 캐시하려고 빈 `main`을 먼저 빌드한다. 소스의 수정 시각이 그보다 오래되면 cargo가 다시 빌드하지 않아
**아무 일도 안 하는 바이너리**가 실린다. 그래서 `touch`를 하고, 끝에서 `--version` 출력을 확인한다.
