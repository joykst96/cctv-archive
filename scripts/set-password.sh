#!/bin/sh
# 뷰어 비밀번호를 argon2 해시로 바꿔 secrets/auth_hash에 넣는다.
#
# 비밀번호는 인자로 받지 않는다 — 셸 히스토리와 `ps` 출력에 남는다.
# 화면에도 찍지 않는다. 파일에는 해시만 들어간다.
set -eu
cd "$(dirname "$0")/.."

BIN=./server/target/release/archive-server
IMAGE=cctv-archive-server:0.2.0 # docker-compose.yml 과 같은 이름
if [ -x "$BIN" ]; then
  hash_password() { "$BIN" hash-password; }
elif docker image inspect "$IMAGE" >/dev/null 2>&1; then
  hash_password() { docker run --rm -i "$IMAGE" hash-password; }
else
  echo "먼저 빌드할 것: docker compose build archive-server" >&2
  exit 1
fi
[ -e /dev/tty ] || { echo "터미널이 없다. 실제 셸에서 실행할 것." >&2; exit 1; }

printf '뷰어 비밀번호(12자 이상): ' > /dev/tty
stty -echo < /dev/tty
# shellcheck disable=SC2162
IFS= read -r PW < /dev/tty
stty echo < /dev/tty
printf '\n' > /dev/tty

printf '한 번 더: ' > /dev/tty
stty -echo < /dev/tty
IFS= read -r PW2 < /dev/tty
stty echo < /dev/tty
printf '\n' > /dev/tty

[ "$PW" = "$PW2" ] || { echo "두 입력이 다르다." >&2; exit 1; }

HASH=$(printf '%s' "$PW" | hash_password)   # 12자 미만이면 여기서 거부한다
unset PW PW2

# 환경변수가 아니라 파일로 둔다. compose가 `$`를 변수로 해석하지 않고,
# `docker inspect`나 /proc/<pid>/environ 으로도 새지 않는다.
mkdir -p secrets
chmod 700 secrets
printf '%s\n' "$HASH" > secrets/auth_hash
chmod 600 secrets/auth_hash

echo "secrets/auth_hash 에 넣었다. 적용:"
echo "  docker compose restart archive-server   # 로그인해 있던 기기는 전부 끊긴다"
