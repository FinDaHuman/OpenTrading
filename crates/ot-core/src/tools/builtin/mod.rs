//! The tools of the harness itself: always there, never deferred.

mod ask_user;
mod current_time;
mod load_skill;
mod read_result;
mod todo_write;
mod tool_search;

pub use ask_user::ask_user;
pub use current_time::current_time;
pub use load_skill::{SkillSource, load_skill, loadable_names};
pub use read_result::read_result;
pub use todo_write::todo_write;
pub use tool_search::{TOOL_SEARCH, tool_search};

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ask::AskBroker;
    use crate::tools::registry::golden::check_defs;
    use std::sync::Arc;

    #[test]
    fn declared_as_before() {
        check_defs(vec![
            ask_user(Arc::new(AskBroker::default())),
            current_time(None),
            load_skill(Arc::default(), std::sync::Weak::new()),
            read_result(Default::default()),
            todo_write(),
            tool_search(std::sync::Weak::new(), Arc::new(Vec::new), Arc::default()),
        ]);
    }
}
