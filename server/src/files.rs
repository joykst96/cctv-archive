//! 파일 쓰기.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::random;

/// 통째로 바뀌거나 그대로거나. 반쯤 쓰인 파일을 남이 읽는 일이 없다.
///
/// 임시 파일 이름은 매번 다르다. 고정하면 같은 파일을 동시에 쓰는 요청끼리
/// 서로의 임시 파일을 옮겨 가서 실패한다(서버와 인덱서는 다른 컨테이너라 잠금도 안 통한다).
pub fn write_atomic(path: &Path, body: &[u8]) -> io::Result<()> {
    replace(path, body, OpenOptions::new().write(true).create_new(true))
}

/// 소유자만 읽는다.
pub fn write_private(path: &Path, body: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    replace(path, body, &options)
}

fn replace(path: &Path, body: &[u8], options: &OpenOptions) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", random::suffix()));
    let tmp = PathBuf::from(tmp);
    let written = options.open(&tmp).and_then(|f| fill(f, body)).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    written
}

fn fill(mut file: File, body: &[u8]) -> io::Result<()> {
    file.write_all(body)?;
    file.sync_all()
}
