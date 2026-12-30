//! In-process search protocol. No serialized row offsets, frame payloads or SQL.
#[derive(Debug, Default)]
pub struct Query {
    pub id: i64,
    pub text: String,
    pub filter: String,
    pub aliases: Vec<String>,
    pub app: String,
    pub from: i64,
    pub until: i64,
    pub before: Option<[i64; 2]>,
}
#[derive(Debug, Default)]
pub struct Page {
    pub rows: Vec<Hit>,
    pub next: Option<[i64; 2]>,
}
#[derive(Debug, Default)]
pub struct Hit {
    pub lane: i64,
    pub at: i64,
    pub text: String,
    pub thumbnail: i64,
    pub boxes: Vec<[i64; 5]>,
    pub line: String,
    pub count: usize,
    pub oldest: i64,
    pub app: String,
}
#[derive(Debug, Copy, Clone)]
pub struct Frame {
    pub lane: i64,
    pub at: i64,
    pub id: i64,
    pub small: bool,
    pub fast: bool,
}
