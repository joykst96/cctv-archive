#!/usr/bin/env bash
# 로그인하지 않으면 무엇이 막히고 무엇이 열리는지, 실제 입구에 HTTP로 물어 시험한다.
#
# 경로 한 줄을 잘못 열면 녹화가 그대로 인터넷에 나간다. 단위 테스트로는 볼 수 없다.
# 지금은 caddy/Caddyfile이 막는다. 입구가 바뀌면 "띄우기"만 고치고 "검사"는 그대로 둔다.
#
#   docker build -f server/Dockerfile -t cctv-archive-server:test .
#   scripts/test-gateway.sh cctv-archive-server:test
#
# 카메라도 NAS도 필요 없다. 만든 컨테이너와 네트워크는 끝나면 지운다.
set -euo pipefail

IMAGE="${1:?사용법: scripts/test-gateway.sh <이미지>}"
CADDY="caddy:2.10-alpine" # docker-compose.yml.example 과 같은 버전
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ID="cctv-gwtest-$$"
PASSWORD="gateway-test-password" # 이 테스트 안에서만 쓴다
SECRET="gateway-test-footage"    # 응답에 이 글자가 보이면 샌 것이다
SEG="seg_20260710_120000.ts"

cleanup() {
  docker rm -f "$ID-caddy" "$ID-auth" "$ID-server" >/dev/null 2>&1 || true
  docker network rm "$ID" >/dev/null 2>&1 || true
}
trap cleanup EXIT

# ── 띄우기: 끝나면 $BASE가 입구를 가리킨다 ──

docker network create "$ID" >/dev/null

docker run -d --name "$ID-server" --network "$ID" --network-alias archive-server \
  --tmpfs /record:uid=1000,gid=1000 --entrypoint /bin/sh "$IMAGE" -c "
    mkdir -p /record/cam1 && printf '$SECRET' > /record/cam1/$SEG
    exec archive-server" >/dev/null

HASH="$(printf '%s' "$PASSWORD" | docker run --rm -i "$IMAGE" hash-password)"
docker run -d --name "$ID-auth" --network "$ID" --network-alias auth \
  -e HASH="$HASH" -e CCTV_AUTH_HASH_FILE=/tmp/hash --entrypoint /bin/sh "$IMAGE" -c '
    printf "%s" "$HASH" > /tmp/hash && exec archive-server auth' >/dev/null

# 설정은 마운트하지 않고 복사한다. 원격 도커나 Windows에서도 같은 방식으로 돈다.
docker create --name "$ID-caddy" --network "$ID" -p 127.0.0.1::8081 "$CADDY" >/dev/null
docker cp - "$ID-caddy:/etc/caddy" < <(tar -C "$ROOT/caddy" -cf - Caddyfile)
docker start "$ID-caddy" >/dev/null
BASE="http://$(docker port "$ID-caddy" 8081/tcp | head -1)"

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
for path in / /index.html /hls.min.js /cameras.json /health /verify \
  /cam1/20260710/index.m3u8 /cam1/20260710/timeline.json "/cam1/20260710/$SEG"; do
  check "$path" 303 "$BASE$path"
done

echo "── 로그인 전: 열어 둔 경로를 발판으로 삼는 우회"
for path in "/login/../cameras.json" "/login/..%2fcameras.json" "/login%2f..%2fcameras.json" \
  "//cameras.json" "/./cameras.json" "/tokens.css/../cameras.json" "/tokens.css%2f..%2fcameras.json" \
  "/loginx" "/login/cameras.json" "/logout/../cam1/20260710/$SEG" "/%63ameras.json" \
  "/cam1/20260710/$SEG?x=/login" "/CAMERAS.JSON"; do
  check "$path" "30[1-8]|400|404|405" "$BASE$path"
done

echo "── 로그인 전: 헤더로 속이기"
check "X-Forwarded-Uri: /login" 303 -H "X-Forwarded-Uri: /login" "$BASE/cameras.json"
check "X-Original-URL" 303 -H "X-Original-URL: /login" "$BASE/cameras.json"
check "X-Rewrite-URL" "303|200" -o /dev/null -H "X-Rewrite-URL: /cameras.json" "$BASE/login"
check "위조 쿠키" 303 -H "Cookie: cctv_session=$(printf '0%.0s' $(seq 64))" "$BASE/cameras.json"
check "Upgrade: websocket" 303 --http1.1 -H "Connection: Upgrade" -H "Upgrade: websocket" "$BASE/cameras.json"
for method in HEAD POST PUT DELETE OPTIONS; do
  if [ "$method" = HEAD ]; then set -- -I; else set -- -X "$method"; fi
  check "$method 조각" 303 "$@" "$BASE/cam1/20260710/$SEG"
done

echo "── 로그인 화면은 열려 있어야 한다"
check /login 200 "$BASE/login"
check /tokens.css 200 "$BASE/tokens.css"
check /components.css 200 "$BASE/components.css"

echo "── 로그인 후: 보여야 한다"
COOKIE="$(curl -s -D - -o /dev/null --data-urlencode "password=$PASSWORD" "$BASE/login" |
  tr -d '\r' | sed -n 's/^[Ss]et-[Cc]ookie: \([^;]*\).*/\1/p')"
[ -n "$COOKIE" ] || { echo "FAIL  로그인하지 못했다"; exit 1; }
check / 200 -H "Cookie: $COOKIE" "$BASE/"
check /cameras.json 200 -H "Cookie: $COOKIE" "$BASE/cameras.json"
check "조각" 200 -H "Cookie: $COOKIE" "$BASE/cam1/20260710/$SEG"

echo "── 로그아웃하면 다시 막힌다"
curl -s -o /dev/null -X POST -H "Cookie: $COOKIE" "$BASE/logout"
check /cameras.json 303 -H "Cookie: $COOKIE" "$BASE/cameras.json"

echo "── 보안 헤더"
headers="$(curl -s -D - -o /dev/null "$BASE/login" | tr -d '\r' | tr '[:upper:]' '[:lower:]')"
for h in "x-content-type-options: nosniff" "x-frame-options: deny" \
  "referrer-policy: no-referrer" "content-security-policy: default-src 'self'"; do
  if grep -qF "$h" <<<"$headers"; then echo "ok    $h"; else echo "FAIL  없음: $h"; fail=1; fi
done

[ "$fail" = 0 ] && echo "전부 통과" || echo "실패가 있다"
exit "$fail"
