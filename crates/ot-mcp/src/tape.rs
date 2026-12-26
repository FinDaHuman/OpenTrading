//! Answers of servers kept outside, for runs that must all see the same data (an eval).

use crate::Error;
use serde_json::Value;

pub trait Tape: Send + Sync {
    /// The answer known for a request. None: ask the server.
    fn answer(&self, server: &str, method: &str, params: &Value) -> Option<Result<Value, Error>>;

    /// What the server answered.
    fn heard(&self, server: &str, method: &str, params: &Value, result: &Value);

    /// No server is ever reached: [`Tape::answer`] knows everything.
    fn is_all(&self) -> bool;
}
