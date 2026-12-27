//! Nobody watches an eval, and a gate that nobody answers refuses every call that asks, so `web_fetch` would
//! fail on every new domain and the run would measure a harness that cannot read a page.
//!
//! What may pass is a list, not "read-only": `read_file` is read-only too, and asks for paths outside the
//! workspace, which an unattended model must not reach.

use ot_core::permission::gate::{ApprovalRequest, Choice, LOOP_SCOPE, PermissionGate};
use std::sync::Arc;

fn verdict(request: &ApprovalRequest) -> Choice {
    let looped = request.scope.as_deref() == Some(LOOP_SCOPE);
    if request.tool == "web_fetch" && !looped && request.choices.contains(&Choice::Once) {
        Choice::Once
    } else {
        Choice::Deny
    }
}

/// Answers every approval from now on.
pub fn answer(gate: &Arc<PermissionGate>, who: &'static str) {
    let responder = Arc::downgrade(gate);
    gate.attach(move |pending| {
        let Some(gate) = responder.upgrade() else { return };
        for request in pending {
            let gate = gate.clone();
            // Not from inside the gate's own call.
            tokio::spawn(async move {
                gate.respond(
                    request.id,
                    verdict(&request),
                    Some(&format!("{who}: không có người duyệt")),
                );
            });
        }
    });
}
