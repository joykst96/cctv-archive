//! 블랙박스 테스트의 공용 도구.
//!
//! 빌드된 바이너리를 **밖에서만** 다룬다. 내부 모듈을 어떻게 옮기고 쪼개도
//! 이 테스트는 그대로 돌아야 한다 — 그게 리팩토링의 안전망이 되는 조건이다.
#![allow(dead_code)] // 테스트 파일마다 쓰는 도구가 다르다

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const BIN: &str = env!("CARGO_BIN_EXE_archive-server");
const PACKET: usize = 188;
pub const HZ: u64 = 27_000_000;
/// PCR이 0으로 돌아가는 지점 (33비트 × 300).
pub const PCR_WRAP: u64 = (1 << 33) * 300;

// ── 합성 TS 조각 ──────────────────────────────────────────────

fn packet(header: &[u8], fill: u8) -> Vec<u8> {
    let mut p = vec![fill; PACKET];
    p[..header.len()].copy_from_slice(header);
    p
}

fn pcr_packet(ticks: u64, flags: u8) -> Vec<u8> {
    let ticks = ticks % PCR_WRAP;
    let (base, ext) = (ticks / 300, ticks % 300);
    packet(
        &[
            0x47,
            0x41,
            0x00,
            0x30,
            0x07,
            flags,
            (base >> 25) as u8,
            (base >> 17) as u8,
            (base >> 9) as u8,
            (base >> 1) as u8,
            ((base & 1) << 7) as u8 | 0x7e | (ext >> 8) as u8,
            ext as u8,
        ],
        0xaa,
    )
}

/// 실제 조각의 뼈대만 본뜬다: `PAT → PMT → 키프레임(RAI+PCR) → 본체 → PCR`.
///
/// `start`는 첫 키프레임의 PCR(27MHz 틱), `keyframes`는 거기서부터의 초.
pub fn segment(start: u64, keyframes: &[f64]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, at) in keyframes.iter().enumerate() {
        let pcr = start + (at * HZ as f64) as u64;
        out.extend(packet(&[0x47, 0x40, 0x00, 0x10], 0xff)); // PAT
        out.extend(packet(&[0x47, 0x50, 0x00, 0x10], 0xff)); // PMT
        out.extend(pcr_packet(pcr, 0x50)); // RAI + PCR
        // 프래그먼트마다 바이트 수가 다르게. 같으면 오프셋이 뒤바뀌어도 통과한다.
        for _ in 0..(2 + i % 3) {
            out.extend(packet(&[0x47, 0x01, 0x00, 0x10], i as u8));
        }
        out.extend(pcr_packet(pcr + HZ * 3 / 2, 0x10)); // PCR만. 키프레임이 아니다
    }
    out
}

/// GOP 2초짜리 정상 조각.
pub fn steady(start: u64, seconds: u64) -> Vec<u8> {
    let ks: Vec<f64> = (0..seconds / 2).map(|i| (i * 2) as f64).collect();
    segment(start, &ks)
}

// ── 작업 디렉터리 ─────────────────────────────────────────────

pub struct Site {
    dir: tempfile::TempDir,
}

