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

    pub fn start(&mut self, context: &mut Context, url: &Url) -> Option<TaskId> {
        if self
            .retry_after
            .is_some_and(|when| std::time::Instant::now() < when)
        {
            return None;
        }
        self.post(context, url, 0, None)
    }

    fn post(
        &mut self,
        context: &mut Context,
        url: &Url,
        index: usize,
        deadline: Option<TaskId>,
    ) -> Option<TaskId> {
        let (endpoint, token, page) = self.renderer.as_ref()?.request(url, index)?;
        let body = kobo_json::ObjectBuilder::new()
            .set("token", token)
            .set("url", page.as_str())
            .build()
            .to_json();
        // Wi-Fi and Tailscale are two routes to one computer. Give the
        // entire navigation one deadline, even when the first route fails.
        let timer = match deadline {
            Some(timer) => timer,
            None => context.spawn(Task::Sleep { seconds: 6 })?,
        };
        let Some(task) = context.spawn(Task::Post {
            url: endpoint.into(),
            body,
            content_type: "application/json".into(),
            max_bytes: chromium::MAX_BYTES,
            headers: Vec::new(),
            credential: None,
        }) else {
            if deadline.is_none() {
                context.cancel(timer);
            }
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
            if let TaskOutcome::Completed(bytes) = outcome {
                context.cancel(attempt.timer);
                // A paired computer can answer without a usable snapshot.
                // Trying the same page over its other address wastes another
                // timeout, and the next page may still need JavaScript.
                if !chromium::usable(bytes) {
                    return Reply::Native;
                }
                if let Some(renderer) = &mut self.renderer {
                    renderer.prefer(attempt.index);
                }
                return Reply::Rendered;
            }
            if let Some(next) = self.post(context, url, attempt.index + 1, Some(attempt.timer)) {
                return Reply::Retry(next);
            }
            context.cancel(attempt.timer);
        } else {
            context.cancel(attempt.task);
            if let Some(renderer) = &mut self.renderer {
                renderer.prefer(attempt.index + 1);
            }
        }
        self.retry_after = Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
        Reply::Native
    }
}
