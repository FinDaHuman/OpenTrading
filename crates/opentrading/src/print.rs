//! `opentrading -p`: one turn without the TUI. For now the question goes to the model as it is; the agent
//! takes over in phase 3.

use crate::args::Print;
use futures::StreamExt;
use ot_base::paths::Home;
use ot_core::chat::{Override, describe_error, resolve_target};
use ot_llm::catalog::CatalogStore;
use ot_llm::retry::{RetryOptions, retry_text};
use ot_llm::{Event, Message, ModelError, Request};
use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub async fn run(options: Print) -> ExitCode {
    let prompt = match options.prompt.clone() {
        Some(prompt) => prompt,
        None => {
            let mut text = String::new();
            if let Err(error) = std::io::stdin().read_to_string(&mut text) {
                return crate::fail(&error.to_string());
            }
            text
        }
    };
    if prompt.trim().is_empty() {
        return crate::fail("Thiếu câu hỏi: opentrading -p \"câu hỏi\" (hoặc đưa qua stdin).");
    }
    match answer(&options, prompt.trim()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => crate::fail(&describe_error(&error)),
    }
}

async fn answer(options: &Print, prompt: &str) -> Result<(), ModelError> {
    let home = Home::from_env();
    let wanted = options.model.as_deref().and_then(|m| m.split_once('/'));
    let wanted = Override {
        provider: wanted.map(|w| w.0.into()),
        model: wanted.map(|w| w.1.into()),
    };
    let model = resolve_target(&home, &CatalogStore::new(&home), &wanted)
        .await?
        .model(None)?;
    let request = Request {
        messages: vec![Message::user(prompt)],
        ..Request::default()
    };
    let retry = RetryOptions {
        on_retry: Some(Arc::new(|notice| eprintln!("{}", retry_text(&notice)))),
        ..RetryOptions::default()
    };
    let mut events = model.stream(&request, &CancellationToken::new(), &retry).await?;
    let mut out = std::io::stdout();
    while let Some(event) = events.next().await {
        if let Event::TextDelta { text, .. } = event? {
            // A closed pipe (`| head`) is the reader's choice, not an error.
            if out.write_all(text.as_bytes()).and_then(|()| out.flush()).is_err() {
                return Ok(());
            }
        }
    }
    let _ = writeln!(out);
    Ok(())
}
