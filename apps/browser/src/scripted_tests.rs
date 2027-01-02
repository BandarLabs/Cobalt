//! Browse with pages that run their own scripts, against a web of a few files.

use super::*;
use kobo_sdk::{AppRunner, Command};
use kobo_web_layout::Look;

/// A reader with Browse open, whose requests are answered from a list.
pub(super) struct Reader {
    pub(super) runner: AppRunner<Browser>,
    files: Vec<(&'static str, Vec<u8>)>,
    pub(super) asked: Vec<String>,
    /// Where Browse keeps things, for tests that open it with one.
    pub(super) store: Option<tests::Store>,
    pub(super) offline: bool,
    /// Its waits of a second or more, which never end by themselves here.
    asleep: std::collections::HashSet<kobo_sdk::TaskId>,
    /// A file that is not sent before [`Reader::send_late`].
    pub(super) late: Option<&'static str>,
    on_their_way: Vec<(kobo_sdk::TaskId, Task)>,
    /// Sites that answer in place of the files, and what they have heard.
    pub(super) sites: Option<jar::tests::Log>,
    /// Its Cobalt is an older one, which knows no exchanges.
    pub(super) refuses_exchanges: bool,
    /// Every request that Browse has handed to Cobalt.
    pub(super) sent: Vec<Task>,
    /// One that nobody ever answers for.
    pub(super) never: Option<&'static str>,
    /// How often a page has let Browse see to its events and wanted to go on
    /// at once.
    pauses: usize,
    /// Leaves a page that wants to go on at once as it is, as if somebody did
    /// something at just that moment.
    pub(super) interrupts: bool,
    /// What was asked of the reader itself, which a test answers.
    pub(super) devices: Vec<kobo_sdk::DeviceRequest>,
    /// What was shown last.
    pub(super) screen: Option<kobo_sdk::Screen>,
    /// The pictures that Cobalt has to draw it with.
    pub(super) pictures: std::collections::HashSet<kobo_ui::PictureHandle>,
    /// How long each thing took that Browse was told, if a test wants to know.
    steps: Option<Vec<(std::time::Duration, String)>>,
}

impl Reader {
    pub(super) fn new(files: &[(&'static str, &str)]) -> Self {
        Self::on(kobo_ui::CLARA_BW_METRICS, files)
    }

    pub(super) fn on(metrics: kobo_ui::DisplayMetrics, files: &[(&'static str, &str)]) -> Self {
        let mut runner = AppRunner::with_metrics(Browser::default(), metrics);
        let started = runner.start().into_iter();
        let devices = started.filter_map(|command| match command {
            Command::Device(request) => Some(request),
            _ => None,
        });
        let devices = devices.collect();
        // As most readers have it: what can be sent with cookies is.
        let kept = scripted::Kept::default();
        kept.cookies().opened(None);
        runner.app_mut().kept = kept;
        Self {
            runner,
            files: files
                .iter()
                .map(|f| (f.0, f.1.as_bytes().to_vec()))
                .collect(),
            asked: Vec::new(),
            store: None,
            offline: false,
            asleep: std::collections::HashSet::new(),
            late: None,
            on_their_way: Vec::new(),
            sites: None,
            refuses_exchanges: false,
            sent: Vec::new(),
            never: None,
            pauses: 0,
            interrupts: false,
            devices,
            screen: None,
            pictures: std::collections::HashSet::new(),
            steps: None,
        }
    }

    /// One that keeps what it has read.
    pub(super) fn with_shelf(files: &[(&'static str, &str)]) -> Self {
        let mut reader = Self::new(&[]);
        reader.store = Some(tests::Store::default());
        reader.runner = AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
        reader.files = files
            .iter()
            .map(|f| (f.0, f.1.as_bytes().to_vec()))
            .collect();
        let started = reader.runner.start();
        reader.serve(started);
        reader
    }

    pub(super) fn open(&mut self, url: &str) {
        self.runner.app_mut().retry = Some(Url::parse(url).unwrap());
        self.act("retry");
    }

    pub(super) fn act(&mut self, action: &str) {
        let commands = self.runner.action(action_id(action));
        self.serve(commands);
    }

    /// Answers everything Browse asks for until it asks for nothing but to be
    /// woken much later.
    pub(super) fn serve(&mut self, commands: Vec<Command>) {
        self.serve_until(commands, |_| false);
    }

    /// The same, but stops as soon as something is so, and says what Browse
    /// was still asking for then.
    pub(super) fn serve_until(
        &mut self,
        commands: Vec<Command>,
        is_so: fn(&Browser) -> bool,
    ) -> Vec<Command> {
        let mut queue: std::collections::VecDeque<Command> = commands.into();
        for _ in 0..2_000 {
            if is_so(self.runner.app()) {
                return queue.into();
            }
            let Some(command) = queue.pop_front() else {
                return Vec::new();
            };
            self.see_to_pictures(&command);
            let (task, work) = match (command, &mut self.store) {
                (Command::Launch(url), _) => {
                    queue.extend(self.runner.open_url(&url));
                    continue;
                }
                (Command::Spawn { task, work }, _) => (task, work),
                // A task keeps its place until its end has been confirmed.
                (Command::Cancel(task), _) => {
                    let was_out = self.on_their_way.len();
                    self.on_their_way.retain(|t| t.0 != task);
                    if self.asleep.remove(&task) || self.on_their_way.len() < was_out {
                        let over = self.runner.task_outcome(task, TaskOutcome::Cancelled);
                        queue.extend(over);
                    }
                    continue;
                }
                (Command::SetScreen(screen), _) => {
                    self.screen = Some(screen);
                    continue;
                }
                (Command::Device(request), _) => {
                    self.devices.push(request);
                    continue;
                }
                (Command::Store(request), Some(store)) => {
                    let answer = store.answer(request);
                    queue.extend(self.runner.store_result(answer));
                    continue;
                }
                _ => continue,
            };
            if matches!(work, Task::Fetch { .. } | Task::Post { .. }) {
                self.sent.push(work.clone());
            }
            let told = self.steps.is_some().then(|| format!("{work:.80?}"));
            let outcome = match work {
                // A test says itself what becomes of a connection.
                Task::Post { ref headers, .. }
                    if headers
                        .iter()
                        .any(|h| h.name == kobo_protocol::sockets::SOCKET_HEADER) =>
                {
                    continue;
                }
                Task::Sleep { seconds: 0 } if !self.interrupts => {
                    self.pauses += 1;
                    TaskOutcome::Completed(Vec::new())
                }
                Task::Sleep { .. } => {
                    self.asleep.insert(task);
                    continue;
                }
                Task::Post { ref headers, .. }
                    if self.refuses_exchanges && headers.iter().any(jar::tests::is_exchange) =>
                {
                    TaskOutcome::Failed(TaskError::Denied)
                }
                Task::Fetch { .. } if self.offline => TaskOutcome::Failed(TaskError::Offline),
                Task::Fetch { ref url, .. } | Task::Post { ref url, .. }
                    if self.never == Some(url.as_str()) =>
                {
                    continue;
                }
                Task::Post { ref headers, .. }
                    if self.offline && headers.iter().any(jar::tests::is_exchange) =>
                {
                    TaskOutcome::Failed(TaskError::Offline)
                }
                Task::Fetch { ref url, .. } | Task::Post { ref url, .. }
                    if self.late == Some(url.as_str()) =>
                {
                    self.on_their_way.push((task, work));
                    continue;
                }
                Task::Fetch { ref url, .. } | Task::Post { ref url, .. } => {
                    self.asked.push(url.clone());
                    if let Some(heard) = &self.sites {
                        jar::tests::cobalt(&work, heard)
                    } else {
                        let file = self.files.iter().find(|f| f.0 == url);
                        jar::tests::answer(&work, file.map(|f| &*f.1))
                    }
                }
                _ => continue,
            };
            let since = std::time::Instant::now();
            queue.extend(self.runner.task_outcome(task, outcome));
            if let (Some(steps), Some(mut told)) = (&mut self.steps, told) {
                told.truncate(120);
                steps.push((since.elapsed(), told));
            }
        }
        panic!("the page never came to rest");
    }

    fn see_to_pictures(&mut self, command: &Command) {
        match command {
            Command::PutPicture { handle, .. } => _ = self.pictures.insert(*handle),
            Command::DropPicture(handle) => _ = self.pictures.remove(handle),
            _ => {}
        }
    }

    /// The late file comes, and then some time goes by.
    pub(super) fn send_late(&mut self) {
        self.come();
        self.wait();
    }
    /// The late file comes.
    fn come(&mut self) {
        let url = self.late.take().expect("a late file");
        let bytes = self.files.iter().find(|f| f.0 == url).expect("a file");
        let bytes = bytes.1.clone();
        for (task, work) in std::mem::take(&mut self.on_their_way) {
            let outcome = jar::tests::answer(&work, Some(&bytes));
            let commands = self.runner.task_outcome(task, outcome);
            self.serve(commands);
        }
    }

    /// The late file never comes: the network lets go of it.
    pub(super) fn lose_late(&mut self) {
        self.late = None;
        for (task, _) in std::mem::take(&mut self.on_their_way) {
            let outcome = TaskOutcome::Failed(TaskError::Unreachable);
            let commands = self.runner.task_outcome(task, outcome);
            self.serve(commands);
        }
    }
    /// The site has this at an address from now on.
    pub(super) fn now_has(&mut self, url: &str, file: &[u8]) {
        let at = self.files.iter_mut().find(|f| f.0 == url).expect("a file");
        at.1 = file.to_vec();
    }

    /// Some time goes by, and the waits Browse has begun end.
    pub(super) fn wait(&mut self) {
        if let Some(page) = &mut self.runner.app_mut().scripted {
            page.let_time_pass();
        }
        for task in std::mem::take(&mut self.asleep) {
            let outcome = TaskOutcome::Completed(Vec::new());
            let commands = self.runner.task_outcome(task, outcome);
            self.serve(commands);
        }
    }

    pub(super) fn text(&self) -> String {
        let loaded = self.runner.app().loaded.as_ref().expect("a page");
        // It is made when somebody wants to have it.
        if let Some(html) = &loaded.newer_text {
            let limits = &kobo_web_document::Limits::DEFAULT;
            return kobo_web_document::parse_document(html, &loaded.url, limits).visible_text();
        }
        loaded.document.visible_text()
    }

    /// What is on the page in front of the reader, a line for each piece.
    fn pieces(&self) -> String {
        let pieces = self.runner.app().current_pieces().iter();
        pieces.map(piece_words).collect::<Vec<_>>().join("\n")
    }

    /// What the page's form buttons and lone fields say.
    fn fields(&self) -> String {
        let mut said = String::new();
        for piece in self.runner.app().current_pieces() {
            let Piece::Form { label, look, .. } = piece else {
                continue;
            };
            said.push_str(label);
            match look {
                Look::Tick(on) => said.push_str(if *on { ": on" } else { ": off" }),
                Look::Entry(value) if !value.is_empty() => {
                    said.push_str(": ");
                    said.push_str(value);
                }
                _ => {}
            }
            said.push('\n');
        }
        said
    }

    fn tap(&mut self, words: &str) {
        let loaded = self.runner.app().loaded.as_ref().expect("a page");
        let index = loaded
            .document
            .links
            .iter()
            .position(|link| link.text.contains(words))
            .unwrap_or_else(|| panic!("nothing to tap says {words}: {}", self.text()));
        let commands = self.runner.action(action_id(&link_action(index)));
        self.serve(commands);
    }
}

const HOME: &str = "https://example.com/";

/// How many files a page has asked for of either host before any of them has
/// come, with what the runtime offers and with cookies or without.
fn open_at_once(offers: kobo_sdk::Offers, cookies: bool) -> (usize, usize) {
    let mut page = String::from("<title>Files</title><p>Many files");
    for n in 0..20 {
        for host in ["", "https://other.example"] {
            page.push_str(&format!("<script async src={host}/{n}.js></script>"));
        }
    }
    let mut runner = AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
    runner = runner.offered(offers);
    runner.start();
    let app = runner.app_mut();
    app.kept = if cookies {
        scripted::Kept::default()
    } else {
        scripted::Kept::of_an_older_cobalt()
    };
    app.kept.cookies().opened(None);
    app.retry = Some(Url::parse(HOME).unwrap());
    let mut queue: std::collections::VecDeque<_> = runner.action(action_id("retry")).into();
    let (mut here, mut there) = (0, 0);
    for _ in 0..500 {
        // In the order they were given: a page that waits wants to go on
        // again and again, and that must not keep the others waiting.
        let Some(command) = queue.pop_front() else {
            break;
        };
        let (task, work) = match command {
            Command::Spawn { task, work } => (task, work),
            // It keeps its place until the runtime says that it is over.
            Command::Cancel(task) => {
                queue.extend(runner.task_outcome(task, TaskOutcome::Cancelled));
                continue;
            }
            _ => continue,
        };
        let outcome = match &work {
            Task::Sleep { seconds: 0 } => TaskOutcome::Completed(Vec::new()),
            Task::Fetch { url, .. } | Task::Post { url, .. } if url == HOME => {
                jar::tests::answer(&work, Some(page.as_bytes()))
            }
            Task::Fetch { url, .. } | Task::Post { url, .. } => {
                assert_eq!(matches!(work, Task::Post { .. }), cookies);
                here += usize::from(url.starts_with(HOME));
                there += usize::from(url.starts_with("https://other.example/"));
                continue;
            }
            _ => continue,
        };
        queue.extend(runner.task_outcome(task, outcome));
    }
    (here, there)
}

#[test]
fn a_page_asks_each_host_for_six_files_at_once_and_an_older_runtime_for_three_in_all() {
    for cookies in [true, false] {
        let (here, there) = open_at_once(kobo_sdk::Offers::HERE, cookies);
        assert_eq!((here, here + there), (6, 11));
        let (here, there) = open_at_once(kobo_sdk::Offers::default(), cookies);
        assert_eq!(here + there, 3);
    }
}

#[test]
fn a_page_as_long_as_the_longest_articles_is_shown() {
    let page = |bytes: usize| {
        let line = format!("<p>{}</p>", "One more line of a long article. ".repeat(12));
        format!(
            "<title>P</title><p id=place>Not yet</p>{}<p>The end\
             <script>document.getElementById('place').textContent = 'It ran'</script>",
            line.repeat(bytes / line.len())
        )
    };
    // An older runtime sends four megabytes at most, and a newer one more. The
    // scripts of a page that fills all of what it may take end early, and what
    // it says stays.
    for (offers, cookies, megabytes, says) in [
        (kobo_sdk::Offers::HERE, true, 3, "It ran"),
        (kobo_sdk::Offers::default(), false, 3, "It ran"),
        (kobo_sdk::Offers::HERE, true, 5, "One more line"),
        (kobo_sdk::Offers::HERE, false, 5, "One more line"),
    ] {
        let page = page(megabytes << 20);
        let mut reader = reader_offered(offers, &[(HOME, &page)]);
        if !cookies {
            reader.runner.app_mut().kept = scripted::Kept::of_an_older_cobalt();
        }
        reader.open(HOME);
        let text = reader.text();
        assert!(text.contains(says), "{megabytes} MB: {text:.200}");
    }
}

#[test]
fn a_script_past_the_ordinary_length_is_asked_for_again_where_more_can_be_sent() {
    let script = format!(
        "document.getElementById('place').textContent = 'It ran';/*{}*/",
        "x".repeat(5 << 20)
    );
    let program = "https://example.com/program.js";
    let page = "<title>P</title><p id=place>Not yet</p><script src=/program.js></script>";
    for (offers, cookies, says, times) in [
        (kobo_sdk::Offers::HERE, true, "It ran", 2),
        (kobo_sdk::Offers::HERE, false, "It ran", 2),
        (kobo_sdk::Offers::default(), true, "Not yet", 1),
    ] {
        let mut reader = reader_offered(offers, &[(HOME, page), (program, &script)]);
        if !cookies {
            reader.runner.app_mut().kept = scripted::Kept::of_an_older_cobalt();
        }
        reader.open(HOME);
        assert!(reader.text().contains(says), "{}", reader.text());
        let asked = reader.asked.iter().filter(|url| *url == program);
        assert_eq!(asked.count(), times);
        // Only a runtime that knows it is told that all of it is wanted.
        let whole = |header: &Header| header.name == kobo_sdk::LARGE_ANSWER_HEADER;
        let mut to_it = reader.sent.iter().filter_map(|work| match work {
            Task::Fetch { url, headers, .. } | Task::Post { url, headers, .. } => {
                (url == program).then(|| headers.iter().any(whole))
            }
            _ => None,
        });
        assert!(to_it.all(|is_told| is_told == (offers == kobo_sdk::Offers::HERE)));
    }
}

/// A reader with a runtime that offers this much. The one that offers nothing
/// more knows no exchanges either.
pub(super) fn reader_offered(offers: kobo_sdk::Offers, files: &[(&'static str, &str)]) -> Reader {
    let mut reader = Reader::new(files);
    reader.refuses_exchanges = offers == kobo_sdk::Offers::default();
    reader.runner = AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
    reader.runner = reader.runner.offered(offers);
    reader.runner.start();
    let kept = scripted::Kept::default();
    kept.cookies().opened(None);
    reader.runner.app_mut().kept = kept;
    reader
}

/// An address with so many letters after the name of its host.
fn long_address(letters: usize) -> &'static str {
    Box::leak(format!("{HOME}{}", "a".repeat(letters)).into_boxed_str())
}

#[test]
fn a_script_with_a_long_address_runs_where_the_runtime_takes_one() {
    for letters in [3_000, 9_000] {
        let program = long_address(letters);
        let page = format!(
            "<title>P</title><p id=place>Not yet</p><script src={program}></script>
            <script>document.title = 'After'</script><p>The end</p>"
        );
        let script = "document.getElementById('place').textContent = 'It ran'";
        for (offers, says, times) in [
            (kobo_sdk::Offers::HERE, "It ran", 1),
            (kobo_sdk::Offers::default(), "Not yet", 0),
        ] {
            // It panics when the page never comes to rest.
            let mut reader = reader_offered(offers, &[(HOME, &page), (program, script)]);
            reader.open(HOME);
            assert!(reader.text().contains(says), "{}", reader.text());
            assert!(reader.text().contains("The end"));
            let asked = reader.asked.iter().filter(|url| *url == program);
            assert_eq!(asked.count(), times);
        }
    }
}

#[test]
fn a_page_with_an_address_that_the_runtime_does_not_take_is_not_waited_for() {
    let long = long_address(3_000);
    let files = [(long, "<title>P</title><p>Here it is")];
    let mut reader = reader_offered(kobo_sdk::Offers::HERE, &files);
    reader.open(long);
    assert!(reader.text().contains("Here it is"));
    let mut reader = reader_offered(kobo_sdk::Offers::default(), &files);
    reader.open(long);
    assert!(reader.asked.is_empty());
    let app = reader.runner.app();
    assert!(app.next.is_none() && matches!(app.view, View::Failed(_, Failure::Unreachable)));
}

#[test]
fn a_page_that_is_nothing_without_its_scripts_is_shown_as_they_made_it() {
    let mut reader = Reader::new(&[
        (
            HOME,
            "<title>App</title><div id=root></div><script src=/app.js></script>",
        ),
        (
            "https://example.com/app.js",
            "const root = document.getElementById('root');
             const title = document.createElement('h1');
             title.textContent = 'Made by a script';
             root.append(title);",
        ),
    ]);
    reader.open(HOME);
    assert!(
        reader.text().contains("Made by a script"),
        "{}",
        reader.text()
    );
    assert_eq!(reader.runner.app().view, View::Page);
}

#[test]
fn a_tap_on_a_button_reaches_the_script_and_the_page_shows_what_it_did() {
    let mut reader = Reader::new(&[(
        HOME,
        "<p id=count>Tapped 0 times</p><button id=more>Add one</button>
         <script>
           let n = 0;
           document.getElementById('more').addEventListener('click', () => {
             n += 1;
             setTimeout(() => {
               document.getElementById('count').textContent = `Tapped ${n} times`;
             }, 50);
           });
         </script>",
    )]);
    reader.open(HOME);
    assert!(reader.text().contains("Tapped 0 times"));
    reader.tap("Add one");
    assert!(
        reader.text().contains("Tapped 1 times"),
        "{}",
        reader.text()
    );
    reader.tap("Add one");
    assert!(
        reader.text().contains("Tapped 2 times"),
        "{}",
        reader.text()
    );
}

#[test]
fn a_script_can_keep_a_link_to_itself_and_leave_the_others_to_browse() {
    let mut reader = Reader::new(&[
        (
            HOME,
            "<p id=place>Home</p><a href=/one>One</a> <a href=/two>Two</a>
             <script>
               document.addEventListener('click', (event) => {
                 const link = event.target.closest('a');
                 if (link.getAttribute('href') === '/one') {
                   event.preventDefault();
                   document.getElementById('place').textContent = 'Shown without leaving';
                 }
               });
             </script>",
        ),
        (
            "https://example.com/two",
            "<title>Two</title><p>The second page",
        ),
    ]);
    reader.open(HOME);
    reader.tap("One");
    assert!(
        reader.text().contains("Shown without leaving"),
        "{}",
        reader.text()
    );
    assert_eq!(reader.asked, [HOME]);
    reader.tap("Two");
    assert!(reader.text().contains("The second page"));
}

#[test]
fn a_page_cannot_reach_machines_on_the_readers_own_network() {
    let mut reader = Reader::new(&[(
        HOME,
        "<p>Long enough</p><script src='https://192.168.1.1/a.js'></script>
         <script src='https://printer.local/b.js'></script>",
    )]);
    reader.open(HOME);
    assert_eq!(reader.asked, [HOME]);
}

#[test]
fn a_page_whose_timers_never_end_is_still_shown() {
    let mut reader = Reader::new(&[(
        HOME,
        "<p id=a></p><script>
           let n = 0;
           const tick = () => { n += 1; document.getElementById('a').textContent = 'Tick ' + n; setTimeout(tick, 100); };
           tick();
         </script>",
    )]);
    reader.open(HOME);
    assert!(reader.text().contains("Tick"), "{}", reader.text());
}

/// Works without a pause, a hundredth of a second at a time, as long as
/// `more(n)` says so.
const BUSY: &str = "<script>
    const line = new MessageChannel();
    let n = 0;
    line.port1.onmessage = () => {
      const from = performance.now();
      while (performance.now() - from < 10);
      n += 1;
      if (more(n)) line.port2.postMessage(0);
    };
    line.port2.postMessage(0);
    </script>";

/// A page that keeps the processor to itself is let rest after a fifth of a
/// second here.
fn soon_calm() {
    scripted::tests::CALM_AFTER.set(Some(std::time::Duration::from_millis(200)));
}
fn dozes(reader: &Reader) -> bool {
    let page = reader.runner.app().scripted.as_ref();
    page.expect("a page with scripts").dozes()
}

#[test]
fn a_page_that_works_on_with_nothing_to_show_for_it_is_let_rest() {
    soon_calm();
    let mut reader = Reader::new(&[(
        HOME,
        &format!(
            "<p>All there is to read</p><button id=how>How far</button><p id=far></p>
             <script>
               const more = () => true;
               how.addEventListener('click', () => {{ far.textContent = `heard at ${{n}}` }});
             </script>{BUSY}"
        ),
    )]);
    // It would never end otherwise.
    reader.open(HOME);
    assert!(dozes(&reader));
    assert!(reader.text().contains("All there is to read"));
    // It gets a moment now and then.
    reader.wait();
    assert!(dozes(&reader));
    // Whoever taps something is answered at once.
    reader.tap("How far");
    assert!(reader.text().contains("heard at"), "{}", reader.text());
    assert!(dozes(&reader));
}

#[test]
fn a_page_that_still_puts_itself_together_is_not_let_rest() {
    soon_calm();
    let mut reader = Reader::new(&[(
        HOME,
        &format!(
            "<p id=a></p><p id=b></p><script>
               const more = (n) => {{
                 if (n % 10 === 0) a.textContent = `part ${{n / 10}}`;
                 return n < 80;
               }};
             </script>{BUSY}"
        ),
    )]);
    reader.open(HOME);
    assert!(!dozes(&reader));
    assert!(reader.text().contains("part 8"), "{}", reader.text());
}

#[test]
fn an_answer_wakes_a_page_that_rests() {
    soon_calm();
    let mut reader = Reader::new(&[
        (
            HOME,
            &format!(
                "<p>All there is to read</p><button id=get>Get more</button><p id=a></p>
                 <script>
                   const more = () => true;
                   get.addEventListener('click', async () => {{
                     const said = await (await fetch('/more')).text();
                     a.textContent = said;
                   }});
                 </script>{BUSY}"
            ),
        ),
        ("https://example.com/more", "what came later"),
    ]);
    reader.open(HOME);
    assert!(dozes(&reader));
    reader.tap("Get more");
    assert!(
        reader.text().contains("what came later"),
        "{}",
        reader.text()
    );
}

/// A page that nobody touches keeps its clock for a tenth of a second here.
fn soon_asleep() {
    scripted::tests::AWAKE_FOR.set(Some(std::time::Duration::from_millis(100)));
}
/// Several times as long as that goes by, a little at a time, with Browse
/// woken whenever it has asked to be.
fn leave_alone(reader: &mut Reader) {
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        reader.wait();
    }
}

#[test]
fn a_page_that_shows_something_new_by_itself_goes_on_when_nobody_touches_it() {
    // A test of half an hour that says how far it is, a countdown, a match
    // that is followed: the reader watches and has no reason to tap. Left
    // alone for a minute such a page stood still for good, at whatever step
    // it had come to, and the number it was run for never came.
    soon_asleep();
    let mut reader = Reader::new(&[(
        HOME,
        "<p id=a>Step 0</p><script>
           let n = 0;
           setInterval(() => { n += 1; a.textContent = `Step ${n}`; }, 10);
         </script>",
    )]);
    let step = |reader: &Reader| -> u32 {
        let text = reader.text();
        let digits = text.split("Step ").nth(1).unwrap_or_default();
        let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
        digits
            .parse()
            .unwrap_or_else(|_| panic!("no step in {text}"))
    };
    reader.open(HOME);
    leave_alone(&mut reader);
    let then = step(&reader);
    assert!(!reader.asleep.is_empty(), "it has asked to be woken again");
    leave_alone(&mut reader);
    assert!(step(&reader) > then, "step {then} then and now");
}

#[test]
fn a_page_that_an_answer_wakes_to_show_something_new_has_its_clock_again() {
    // Its minute is over and nothing moves. Then what it waited for comes, it
    // shows that, and begins to count. Whether it is awake was asked before
    // what it shows was looked at, so it was shown once and stood still.
    soon_asleep();
    // A page that follows something keeps a request open for as long as it
    // takes. It is shown as it is when no answer has come for a while.
    scripted::tests::PATIENT_FOR.set(Some(std::time::Duration::from_millis(50)));
    let mut reader = Reader::new(&[
        (
            HOME,
            "<p id=a>Waiting</p><script>
               fetch('/late').then(r => r.text()).then(said => {
                 let n = 0;
                 a.textContent = said;
                 setInterval(() => { n += 1; a.textContent = `Step ${n}`; }, 10);
               });
             </script>",
        ),
        ("https://example.com/late", "Here"),
    ]);
    reader.late = Some("https://example.com/late");
    reader.open(HOME);
    leave_alone(&mut reader);
    assert!(reader.text().contains("Waiting"), "{}", reader.text());
    assert!(
        reader.asleep.is_empty(),
        "nothing moves, so it is not woken"
    );
    reader.send_late();
    leave_alone(&mut reader);
    assert!(reader.text().contains("Step "), "{}", reader.text());
    assert!(!reader.asleep.is_empty(), "it has asked to be woken again");
}

#[test]
fn a_page_that_is_busy_with_nothing_to_be_seen_still_loses_its_clock_when_left_alone() {
    // Most of what a page does by itself is of this kind: it counts how long
    // it has been open and notes it somewhere nobody looks. That it changes
    // is no reason to keep the reader's processor going.
    soon_asleep();
    let mut reader = Reader::new(&[(
        HOME,
        "<p>All there is to read</p><button id=how>How far</button><p id=far></p><script>
           let n = 0;
           setInterval(() => { n += 1; document.body.dataset.seconds = n; }, 10);
           how.addEventListener('click', () => { far.textContent = `heard at ${n}` });
         </script>",
    )]);
    reader.open(HOME);
    leave_alone(&mut reader);
    assert!(reader.asleep.is_empty(), "it is not woken again");
    // Whoever comes back and taps something is still answered.
    reader.tap("How far");
    assert!(reader.text().contains("heard at"), "{}", reader.text());
}

#[test]
fn a_page_without_scripts_starts_no_engine() {
    let mut reader = Reader::new(&[(HOME, "<p>Only words</p>")]);
    reader.open(HOME);
    assert!(reader.runner.app().scripted.is_none());
}

#[test]
fn a_script_that_goes_elsewhere_takes_browse_with_it() {
    let mut reader = Reader::new(&[
        (
            HOME,
            "<p>Long enough</p><script>location.href = '/next'</script>",
        ),
        (
            "https://example.com/next",
            "<title>Next</title><p>The next page",
        ),
    ]);
    reader.open(HOME);
    assert!(reader.text().contains("The next page"), "{}", reader.text());
}

#[test]
fn what_is_typed_in_a_field_outside_any_form_reaches_the_script_with_return() {
    let mut reader = Reader::new(&[(
        HOME,
        "<h1>List</h1><input id=new placeholder='What is next?'><ul id=list></ul>
         <script>
           document.getElementById('new').addEventListener('keydown', (event) => {
             if (event.key !== 'Enter') return;
             const item = document.createElement('li');
             item.textContent = event.target.value;
             document.getElementById('list').append(item);
             event.target.value = '';
           });
         </script>",
    )]);
    reader.open(HOME);
    assert_eq!(reader.fields(), "What is next?\n");
    reader.act("form-0");
    reader.runner.app_mut().form_entry.insert("tea");
    reader.act("kb.enter");
    assert!(reader.text().contains("tea"), "{}", reader.text());
    assert!(
        !reader.text().contains("What is next?: tea"),
        "{}",
        reader.text()
    );
}

/// A page with a file on its way that says something when it has come.
fn with_a_late_file() -> Reader {
    const LATE: &str = "https://example.com/late.js";
    let mut reader = Reader::new(&[
        (
            HOME,
            "<h1>List</h1><p id=out>Not yet.</p><script async src=/late.js></script>",
        ),
        (
            LATE,
            "document.getElementById('out').textContent = 'It has come.'",
        ),
    ]);
    reader.late = Some(LATE);
    reader.open(HOME);
    assert!(reader.text().contains("Not yet."), "{}", reader.text());
    reader
}

#[test]
fn a_page_does_nothing_while_its_reader_types_and_goes_on_when_the_keyboard_goes() {
    let mut reader = with_a_late_file();
    let says = |reader: &mut Reader| {
        let page = reader.runner.app_mut().scripted.as_mut();
        page.expect("a page that runs").written()
    };
    reader.act("edit-address");
    assert!(reader.runner.app().address.selection().is_some());
    let first = std::time::Instant::now();
    reader.act("kb.r0c0");
    reader.come();
    reader.act("kb.r0c1");
    if first.elapsed() < std::time::Duration::from_secs(1) {
        assert!(says(&mut reader).contains("Not yet."));
    }
    assert_eq!(reader.runner.app().address.text(), "qw");
    reader.act("back");
    assert!(!reader.runner.app().address.is_open());
    assert!(says(&mut reader).contains("It has come."));
}

#[test]
fn a_page_goes_on_behind_a_keyboard_that_nobody_uses() {
    let mut reader = with_a_late_file();
    reader.act("edit-address");
    reader.act("kb.r0c0");
    reader.come();
    // Longer than anybody takes from one letter to the next.
    reader.wait();
    let page = reader.runner.app_mut().scripted.as_mut();
    let page = page.expect("a page that runs");
    assert!(page.written().contains("It has come."));
    assert!(reader.runner.app().address.is_open());
}

#[test]
fn a_checkbox_outside_any_form_flips_on_the_page() {
    let mut reader = Reader::new(&[(
        HOME,
        "<h1>List</h1><label><input id=all type=checkbox> Show all</label><p id=out>Some</p>
         <script>
           document.getElementById('all').addEventListener('change', (event) => {
             document.getElementById('out').textContent = event.target.checked ? 'Every one' : 'Some';
           });
         </script>",
    )]);
    reader.open(HOME);
    assert_eq!(reader.fields(), "Show all: off\n");
    reader.act("form-0");
    assert_eq!(reader.fields(), "Show all: on\n");
    assert!(reader.text().contains("Every one"), "{}", reader.text());
}

#[test]
fn a_form_is_sent_by_the_page_with_the_names_it_gave_its_fields() {
    let mut reader = Reader::new(&[
        (
            HOME,
            "<form action=/find><input name=q value=ink><button name=go value=1>Find</button></form>
             <script>window.ran = true</script>",
        ),
        ("https://example.com/find?q=ink&go=1", "<p>Found it</p>"),
    ]);
    reader.open(HOME);
    reader.act("form-0");
    reader.act("submit-form");
    assert_eq!(
        reader.asked.last().unwrap(),
        "https://example.com/find?q=ink&go=1"
    );
    assert!(reader.text().contains("Found it"), "{}", reader.text());
}

#[test]
fn a_script_can_answer_a_form_without_leaving_the_page() {
    let mut reader = Reader::new(&[(
        HOME,
        "<form><label>Name <input name=name></label><button>Greet</button></form><p id=out>
         <script>
           document.querySelector('form').addEventListener('submit', (event) => {
             event.preventDefault();
             const name = new FormData(event.target).get('name');
             document.getElementById('out').textContent = `Hello, ${name}`;
           });
         </script>",
    )]);
    reader.open(HOME);
    reader.act("form-0");
    reader.act("field-0");
    reader.runner.app_mut().form_entry.insert("Ada");
    reader.act("kb.enter");
    reader.act("submit-form");
    assert!(reader.text().contains("Hello, Ada"), "{}", reader.text());
    assert_eq!(reader.asked, [HOME]);
}

#[test]
fn back_first_undoes_the_steps_a_page_made_itself() {
    let mut reader = Reader::new(&[
        (HOME, "<p><a href=/app>App</a></p>"),
        (
            "https://example.com/app",
            "<h1 id=at>List</h1><button onclick='go(\"/app/one\")'>One</button>
             <script>
               const draw = () => {
                 document.getElementById('at').textContent = location.pathname;
               };
               const go = (path) => { history.pushState(null, '', path); draw(); };
               addEventListener('popstate', draw);
             </script>",
        ),
    ]);
    reader.open(HOME);
    reader.tap("App");
    reader.tap("One");
    assert!(reader.text().contains("/app/one"), "{}", reader.text());
    let loaded = reader.runner.app().loaded.as_ref().unwrap();
    assert_eq!(loaded.url.to_string(), "https://example.com/app/one");
    reader.act("back");
    assert!(!reader.text().contains("/app/one"), "{}", reader.text());
    assert!(reader.text().contains("/app"), "{}", reader.text());
    assert_eq!(reader.asked.len(), 2);
    reader.act("back");
    assert!(reader.text().contains("App"), "{}", reader.text());
}

#[test]
fn a_site_finds_what_it_kept_on_its_next_page_and_no_other_site_does() {
    let show = "<p id=out>-</p><script>
        document.getElementById('out').textContent =
          `${localStorage.getItem('size')} ${document.cookie}`;
        localStorage.setItem('size', 'large');
        document.cookie = 'seen=1; path=/';
      </script>";
    let mut reader = Reader::new(&[
        (HOME, show),
        ("https://example.com/two", show),
        ("https://example.org/", show),
    ]);
    reader.open(HOME);
    assert!(reader.text().contains("null"), "{}", reader.text());
    reader.open("https://example.com/two");
    assert!(reader.text().contains("large seen=1"), "{}", reader.text());
    reader.open("https://example.org/");
    assert!(reader.text().contains("null"), "{}", reader.text());
}

#[test]
fn a_reader_who_has_turned_pages_stays_at_the_text_when_a_script_removes_what_is_before_it() {
    let filler = |name: &str| {
        let line = |n| format!("<p>{name} {n} with enough words to be a line of its own.</p>");
        (0..60).map(line).collect::<Vec<_>>().concat()
    };
    let page = format!(
        "<h1>Long</h1><div id=menu>{}</div><div>{}</div><button id=less>Less</button><p>The end</p>
         <script>
           const less = document.getElementById('less');
           less.onclick = () => document.getElementById('menu').remove();
         </script>",
        filler("Menu"),
        filler("Story")
    );
    let mut reader = Reader::new(&[(HOME, &page)]);
    reader.open(HOME);
    while !reader.pieces().contains("Less") {
        reader.act("next-page");
    }
    let before = reader.pieces();
    let first = before.lines().next().unwrap().to_owned();
    reader.tap("Less");
    assert!(!reader.text().contains("Menu 1 "), "{}", reader.text());
    assert_eq!(reader.pieces().lines().next(), Some(first.as_str()));
}

#[test]
fn fields_boxes_and_buttons_of_a_page_look_like_what_they_are() {
    let mut reader = Reader::new(&[(
        HOME,
        "<title>Controls</title><h1>Controls</h1><p><label>Your name <input id=who></label></p>
         <p><input type=checkbox checked> Send me a copy</p>
         <ul><li><input type=checkbox><label>buy milk</label>
         <li><input type=checkbox><span>return books</span></ul>
         <p><label><input type=radio name=r value=1 checked> Morning</label>
         <label><input type=radio name=r value=2> Evening</label></p>
         <p><label>Size <select><option>Small<option selected>Large</select></label></p>
         <p><span id=n>0 saved</span> <button id=save>Save</button> <button>Cancel</button>
         <button>Start over</button> <button>Help</button></p>
         <form action=/f><input type=search name=q aria-label='Search this site'>
         <button>Go</button></form>
         <form action=/g><input name=x aria-label=First><input name=y><button>Send</button></form>
         <p>A sentence with <a href=/z>a link</a> stays as it is.</p>
         <script>let c = 0; document.getElementById('save').onclick = () => {
           document.getElementById('n').textContent = ++c + ' saved'}</script>",
    )]);
    reader.open(HOME);
    let look = |reader: &Reader, words: &str| {
        reader
            .runner
            .app()
            .loaded
            .as_ref()
            .and_then(|loaded| {
                kobo_web_layout::pieces(&loaded.document)
                    .0
                    .into_iter()
                    .find_map(|piece| match piece {
                        Piece::Form { label, look, .. } if label == words => Some(look),
                        _ => None,
                    })
            })
            .unwrap_or_else(|| panic!("no control is called {words}: {}", reader.text()))
    };
    assert_eq!(look(&reader, "Your name"), Look::Entry(String::new()));
    assert_eq!(look(&reader, "Send me a copy"), Look::Tick(true));
    assert_eq!(look(&reader, "buy milk"), Look::Tick(false));
    assert_eq!(look(&reader, "return books"), Look::Tick(false));
    assert_eq!(look(&reader, "Morning"), Look::Tick(true));
    assert_eq!(look(&reader, "Evening"), Look::Tick(false));
    assert_eq!(look(&reader, "Size"), Look::Entry("Large".into()));
    assert_eq!(
        look(&reader, "Search this site"),
        Look::Entry(String::new())
    );
    assert_eq!(look(&reader, "Open form: First"), Look::Button);
    // The words beside a box are its name, and not written a second time.
    assert!(!reader.text().contains("buy milk"), "{}", reader.text());
    let buttons: Vec<Vec<String>> = reader
        .runner
        .app()
        .loaded
        .iter()
        .flat_map(|loaded| kobo_web_layout::pieces(&loaded.document).0)
        .filter_map(|piece| match piece {
            Piece::Buttons(row) => Some(row.into_iter().map(|(_, label)| label).collect()),
            _ => None,
        })
        .collect();
    assert_eq!(buttons, [["Save", "Cancel", "Start over", "Help"]]);
    reader.act("next-page");
    reader.tap("Save");
    assert!(reader.text().contains("1 saved"), "{}", reader.text());
}

#[test]
fn choosing_one_of_several_round_boxes_lets_go_of_the_other() {
    let mut reader = Reader::new(&[(
        HOME,
        "<title>Choose</title><p>When</p><label><input type=radio name=r value=1 checked> Morning</label>
         <label><input type=radio name=r value=2> Evening</label><p id=p></p>
         <script>document.addEventListener('change', (e) => {
           document.getElementById('p').textContent = 'You chose ' + e.target.value})</script>",
    )]);
    reader.open(HOME);
    let ticked = |reader: &Reader| -> Vec<bool> {
        let pieces = reader.runner.app().current_pieces().iter();
        pieces
            .filter_map(|piece| match piece {
                Piece::Form {
                    look: Look::Tick(on),
                    ..
                } => Some(*on),
                _ => None,
            })
            .collect()
    };
    assert_eq!(ticked(&reader), [true, false]);
    reader.act("form-1");
    assert_eq!(ticked(&reader), [false, true]);
    assert!(reader.text().contains("You chose 2"), "{}", reader.text());
}

#[test]
fn a_page_in_an_older_encoding_reads_right_after_its_scripts_have_run() {
    let mut reader = Reader::new(&[(HOME, "")]);
    reader.files[0].1 = b"<meta charset=windows-1252><title>Menu</title><p>Caf\xe9</p><p id=p></p>\
        <script>document.getElementById('p').textContent = 'Cr\xe8me'</script>"
        .to_vec();
    reader.open(HOME);
    for word in ["Caf\u{e9}", "Cr\u{e8}me"] {
        assert!(reader.text().contains(word), "{}", reader.text());
    }
}

#[test]
fn a_tap_ends_a_script_that_never_would_and_the_page_goes_on_without_it() {
    let mut reader = Reader::new(&[(
        HOME,
        "<title>Busy</title><p>What the page says</p><p>One</p><p>Two</p><p>Three</p>
         <p>Four</p><button onclick='document.body.append(`the tap was heard`)'>Go</button>
         <script>setTimeout(() => { for (;;); }, 1)</script>
         <script>setTimeout(() => document.body.append('and what came after'), 5)</script>",
    )]);
    reader.interrupts = true;
    reader.open(HOME);
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let page = reader.runner.app_mut().scripted.as_mut();
        if page.expect("a page with scripts").is_at_it() {
            break;
        }
        reader.wait();
    }
    assert!(reader.text().contains("What the page says"));
    reader.interrupts = false;
    let start = std::time::Instant::now();
    reader.tap("Go");
    // The pause the script was put aside for is over only now.
    reader.wait();
    let took = start.elapsed().as_secs_f32();
    assert!((1.0..15.0).contains(&took), "{took}");
    let text = reader.text();
    assert!(text.contains("the tap was heard"), "{text}");
    assert!(text.contains("and what came after"), "{text}");
}

#[test]
fn a_tap_does_not_wait_for_a_page_that_has_gone_to_sleep_for_a_second() {
    let mut reader = Reader::new(&[(
        HOME,
        "<p id=count>Tapped 0 times</p><button id=more>Add one</button>
         <script>
           let n = 0;
           setInterval(() => {}, 700);
           document.getElementById('more').addEventListener('click', () => {
             n += 1;
             document.getElementById('count').textContent = `Tapped ${n} times`;
           });
         </script>",
    )]);
    reader.open(HOME);
    // Naps of a second are never over in these tests.
    reader.tap("Add one");
    reader.tap("Add one");
    assert!(
        reader.text().contains("Tapped 2 times"),
        "{}",
        reader.text()
    );
}

#[test]
fn a_script_that_takes_long_lets_browse_see_to_its_events_in_between() {
    let mut reader = Reader::new(&[(
        HOME,
        "<p id=said>Still at it</p>
         <script>
           const until = performance.now() + 1500;
           let rounds = 0;
           while (performance.now() < until) rounds++;
           document.getElementById('said').textContent = rounds > 0 ? 'All done' : 'Nothing';
         </script>",
    )]);
    reader.open(HOME);
    assert!(reader.text().contains("All done"), "{}", reader.text());
    // Once for each 120 milliseconds, but a busy computer may take longer to
    // come to a place where the script can be put aside.
    assert!(reader.pauses >= 5, "only {} times", reader.pauses);
}

/// A page whose requests are never answered and which looks at the clock, so
/// that it takes every place there is for a task.
const GREEDY: &str = "<p>Still loading</p><a href=/next>Go on</a>
    <script>
      for (let i = 0; i < 6; i++) fetch('/late');
      setInterval(() => {}, 700);
    </script>";

#[test]
fn a_page_can_be_left_for_another_while_it_still_waits_for_everything() {
    let next = "https://example.com/next";
    let mut reader = Reader::new(&[(HOME, GREEDY), (next, "<p>The next page</p>")]);
    reader.late = Some("https://example.com/late");
    reader.open(HOME);
    assert_eq!(reader.on_their_way.len() + reader.asleep.len(), 4);
    reader.open(next);
    let view = &reader.runner.app().view;
    assert!(matches!(view, View::Page), "{view:?}");
    assert!(reader.text().contains("The next page"), "{}", reader.text());
}

#[test]
fn a_page_that_waits_for_an_answer_that_never_comes_is_shown_again_when_it_changes() {
    // A page of a line or two that waits for something is taken for one that is
    // yet to be filled, and not shown for a while.
    let page = format!(
        "<p id=story>First words</p>{}
         <script>
           fetch('/late');
           const say = (words) => document.getElementById('story').textContent = words;
           setTimeout(() => {{
             say('Second words');
             setTimeout(() => say('Third words'), 1);
           }}, 1);
         </script>",
        "<p>More of the story</p>".repeat(12)
    );
    let mut reader = Reader::new(&[(HOME, &page)]);
    reader.late = Some("https://example.com/late");
    reader.open(HOME);
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        reader.wait();
    }
    assert!(reader.text().contains("Third words"), "{}", reader.text());
}

#[test]
fn a_page_at_rest_hears_that_something_was_refused() {
    let page = "<!doctype html><title>News</title><p id=a>Quiet</p><script>\
        fetch('/late').then(() => fetch('https://192.168.1.1/a'))\
          .catch(() => { a.textContent = 'Heard'; });\
        </script>";
    let late = "https://example.com/late";
    let mut reader = Reader::new(&[(HOME, page), (late, "late")]);
    reader.late = Some(late);
    reader.open(HOME);
    // It is shown and left alone long before the late file is there.
    for _ in 0..4 {
        reader.wait();
    }
    assert!(reader.text().contains("Quiet"), "{}", reader.text());
    reader.send_late();
    reader.wait();
    assert!(reader.text().contains("Heard"), "{}", reader.text());
}

#[test]
fn a_page_goes_without_what_counts_its_readers_and_is_shown_all_the_same() {
    let page = "<!doctype html><title>News</title><h1>News</h1>\
        <div data-ad-slot='top'>Sponsored headline</div>\
        <script src='https://www.googletagmanager.com/gtag/js'></script>\
        <script src='https://cdn.example.org/words.js'></script>\
        <script>fetch('https://other.example/g/collect?x=1')\
        .catch(() => document.body.append('went on'));\
        navigator.sendBeacon('https://stats.example.org/seen', 'x');\
        navigator.sendBeacon('https://api.example.com/seen', 'x');</script>";
    let mut reader = Reader::with_shelf(&[
        ("https://example.com/", page),
        ("https://stats.example.org/seen", "ok"),
        ("https://api.example.com/seen", "ok"),
        (
            "https://www.googletagmanager.com/gtag/js",
            "document.body.append('counted')",
        ),
        (
            "https://cdn.example.org/words.js",
            "document.body.append('words, ')",
        ),
        ("https://other.example/g/collect?x=1", "counted"),
    ]);
    reader.open("https://example.com/");
    let text = reader.text();
    assert!(
        text.contains("words, ") && text.contains("went on"),
        "{text}"
    );
    assert!(!text.contains("counted"), "{text}");
    assert!(!text.contains("Sponsored headline"), "{text}");
    let asked = |part: &str| reader.asked.iter().any(|url| url.contains(part));
    // Its own site may hear that it was read, others may not.
    assert!(asked("words.js") && asked("api.example.com/seen"));
    assert!(
        !asked("googletagmanager") && !asked("collect") && !asked("stats.example.org"),
        "{:?}",
        reader.asked
    );

    // With the switch off the page is asked for again and gets everything.
    reader.act("settings");
    reader.act("block-ads");
    reader.act("return");
    let text = reader.text();
    assert!(text.contains("Sponsored headline"), "{text}");
    assert!(text.contains("counted"), "{text}");
    assert!(reader
        .asked
        .iter()
        .any(|url| url.contains("googletagmanager")));

    // It stays off after a restart.
    let mut again = Reader::with_shelf(&[]);
    again.store = reader.store.take();
    again.runner = AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
    let started = again.runner.start();
    again.serve(started);
    assert!(!again.runner.app().blocks_ads.get());
}

#[test]
fn the_settings_fit_at_every_text_size_and_lead_back_to_where_they_were_opened() {
    let mut reader = Reader::new(&[(HOME, "<!doctype html><p>Only words</p>")]);
    reader.act("settings");
    assert_eq!(reader.runner.app().view, View::Settings);
    for text_scale in [
        kobo_ui::TextScale::Default,
        kobo_ui::TextScale::Large,
        kobo_ui::TextScale::ExtraLarge,
    ] {
        let metrics = DisplayMetrics {
            text_scale,
            ..kobo_ui::CLARA_BW_METRICS
        };
        let screen = reader.runner.app().screen(&metrics).build();
        assert!(kobo_web_layout::fits(&screen, &metrics), "{text_scale:?}");
    }
    reader.act("return");
    assert_eq!(reader.runner.app().view, View::Start);
    reader.open(HOME);
    reader.act("browser-more");
    reader.act("settings");
    let asked = reader.asked.len();
    reader.act("back");
    assert_eq!(reader.runner.app().view, View::Page);
    // Nothing was changed, so nothing is asked for again.
    assert_eq!(reader.asked.len(), asked);
}

#[test]
fn a_page_for_which_there_is_no_memory_loses_its_scripts_and_can_still_be_read() {
    let page = "<body><p>Something to read</p><p id=a></p>
        <script>a.textContent = 'Scripts ran'</script>";
    let mut reader = Reader::new(&[("https://example.com/", page)]);
    reader.open("https://example.com/");
    assert!(reader.text().contains("Scripts ran"), "{}", reader.text());

    room::LEFT.set(Some(50 << 20));
    let mut reader = Reader::new(&[("https://example.com/", page)]);
    reader.open("https://example.com/");
    assert!(reader.text().contains("Scripts ran"), "{}", reader.text());

    room::LEFT.set(Some(10 << 20));
    let mut reader = Reader::new(&[("https://example.com/", page)]);
    reader.open("https://example.com/");
    assert!(
        reader.text().contains("Something to read"),
        "{}",
        reader.text()
    );
    assert!(!reader.text().contains("Scripts ran"));
}

#[test]
fn a_page_that_ends_with_far_more_than_is_on_the_screen_keeps_its_scripts() {
    // What a page keeps beside its scripts is counted by the node, each as if
    // it were laid out. A test of half an hour that ends by putting its
    // figures into charts nobody has opened yet came to 81 MB by that count,
    // though the reader gave it a quarter of that, and it lost its scripts
    // one step before it could say how it went. A sheet hides the charts, as
    // on that page, so that the count cannot know they are not laid out.
    let page = "<style>#charts { display: none }</style>
        <body><p id=a>Working</p><div id=charts></div>
        <script>
          setTimeout(() => {
            charts.innerHTML = '<span>1.5</span>'.repeat(34000);
            a.textContent = `Done with ${charts.children.length}`;
          }, 1);
        </script>";
    let mut reader = Reader::new(&[(HOME, page)]);
    reader.open(HOME);
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        reader.wait();
    }
    assert!(
        reader.text().contains("Done with 34000"),
        "{}",
        reader.text()
    );
}

/// How long Browse does not listen while a page from a file is opened, step by
/// step. For a look at what keeps its reader waiting.
#[test]
#[ignore = "wants a page: FROM=address PAGE=file, and FILES=name=file,name=file"]
fn how_long_the_owner_waits_at_most() {
    let of = |name: &str| std::env::var(name).unwrap_or_default();
    let from: &'static str = of("FROM").leak();
    let read = |path: &str| std::fs::read_to_string(path).expect("a file");
    let mut files = vec![(from, read(&of("PAGE")))];
    for pair in of("FILES").split(',').filter(|p| !p.is_empty()) {
        let (name, path) = pair.split_once('=').expect("name=file");
        files.push((name.to_owned().leak(), read(path)));
    }
    let files: Vec<_> = files.iter().map(|f| (f.0, &*f.1)).collect();
    let mut reader = Reader::with_shelf(&files);
    reader.runner.app_mut().plain = false;
    reader.steps = Some(Vec::new());
    reader.open(from);
    for _ in 0..4 {
        reader.wait();
    }
    for _ in 0..3 {
        reader.act("page-next");
    }
    let mut steps = reader.steps.take().unwrap_or_default();
    let all: std::time::Duration = steps.iter().map(|s| s.0).sum();
    steps.sort_by_key(|s| std::cmp::Reverse(s.0));
    println!("{all:?} in {} steps", steps.len());
    for (took, what) in steps.iter().take(15) {
        println!("{took:?} {what}");
    }
}

#[test]
fn a_page_that_paints_itself_asks_for_each_of_its_files_once() {
    let links = "<a href=/one>One</a> ".repeat(12);
    let page = format!(
        "<!doctype html><link rel=stylesheet href=/s.css><h1>News</h1>{links}
        <img src=/a.png width=40 height=40><img src=/b.png width=40 height=40>"
    );
    let mut reader = Reader::new(&[
        (HOME, &page),
        ("https://example.com/s.css", "h1 { color: red }"),
    ]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    for _ in 0..4 {
        reader.wait();
    }
    assert!(reader.runner.app().on_glass());
    for file in ["s.css", "a.png", "b.png"] {
        let asked = reader.asked.iter().filter(|url| url.ends_with(file));
        assert_eq!(asked.count(), 1, "{file}: {:?}", reader.asked);
    }
}

#[test]
fn geolocation_is_shared_only_from_the_settings_editor() {
    let mut reader = Reader::new(&[(HOME, "<p>Weather</p><script>var city=1</script>")]);
    reader.open(HOME);
    reader.act("settings");
    reader.act("location");
    assert_eq!(
        reader.runner.app().location_site.as_deref(),
        Some("https://example.com")
    );
    reader.runner.app_mut().form_entry.insert("999,1");
    reader.act("kb.enter");
    assert!(reader.runner.app().form_entry.is_open());
    reader.runner.app_mut().form_entry.insert("13, 17");
    reader.act("kb.enter");
    assert!(!reader.runner.app().form_entry.is_open());
    assert!(reader.runner.app().location_site.is_none());
    assert_eq!(reader.runner.app().view, View::Page);
    reader.act("settings");
    reader.act("location");
    reader.act("stop-sharing");
    assert!(reader.runner.app().location_site.is_none());
    assert!(reader.runner.app().form_entry.text().is_empty());
}

#[test]
fn geolocation_estimate_fills_the_editor_and_waits_for_share() {
    let sample =
        r#"{"geo_city":{"location":{"latitude":10.012,"longitude":-12.367,"accuracy_radius":3}}}"#;
    let mut reader = Reader::new(&[
        (HOME, "<script>var ready=1</script>"),
        (estimate::ENDPOINT, sample),
    ]);
    reader.open(HOME);
    reader.act("settings");
    reader.act("location");
    assert!(!reader.asked.iter().any(|url| url == estimate::ENDPOINT));
    reader.act("estimate-location");
    assert_eq!(reader.runner.app().form_entry.text(), "10.0, -12.4, 25000");
    assert_eq!(reader.runner.app().view, View::Settings);
    reader.act("kb.cancel");
    assert!(reader.runner.app().location_site.is_none());
    assert!(reader.runner.app().form_entry.text().is_empty());
}

#[test]
fn geolocation_discards_a_late_ip_estimate_after_cancel() {
    let mut reader = Reader::new(&[(HOME, "<script>var ready=1</script>")]);
    reader.open(HOME);
    reader.act("settings");
    reader.act("location");
    reader.late = Some(estimate::ENDPOINT);
    reader.act("estimate-location");
    let (task, _) = reader.on_their_way.pop().unwrap();
    reader.act("kb.cancel");
    reader.act("location");
    let answer = format!("\0Cobalt-Exchange 200 {}\n\n", estimate::ENDPOINT);
    let _ = reader
        .runner
        .task_outcome(task, TaskOutcome::Completed(answer.into_bytes()));
    assert!(reader.runner.app().form_entry.text().is_empty());
    assert!(reader.runner.app().location_hint.is_none());
}
