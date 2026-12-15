//! A helper failure is invisible. Only the reader's own fetch may report a
//! navigation failure, and only one result can enter history.
use kobo_browser_core::chromium::{self, Renderer};
use kobo_sdk::{Context, Task, TaskId, TaskOutcome};
use kobo_web_document::Url;

#[derive(Default)]
pub struct Companion {
    renderer: Option<Renderer>,
    active: Option<Attempt>,
    retry_after: Option<std::time::Instant>,
}

struct Attempt {
    task: TaskId,
    timer: TaskId,
    index: usize,
}

pub enum Reply {
    Ignore,
    Rendered,
    Retry(TaskId),
    Native,
}

impl Companion {
    pub fn configure(&mut self, record: Option<&[u8]>) {
        self.renderer = record.and_then(Renderer::paired);
    }

    pub fn cancel(&mut self, context: &mut Context) {
        if let Some(attempt) = self.active.take() {
            context.cancel(attempt.timer);
        }
    }

    pub fn start(&mut self, context: &mut Context, url: &Url, index: usize) -> Option<TaskId> {
        if self
            .retry_after
            .is_some_and(|when| std::time::Instant::now() < when)
        {
            return None;
        }
        let (endpoint, token, page) = self.renderer.as_ref()?.request(url, index)?;
        let body = kobo_json::ObjectBuilder::new()
            .set("token", token)
            .set("url", page.as_str())
            .build()
            .to_json();
        let timer = context.spawn(Task::Sleep { seconds: 6 })?;
        let Some(task) = context.spawn(Task::Post {
            url: endpoint.into(),
            body,
            content_type: "application/json".into(),
            max_bytes: chromium::MAX_BYTES,
            headers: Vec::new(),
            credential: None,
        }) else {
            context.cancel(timer);
            return None;
        };
        self.active = Some(Attempt { task, timer, index });
        Some(task)
    }

    pub fn reply(
        &mut self,
        context: &mut Context,
        url: &Url,
        id: TaskId,
        outcome: &TaskOutcome,
    ) -> Reply {
        let Some(attempt) = self.active.take_if(|a| id == a.timer || id == a.task) else {
            return Reply::Ignore;
        };
        if id == attempt.task {
            context.cancel(attempt.timer);
            if matches!(outcome, TaskOutcome::Completed(bytes) if chromium::usable(bytes)) {
                if let Some(renderer) = &mut self.renderer {
                    renderer.prefer(attempt.index);
                }
                return Reply::Rendered;
            }
        } else {
            context.cancel(attempt.task);
        }
        if let Some(next) = self.start(context, url, attempt.index + 1) {
            return Reply::Retry(next);
        }
        self.retry_after = Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
        Reply::Native
    }
}
