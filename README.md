# CCTV 아카이브

RTSP 카메라를 무인으로 녹화하고, 브라우저에서 **시각을 짚어 되돌려 보는** 셀프호스트 스택입니다.
`docker compose` 하나로 뜨고, 보는 기기에 인터넷이 없어도 재생됩니다.

- **녹화**: 재인코딩 없이 10분 조각으로 저장합니다.
- **조회**: 타임라인에서 녹화 공백을 보고, 원하는 시각으로 바로 이동합니다. 카메라 두 대를 나란히 볼 수 있습니다.
- **이관**: 끝난 날짜를 아카이브 디렉터리(NAS 등)로 옮기고, 보존기간이 지난 것은 지웁니다.
- **인증**: 모든 요청이 로그인을 거칩니다.

카메라 두 대 기준으로 하루 40~60GB쯤 씁니다.

## 구성

```
카메라 ─ RTSP ─► go2rtc ─► recorder(ffmpeg) ─► record/{cam}/*.ts      오늘
                                                    │  매시간 이관
                                                    ▼
                                               archive/{cam}/{날짜}/   과거

브라우저 ─► caddy :8081 ─► 로그인 확인 ─► archive-server ─► 재생
```

## 설치

Docker와 Docker Compose가 필요합니다.

```bash
git clone https://github.com/joykst96/cctv-archive && cd cctv-archive

# 1. 템플릿을 복사해 값을 채웁니다
cp docker-compose.yml.example docker-compose.yml   # ★ 표시된 곳: UID, TZ, 보존일
cp .env.example .env && chmod 600 .env             # 카메라 계정과 주소
cp go2rtc/go2rtc.yaml.example go2rtc/go2rtc.yaml   # 카메라 RTSP 경로

# 2. 이미지를 빌드하고 뷰어 비밀번호를 정합니다
docker compose build archive-server
./scripts/set-password.sh

# 3. 시작합니다
docker compose up -d
docker compose logs -f archive-server              # 읽은 설정과 카메라 목록이 나옵니다
```

`http://<호스트>:8081/`로 접속해 로그인하면 됩니다.

### 카메라 맞추기

TP-Link Tapo C520WS로만 검증했습니다. 다른 기종은 두 가지를 확인해 주세요.

| 확인할 것 | C520WS | 바꿀 곳 |
|---|---|---|
| RTSP 경로 | `/stream1`(2560×1440), `/stream2`(640×360) | `go2rtc.yaml` |
| 키프레임 간격 | 2초 | `CCTV_GOP_SECONDS`. 틀리면 녹화 공백을 잘못 표시합니다 |

카메라를 늘리려면 `go2rtc.yaml`에 스트림을, `docker-compose.yml`에 `recorder-cam3` 서비스를 추가합니다.
뷰어는 새 카메라를 스스로 찾습니다.

## 설정

모든 항목은 `.example` 파일에 설명과 함께 있습니다. 자주 바꾸는 것은 다음과 같습니다.

| 변수 | 뜻 |
|---|---|
| `TZ` | **필수.** 녹화와 조회에 같은 값을 넣습니다. 다르면 모든 시각이 밀립니다 |
| `CCTV_ARCHIVE_DIR` | 과거 녹화를 둘 곳. 기본은 `./archive` |
| `CCTV_RETENTION_DAYS` | 아카이브 보존일. `0`이면 지우지 않습니다 |
| `CCTV_SESSION_HOURS` | 로그인 유지 시간. 예제는 720(30일) |
| `CCTV_COOKIE_SECURE` | HTTPS로 접속하면 `1`, HTTP로만 접속하면 `0` |

### 외부에서 접속하기

이 스택은 평문 HTTP만 냅니다. **인터넷에 `:8081`을 그대로 열지 마세요.** 리버스 프록시나 터널로 HTTPS를 앞에 두고
`CCTV_COOKIE_SECURE=1`로 바꿉니다. HTTP로 접속하면서 `1`로 두면 로그인이 되지 않습니다.

## 뷰어 조작

| 하고 싶은 것 | 방법 |
|---|---|
| 시각 이동 | 타임라인 클릭·드래그. 휠이나 핀치로 타임라인 확대 |
| ±5초 | 방향키 `←` `→`, 또는 화면 양 끝 더블탭 |
| 재생·정지 | 화면 탭, 스페이스, `▶ 재생` 버튼(TV 리모컨용) |
| 배속 | 배속 버튼, 또는 화면을 누르고 있는 동안만 |
| 화면 확대 | 휠이나 핀치(최대 4배), 확대한 뒤 끌어서 이동 |
| 전체화면 | 화면 가운데 더블클릭·더블탭 |
| 두 대 같이 보기 | 멀티뷰에서 둘째 카메라 선택. 더블클릭하면 하나만 크게 |

멀티뷰, 달력, 사이드바 접기, 영상 높이 조절은 폭 1024px 이상에서만 됩니다.

## 더 보기

운영, 문제 해결, 설계 근거, 개발 방법은 [MAINTENANCE.md](MAINTENANCE.md)에 있습니다.

## 라이선스

MIT ([LICENSE](LICENSE)). 함께 배포되는 hls.js(`server/assets/hls.min.js`)는 Apache-2.0입니다.
