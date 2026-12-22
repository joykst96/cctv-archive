//! 조각들의 키프레임 인덱스를 미리 만든다.
//!
//! 없어도 재생은 된다. 다만 인덱스 없는 날의 첫 요청이 조각 전체를 훑는다(카메라당 수십 초).

use std::io;
use std::path::Path;

use crate::library::segments_in;
use crate::media::index;

pub fn run(dir: &Path) -> io::Result<()> {
    let names = segments_in(dir)?;
    let started = std::time::Instant::now();
    let (mut built, mut frames) = (0usize, 0usize);
    for n in &names {
        match index::update(&dir.join(n.as_str())) {
            Ok(idx) => {
                built += 1;
                frames += idx.keyframes.len();
            }
            Err(e) => eprintln!("{n}: {e}"),
        }
    }
    eprintln!(
        "조각 {built}/{}개, 키프레임 {frames}개, {:.2}초",
        names.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
