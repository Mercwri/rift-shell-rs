use std::collections::VecDeque;
use std::io::stdout;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use crossterm::execute;
use ratatui::DefaultTerminal;

use rift_shell::store::{self, SharedStore, Store};
use rift_shell::ui::{App, Cmd, Key, Msg};

/// How long quitting waits for in-flight background work (e.g. a deck save).
const QUIT_GRACE: Duration = Duration::from_secs(2);

fn main() {
    let store = match Store::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("failed to initialize store: {e:#}");
            std::process::exit(1);
        }
    };
    let image_dir = store::data_dir().ok().map(|d| d.join("images"));
    let mut app = App::new(SharedStore::new(store), image_dir);

    let mut terminal = ratatui::init();
    let _ = execute!(stdout(), EnableBracketedPaste);
    let result = run(&mut terminal, &mut app);
    let _ = execute!(stdout(), DisableBracketedPaste);
    ratatui::restore();

    if let Err(e) = result {
        eprintln!("application error: {e:#}");
        std::process::exit(1);
    }
}

#[allow(clippy::large_enum_variant)] // short-lived; moved once per event
enum LoopEvent {
    Terminal(Event),
    Msg(Msg),
    InputError(std::io::Error),
}

/// Executes commands: immediate messages are queued for processing right
/// after the current update; tasks run on background threads.
struct Runtime {
    tx: Sender<LoopEvent>,
    queue: VecDeque<Msg>,
    tasks: Vec<JoinHandle<()>>,
    quit: bool,
}

impl Runtime {
    fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::None => {}
            Cmd::Msg(msg) => self.queue.push_back(msg),
            Cmd::Task(task) => {
                let tx = self.tx.clone();
                self.tasks.retain(|t| !t.is_finished());
                self.tasks.push(thread::spawn(move || {
                    if let Some(msg) = task() {
                        let _ = tx.send(LoopEvent::Msg(msg));
                    }
                }));
            }
            Cmd::Batch(cmds) => cmds.into_iter().for_each(|c| self.run(c)),
            Cmd::Quit => self.quit = true,
        }
    }

    /// Processes queued messages (and any messages they produce).
    fn drain(&mut self, app: &mut App) {
        while let Some(msg) = self.queue.pop_front() {
            let cmd = app.update(msg);
            self.run(cmd);
        }
    }

    /// Gives in-flight tasks a moment to finish so a just-made change is
    /// saved before the process exits.
    fn wait_for_tasks(&mut self) {
        let deadline = Instant::now() + QUIT_GRACE;
        while self.tasks.iter().any(|t| !t.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    let (tx, rx) = mpsc::channel();

    let input_tx = tx.clone();
    thread::spawn(move || {
        loop {
            match event::read() {
                Ok(ev) => {
                    if input_tx.send(LoopEvent::Terminal(ev)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = input_tx.send(LoopEvent::InputError(e));
                    break;
                }
            }
        }
    });

    let mut rt = Runtime {
        tx,
        queue: VecDeque::new(),
        tasks: Vec::new(),
        quit: false,
    };

    let size = terminal.size()?;
    app.resize(size.width, size.height);
    let init = app.init();
    rt.run(init);
    rt.drain(app);

    while !rt.quit {
        terminal.draw(|frame| app.render(frame))?;

        let cmd = match rx.recv()? {
            LoopEvent::Terminal(Event::Key(k)) if k.kind != KeyEventKind::Release => {
                app.handle_key(&Key::from_event(&k))
            }
            LoopEvent::Terminal(Event::Paste(text)) => app.handle_key(&Key::paste(text)),
            LoopEvent::Terminal(Event::Resize(w, h)) => {
                app.resize(w, h);
                Cmd::None
            }
            LoopEvent::Terminal(_) => Cmd::None,
            LoopEvent::Msg(msg) => app.update(msg),
            LoopEvent::InputError(e) => return Err(e.into()),
        };
        rt.run(cmd);
        rt.drain(app);
    }

    rt.wait_for_tasks();
    Ok(())
}
