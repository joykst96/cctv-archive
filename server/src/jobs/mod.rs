//! 웹 요청과 무관하게 도는 일.
//!
//! 이관과 인덱서는 한 번 돌고 끝난다. 반복은 바깥(compose)이 맡는다.
//! 감시는 서버 안에서 계속 돈다.

pub mod flush;
pub mod indexer;
pub mod watch;
