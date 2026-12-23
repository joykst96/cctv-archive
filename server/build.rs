//! 소스 내용의 지문을 바이너리에 박는다. 버전 번호는 올리는 걸 잊지만 내용은 거짓말을 못 한다.
//! 컨테이너마다 다른 코드가 도는지 `--version` 한 줄로 비교할 수 있다.

use std::path::{Path, PathBuf};

fn collect(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for e in std::fs::read_dir(path).unwrap() {
            collect(&e.unwrap().path(), out);
        }
    } else {
        out.push(path.to_path_buf());
    }
}

fn main() {
    let mut files = Vec::new();
    // 없으면 include_str!가 파일마다 따로 실패한다. 무엇을 해야 하는지 한 번만 말한다.
    if !Path::new("../web/dist/index.html").is_file() {
        println!("cargo:rerun-if-changed=../web/dist");
        panic!("화면이 빌드되지 않았다. 먼저: cd web && npm ci && npm run build");
    }
    for root in ["src", "../web/dist", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={root}");
        collect(Path::new(root), &mut files);
    }
    files.sort_by_key(|p| p.to_string_lossy().replace('\\', "/"));
    // FNV-1a. 위조를 막으려는 게 아니라 구분하려는 것이라 이걸로 충분하다.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for f in files {
        for b in std::fs::read(&f).unwrap() {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=SOURCE_ID={hash:016x}");
}