impl Site {
    pub fn new() -> Self {
        let site = Site { dir: tempfile::tempdir().unwrap() };
        fs::create_dir_all(site.record()).unwrap();
        fs::create_dir_all(site.archive()).unwrap();
        site
    }
    pub fn root(&self) -> &Path {
        self.dir.path()
    }
    pub fn record(&self) -> PathBuf {
        self.root().join("record")
    }
    pub fn archive(&self) -> PathBuf {
        self.root().join("archive")
    }
    pub fn live(&self, cam: &str, name: &str) -> PathBuf {
        self.record().join(cam).join(name)
    }
    pub fn archived(&self, cam: &str, name: &str) -> PathBuf {
        self.archive().join(cam).join(&name[4..12]).join(name)
    }
    /// 바이너리를 이 디렉터리에 묶어 준비한다. 바깥 `CCTV_*`는 새어 들지 않는다.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        for (k, _) in std::env::vars() {
            if k.starts_with("CCTV_") {
                c.env_remove(k);
            }
        }
        c.args(args)
            .current_dir(self.root())
            .env("TZ", "UTC")
            .env("CCTV_TZ_OFFSET", "+09:00")
            .env("CCTV_RECORD_DIR", self.record())
            .env("CCTV_ARCHIVE_DIR", self.archive());
        c
    }
    pub fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        self.command(args).envs(env.iter().copied()).output().unwrap()
    }
    /// 디렉터리 전체의 (상대경로, 내용). "아무것도 안 바뀌었다"를 증명할 때 쓴다.
    pub fn snapshot(&self) -> Vec<(String, Vec<u8>)> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if p.is_dir() {
                    out.push((format!("{rel}/"), Vec::new()));
                    walk(root, &p, out);
                } else {
                    out.push((rel, fs::read(&p).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(self.root(), self.root(), &mut out);
        out.sort();
        out
    }
}

pub fn put(path: PathBuf, body: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

// ── 서버 프로세스와 HTTP ──────────────────────────────────────

pub const PASSWORD: &str = "correct horse battery";
pub const FORM: (&str, &str) = ("Content-Type", "application/x-www-form-urlencoded");

pub fn hash_password(site: &Site, password: &str) -> Output {
    let mut child = site
        .command(&["hash-password"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(password.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

pub struct Server {
    child: Child,
    port: u16,
    /// 요청에 `Cookie`를 직접 주지 않으면 이것을 붙인다.
    cookie: Option<String>,
}

impl Server {
    fn spawn(mut command: Command) -> Self {
        // 0번 포트로 빈 자리를 얻고 놓아준다. 바이너리는 실제 포트를 알려주지 않는다.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child = command
            .env("CCTV_BIND", format!("127.0.0.1:{port}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut server = Server { child, port, cookie: None };
        let deadline = Instant::now() + Duration::from_secs(20);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if let Some(status) = server.child.try_wait().unwrap() {
                panic!("서버가 뜨지 못하고 끝났다: {status}");
            }
            assert!(Instant::now() < deadline, "서버가 20초 안에 뜨지 않았다");
            std::thread::sleep(Duration::from_millis(20));
        }
        server
    }
    /// 로그인하지 않은 서버.
    pub fn start(site: &Site, env: &[(&str, &str)]) -> Self {
        let file = site.root().join("secrets/auth_hash");
        if !file.exists() {
            let out = hash_password(site, PASSWORD);
            assert!(out.status.success());
            put(file, &out.stdout);
        }
        let mut command = site.command(&[]);
        command.envs(env.iter().copied());
        Self::spawn(command)
    }
    /// 로그인까지 마친 서버. 재생을 시험하는 테스트가 쓴다.
    pub fn archive(site: &Site) -> Self {
        let mut server = Self::start(site, &[]);
        server.cookie = Some(server.login(PASSWORD, "/").cookie());
        server
    }
    pub fn login(&self, password: &str, next: &str) -> Response {
        self.login_with(password, next, &[])
    }
    pub fn login_with(&self, password: &str, next: &str, headers: &[(&str, &str)]) -> Response {
        let body = format!("next={next}&password={}", password.replace(' ', "+"));
        self.post("/login", &[&[FORM], headers].concat(), body.as_bytes())
    }
    pub fn get(&self, path: &str) -> Response {
        self.send("GET", path, &[], b"").unwrap()
    }
    pub fn get_with(&self, path: &str, headers: &[(&str, &str)]) -> Response {
        self.send("GET", path, headers, b"").unwrap()
    }
    pub fn post(&self, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Response {
        self.send("POST", path, headers, body).unwrap()
    }
    /// 경로를 **정규화하지 않고** 그대로 보낸다. 일반 클라이언트는 `..`를 접어버려
    /// 경로 조작을 시험할 수 없다. 서버가 응답 없이 끊으면 `None`.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Option<Response> {
        let mut s = self.request(method, path, headers, body)?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).ok()?;
        Response::parse(&raw)
    }
    /// 답을 기다리지 않고 끊는다.
    pub fn send_and_hang_up(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        after: Duration,
    ) {
        let _open = self.request(method, path, headers, body).unwrap();
        std::thread::sleep(after);
    }
    fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Option<TcpStream> {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n");
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        if let (Some(c), false) = (&self.cookie, headers.iter().any(|(k, _)| *k == "Cookie")) {
            head.push_str(&format!("Cookie: {c}\r\n"));
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        s.write_all(head.as_bytes()).ok()?;
        s.write_all(body).ok()?;
        Some(s)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    fn parse(raw: &[u8]) -> Option<Self> {
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        Some(Response { status, headers, body: raw[split + 4..].to_vec() })
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    /// `Set-Cookie`에서 브라우저가 되돌려 보낼 부분만.
    pub fn cookie(&self) -> String {
        self.header("set-cookie").expect("쿠키가 없다").split(';').next().unwrap().to_string()
    }
    pub fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

// ── 기준 출력 ─────────────────────────────────────────────────

/// `tests/golden/{name}`과 바이트까지 비교한다.
/// 출력을 **의도해서** 바꿨을 때만 `UPDATE_GOLDEN=1 cargo test`로 다시 쓰고, diff를 읽는다.
pub fn golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        put(path, actual.as_bytes());
        return;
    }
    let expected = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("기준 출력이 없다 {}: {e}", path.display()));
    if expected != actual {
        let at = expected.lines().zip(actual.lines()).position(|(a, b)| a != b);
        let line = at.unwrap_or(expected.lines().count().min(actual.lines().count()));
        panic!(
            "{name} 이 기준과 다르다. {}번째 줄\n  기준: {:?}\n  지금: {:?}",
            line + 1,
            expected.lines().nth(line),
            actual.lines().nth(line)
        );
    }
}

// ── 날짜 ──────────────────────────────────────────────────────

/// UTC로 n일 전. 바이너리에도 `TZ=UTC`를 주므로 같은 날을 가리킨다.
/// 서버의 날짜 계산과 **다른 방법**으로 구해야 서로를 검증한다(Hinnant의 civil_from_days).
pub fn days_ago(n: i64) -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let z = secs / 86_400 - n + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}")
}
