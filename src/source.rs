use std::error::Error;

pub type SourceResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

pub struct Health {
    pub enabled: bool,
    pub captured: u64,
    pub last_capture: Option<i64>,
    pub detail: Option<String>,
}

pub trait Source: Send {
    fn probe(&self) -> SourceResult<bool>;
    fn enable(&mut self) -> SourceResult<()>;
    fn pause(&mut self) -> SourceResult<()>;
    fn backfill(&mut self, record: &crate::Record) -> SourceResult<u64>;
    fn live(&mut self, record: &crate::Record) -> SourceResult<u64>;
    fn health(&self) -> Health;
}
