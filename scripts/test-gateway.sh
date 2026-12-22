#!/usr/bin/env bash
# 로그인하지 않으면 무엇이 막히고 무엇이 열리는지, 실제 입구에 HTTP로 물어 시험한다.
#
# 경로 한 줄을 잘못 열면 녹화가 그대로 인터넷에 나간다. 단위 테스트로는 볼 수 없다.
# 입구가 바뀌면 "띄우기"만 고치고 "검사"는 그대로 둔다.
#
#   docker build -f server/Dockerfile -t cctv-archive-server:test .
#   scripts/test-gateway.sh cctv-archive-server:test
#
#   scripts/test-gateway.sh server/target/release/archive-server   # 도커 없이 바이너리로
#
# 카메라도 NAS도 필요 없다. 만든 컨테이너와 폴더는 끝나면 지운다.
set -euo pipefail

TARGET="${1:?사용법: scripts/test-gateway.sh <이미지 또는 바이너리>}"
ID="cctv-gwtest-$$"
PASSWORD="gateway-test-password" # 이 테스트 안에서만 쓴다
SECRET="gateway-test-footage"    # 응답에 이 글자가 보이면 샌 것이다
SEG="seg_20260710_120000.ts"

# ── 띄우기: 끝나면 $BASE가 입구를 가리킨다 ──

WORK="$(mktemp -d)"
mkdir -p "$WORK/record/cam1" "$WORK/archive" "$WORK/state" "$WORK/secrets"
printf '%s' "$SECRET" >"$WORK/record/cam1/$SEG"

