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
| `archive-server` | 뷰어와 HLS |
| `archive-indexer` | 5분마다 키프레임 인덱스(`.idx`)를 만든다. 없어도 재생되지만 첫 요청이 느리다 |
| `archive-flusher` | 매시간 이관하고 보존기간이 지난 것을 지운다 |
| `auth`, `caddy` | 로그인과 유일한 입구 |

### 자주 하는 일

| 할 일 | 명령 |
|---|---|
| 비밀번호 변경 | `./scripts/set-password.sh && docker compose restart auth` |
| 전체 로그아웃 | `docker compose restart auth` |
| 이관 미리 보기 | `docker compose exec archive-flusher archive-server flush --dry-run` |
| 마지막 이관 결과 | 로그인 후 `/health`. `at`이 하루 넘게 지났으면 이관이 멈춘 것이다 |
| go2rtc 화면 보기 | `docker compose run --rm -p 127.0.0.1:1984:1984 go2rtc` |

비밀번호를 바꾼 뒤에는 `up -d`가 아니라 `restart`를 써야 한다. 설정이 그대로면 `up -d`는 아무것도 하지 않아 옛 해시로 계속 돈다.

### 녹화가 제대로 되는지 볼 때

- **컨테이너 상태가 아니라 조각의 수정 시각을 본다.** 연결은 살아 있고 데이터만 안 오면 상태는 `Up`인데 녹화는 없다.
- **`docker stats`로 메모리 누수를 판단하지 않는다.** 조각을 쓰면서 생긴 페이지 캐시까지 잡힌다. 프로세스의 RSS를 본다.
- 자정 경계는 00:00:00이 아니라 00:00:01쯤이다. 새 날짜의 첫 1~2초는 전날 마지막 조각 안에 있다.
- ffmpeg의 `Non-monotonic DTS`, `Queue input is backward in time` 경고는 카메라가 패킷을 몰아 보낼 때 나온다. 결과물에는 문제가 없었다.

### 네트워크 스토리지로 이관할 때

- NFS는 **공유의 루트를** 컨테이너에 연결하고 `CCTV_ARCHIVE_DIR`로 하위 폴더를 가리킨다.
  하위 폴더를 직접 연결하면 도커가 소유자를 바꾸려다 `root_squash`에 막히고, 그 폴더를 지워 버린 적이 있다.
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
| go2rtc 포트 열기 | 카메라 비밀번호를 인증 없이 내준다 |
| 비밀번호 해시를 환경변수로 | compose가 `$`를 변수로 해석해 해시가 깨지고, `docker inspect`에도 보인다 |

## 설계

### 디스크

```
record/{cam}/seg_YYYYMMDD_HHMMSS.ts              오늘
archive/{cam}/{YYYYMMDD}/seg_YYYYMMDD_HHMMSS.ts  과거
             └ 각각 옆에 .idx/{조각 이름}.idx
```

DB는 없다. 파일시스템이 유일한 상태다. "아카이브에 같은 바이트로 있는가"는 보면 안다.

이관 순서는 **복사 → 다시 읽어 바이트 비교 → 로컬 삭제**이고, 바꾸면 안 된다.
보존기간 삭제는 이관이 전부 성공했을 때만 돈다. 지우는 것이 유일본이기 때문이다.

### 재생

- **저장 단위와 재생 단위가 다르다.** 디스크는 600초 조각이지만 플레이어에는 `#EXT-X-BYTERANGE`로 6초씩 준다.
  통째로 주면 조각 하나(수백 MB)를 다 받아야 첫 화면이 나온다.
- **길이는 PCR로 잰다.** `EXTINF = 다음 키프레임 PCR − 현재 키프레임 PCR`. 조각 안의 `last − first`를 쓰면 하루 몇 초가 쌓인다.
- **프래그먼트는 키프레임 앞의 PAT에서 자른다.** 키프레임부터 주면 hls.js가 앞부분을 버린다.
- **PCR이 뒤로 가면 ffmpeg가 재시작한 것이다.** `#EXT-X-DISCONTINUITY`를 넣고 시각을 다시 박는다.
  PCR은 26.5시간마다 한 바퀴 도는데, 이것과는 구분한다.
- 불연속이 있는 날의 재생은 **브라우저로** 확인한다. ffmpeg의 HLS 입력은 불연속을 넘어 정확히 탐색하지 못한다.

### 코드

의존 방향은 한쪽뿐이다: `cli → http, auth, jobs → hls → library, media`

| `server/src/` | 맡은 일 |
|---|---|
| `cli.rs` | 서브커맨드 |
| `config.rs` | 환경변수. 여기서만 읽는다 |
| `http/` | 라우팅, 조각 전송, 화면 자산 |
| `auth.rs` | 로그인과 세션 |
| `jobs/` | 이관·보존 삭제, 인덱서. **녹화를 지우는 코드는 `jobs/flush.rs`뿐이다** |
| `hls/` | 재생목록과 타임라인 |
| `library/` | 어떤 녹화가 어디 있나. 디스크 배치를 아는 곳 |
| `media/` | TS 파싱과 키프레임 인덱스 |
| `clock.rs` | 날짜. 시스템의 `date`에 맡긴다 |

카메라 이름, 날짜, 조각 이름은 `library`의 `CamId`, `Day`, `SegmentName`으로 다룬다.
검사를 통과해야만 만들어지므로 경로 조작이 끼어들 자리가 없다. 새 경로를 받을 때도 이 타입을 쓴다.

## 개발

Rust와 Unix 환경이 필요하다. `date`와 `/dev/urandom`을 쓴다.

```bash
cargo build --release --manifest-path server/Cargo.toml
CCTV_BIND=127.0.0.1:8082 ./server/target/release/archive-server
```

화면(`index.html`)도 바이너리에 박히므로 고치면 다시 빌드해야 보인다.

### 테스트

```bash
cargo test --manifest-path server/Cargo.toml
cargo test --manifest-path server/Cargo.toml -- --ignored   # 알려진 결함. 고치기 전에는 실패하는 게 맞다

# 로그인 없이 닿는 경로가 없는지 실제 입구로 확인
docker build -f server/Dockerfile -t cctv-archive-server:test .
scripts/test-gateway.sh cctv-archive-server:test
```

`server/tests/`는 빌드된 바이너리를 밖에서만 다룬다. 안쪽 구조를 바꿔도 그대로 통과해야 한다.
재생목록 출력은 `tests/golden/`과 바이트까지 비교한다. 의도해서 바꿨을 때만 다시 쓰고, `git diff`를 읽어 본다.

```bash
UPDATE_GOLDEN=1 cargo test --manifest-path server/Cargo.toml --test playback
```

### 이미지 빌드

Dockerfile은 의존성을 캐시하려고 빈 `main`을 먼저 빌드한다. 소스의 수정 시각이 그보다 오래되면 cargo가 다시 빌드하지 않아
**아무 일도 안 하는 바이너리**가 실린다. 그래서 `touch`를 하고, 끝에서 `--version` 출력을 확인한다.
