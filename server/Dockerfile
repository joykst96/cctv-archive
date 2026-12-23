# 빌드 컨텍스트는 **프로젝트 루트**다. 서버가 `web/`을 빌드한 결과를 바이너리에 박는다.
#   docker build -f server/Dockerfile .
#
# :latest 금지 — 무인 환경의 조용한 드리프트를 막는다 (alexxit/go2rtc:1.9.9 와 같은 이유).
FROM node:22.23-slim AS web

WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm test && npm run build


FROM rust:1.97-slim AS builder

# 알림 테스트가 진짜 curl로 요청을 보낸다.
RUN apt-get update && apt-get install -y --no-install-recommends curl && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# 의존성만 먼저 받아 캐시한다. 소스가 바뀌어도 이 층은 다시 안 돈다.
COPY server/Cargo.toml server/Cargo.lock ./server/
RUN mkdir -p server/src && echo 'fn main() {}' > server/src/main.rs \
 && cd server && cargo build --release --locked && rm -rf src target/release/archive-server*

COPY server/build.rs ./server/
COPY --from=web /web/dist/ ./web/dist/
COPY server/tests/ ./server/tests/
COPY server/src/ ./server/src/

WORKDIR /build/server
# `COPY`는 원본 mtime을 보존한다. 소스가 위 더미 빌드보다 오래됐으면 cargo는
# "다시 빌드할 필요 없다"고 판단하고 **더미 바이너리를 그대로 남긴다.**
# `fn main() {}`은 조용히 exit 0 하므로 컨테이너가 로그도 없이 죽는다. 실제로 겪었다.
RUN find src -name '*.rs' -exec touch {} +

# 테스트는 실제 조각에서 뜯은 픽스처로 돈다. 이미지에 깨진 파서가 실려서는 안 된다.
# 단, 테스트는 별도 바이너리라 통과해도 위 함정을 못 잡는다. --version으로 직접 확인한다.
RUN cargo test --release --locked \
 && cargo build --release --locked \
 && ./target/release/archive-server --version | tee /dev/stderr | grep -q '^archive-server '


FROM debian:trixie-slim

# tzdata: TZ=Asia/Seoul 이 `date +%z` 로 +0900 을 내려면 필요하다.
#         이 값이 PDT 오프셋이 된다. 없으면 UTC로 조용히 밀린다.
# ca-certificates, curl: HEALTHCHECK와 알림 전송.
RUN apt-get update \
 && apt-get install -y --no-install-recommends tzdata ca-certificates curl \
 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/server/target/release/archive-server /usr/local/bin/archive-server

# 조각은 호스트의 1000:1000 소유다. 서버는 .idx 사이드카를 **써야** 하므로
# 볼륨을 읽기전용으로 걸 수 없고, UID가 맞아야 한다.
USER 1000:1000

ENV CCTV_RECORD_DIR=/record \
    CCTV_STATE_DIR=/state \
    CCTV_BIND=0.0.0.0:8081

EXPOSE 8081

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -fsS http://localhost:8081/healthz || exit 1

ENTRYPOINT ["/usr/local/bin/archive-server"]