if [ -x "$TARGET" ] && [ -f "$TARGET" ]; then
  BIN="$(cd "$(dirname "$TARGET")" && pwd)/$(basename "$TARGET")"
  PID=""
  cleanup() { [ -z "$PID" ] || kill "$PID" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$WORK"; }
  trap cleanup EXIT
  PORT="${PORT:-18081}"
  cd "$WORK"
  printf '%s' "$PASSWORD" | "$BIN" hash-password >secrets/auth_hash
  CCTV_TZ_OFFSET=+00:00 CCTV_BIND="127.0.0.1:$PORT" "$BIN" 2>server.log &
  PID=$!
  BASE="http://127.0.0.1:$PORT"
else
  cleanup() { docker rm -fv "$ID" >/dev/null 2>&1 || true; rm -rf "$WORK"; }
  trap cleanup EXIT
  printf '%s' "$PASSWORD" | docker run --rm -i "$TARGET" hash-password >"$WORK/secrets/auth_hash"
  # docker-compose.yml.example과 같은 제한을 건다. 제한 때문에 안 도는 것도 여기서 드러난다.
  # 폴더는 마운트하지 않고 복사한다. 원격 도커나 Windows에서도 같은 방식으로 돈다.
  docker create --name "$ID" --init --read-only --cap-drop ALL --security-opt no-new-privileges:true \
    --tmpfs /state:uid=1000,gid=1000 --tmpfs /tmp:uid=1000,gid=1000 \
    -p 127.0.0.1::8081 -e CCTV_AUTH_HASH_FILE=/seed/secrets/auth_hash -e CCTV_RECORD_DIR=/tmp/record \
    -v /seed --entrypoint /bin/sh "$TARGET" -c 'cp -r /seed/record /tmp/record && exec archive-server' >/dev/null
  chmod -R a+rX "$WORK"
  docker cp "$WORK/." "$ID:/seed"
  docker start "$ID" >/dev/null
  BASE="http://$(docker port "$ID" 8081/tcp | head -1)"
fi

for _ in $(seq 1 50); do
  [ "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/login" || true)" = 200 ] && break
  sleep 0.2
done

# ── 검사: HTTP 응답만 본다 ──

fail=0
BODY="$(mktemp)"
trap 'rm -f "$BODY"; cleanup' EXIT

# check <설명> <기대 상태(정규식)> <curl 인자...>
check() {
  local name="$1" want="$2" got leaked=""
  shift 2
  got="$(curl -s --path-as-is -o "$BODY" -w '%{http_code}' --max-time 20 "$@" || true)"
  if [ "$want" != 200 ] && grep -qE "$SECRET|\"dates\"|#EXTM3U" "$BODY"; then leaked=" (내용이 샜다)"; fi
  if [[ "$got" =~ ^($want)$ ]] && [ -z "$leaked" ]; then
    echo "ok    $name → $got"
  else
    echo "FAIL  $name → $got, 기대 $want$leaked"
    fail=1
  fi
}

echo "── 로그인 전: 전부 막혀야 한다"
# 화면이 부른 데이터는 401, 주소창으로 연 것은 로그인 화면으로 가는 303.
for path in / /index.html /viewer.js /viewer.css /hls.worker.js /cameras.json /health /verify \
  /cam1/20260710/index.m3u8 /cam1/20260710/timeline.json "/cam1/20260710/$SEG"; do
  check "$path" 401 "$BASE$path"
  check "$path (주소창)" 303 -H "Accept: text/html" "$BASE$path"
done

echo "── 로그인 전: 열어 둔 경로를 발판으로 삼는 우회"
for path in "/login/../cameras.json" "/login/..%2fcameras.json" "/login%2f..%2fcameras.json" \
  "//cameras.json" "/./cameras.json" "/login.css/../cameras.json" "/login.css%2f..%2fcameras.json" \
  "/loginx" "/login/cameras.json" "/logout/../cam1/20260710/$SEG" "/%63ameras.json" \
  "/cam1/20260710/$SEG?x=/login" "/CAMERAS.JSON" "/healthz/../cameras.json" "/healthz%2f..%2fhealth"; do
  check "$path" "401|400|404|405" "$BASE$path"
done

echo "── 로그인 전: 헤더로 속이기"
check "X-Forwarded-Uri: /login" 401 -H "X-Forwarded-Uri: /login" "$BASE/cameras.json"
check "X-Original-URL" 401 -H "X-Original-URL: /login" "$BASE/cameras.json"
check "X-Rewrite-URL" 200 -o /dev/null -H "X-Rewrite-URL: /cameras.json" "$BASE/login"
check "위조 쿠키" 401 -H "Cookie: cctv_session=$(printf '0%.0s' $(seq 64))" "$BASE/cameras.json"
check "Upgrade: websocket" 401 --http1.1 -H "Connection: Upgrade" -H "Upgrade: websocket" "$BASE/cameras.json"
for method in HEAD POST PUT DELETE OPTIONS; do
  if [ "$method" = HEAD ]; then set -- -I; else set -- -X "$method"; fi
  check "$method 조각" 401 "$@" "$BASE/cam1/20260710/$SEG"
done

echo "── 로그인 화면은 열려 있어야 한다"
check /login 200 "$BASE/login"
check /login.css 200 "$BASE/login.css"
check /theme.js 200 "$BASE/theme.js"
check /healthz 204 "$BASE/healthz"
[ -s "$BODY" ] && { echo "FAIL  /healthz 가 무언가를 말한다"; fail=1; }

echo "── 로그인 후: 보여야 한다"
COOKIE="$(curl -s -D - -o /dev/null --data-urlencode "password=$PASSWORD" "$BASE/login" |
  tr -d '\r' | sed -n 's/^[Ss]et-[Cc]ookie: \([^;]*\).*/\1/p')"
[ -n "$COOKIE" ] || { echo "FAIL  로그인하지 못했다"; exit 1; }
check / 200 -H "Cookie: $COOKIE" "$BASE/"
check /cameras.json 200 -H "Cookie: $COOKIE" "$BASE/cameras.json"
check /health 200 -H "Cookie: $COOKIE" "$BASE/health"
check "조각" 200 -H "Cookie: $COOKIE" "$BASE/cam1/20260710/$SEG"

echo "── 로그아웃하면 다시 막힌다"
curl -s -o /dev/null -X POST -H "Cookie: $COOKIE" "$BASE/logout"
check /cameras.json 401 -H "Cookie: $COOKIE" "$BASE/cameras.json"

echo "── 보안 헤더"
headers="$(curl -s -D - -o /dev/null "$BASE/login" | tr -d '\r' | tr '[:upper:]' '[:lower:]')"
for h in "x-content-type-options: nosniff" "x-frame-options: deny" \
  "referrer-policy: no-referrer" "content-security-policy: default-src 'self'"; do
  if grep -qF "$h" <<<"$headers"; then echo "ok    $h"; else echo "FAIL  없음: $h"; fail=1; fi
done

[ "$fail" = 0 ] && echo "전부 통과" || echo "실패가 있다"
exit "$fail"
