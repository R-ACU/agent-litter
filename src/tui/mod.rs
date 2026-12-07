//! The full-screen interface (ratatui + crossterm). `agent-litter` with no
//! arguments opens it. Mouse and keys both work; the terminal is restored
//! on quit, on Ctrl-C and on panic.

pub mod app;
pub mod canvas;
pub mod view;
pub mod words;

#[cfg(test)]
mod snapshots;

use crate::scan::ScanOptions;
use app::App;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use ratatui::crossterm::execute;
use std::io;
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(33);

fn restore() {
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
}

/// Runs the interface until the user quits.
pub fn run(opts: ScanOptions) -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    // ratatui's hook restores the screen; this one also releases the mouse.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        previous(info);
    }));
    if let Err(e) = execute!(io::stdout(), EnableMouseCapture) {
        restore();
        return Err(e);
    }
    let mut app = App::start(opts);
    let result = (|| -> io::Result<()> {
        let mut last = Instant::now();
        loop {
            terminal.draw(|f| {
                let area = f.area();
                view::draw(&mut app, area, f.buffer_mut());
            })?;
            let wait = FRAME.saturating_sub(last.elapsed());
            if event::poll(wait)? {
                match event::read()? {
                    Event::Key(k) => app.key(k),
                    Event::Mouse(m) => app.mouse(m),
                    _ => {}
                }
                // Drain what is already queued so scrolling stays smooth.
                while event::poll(Duration::ZERO)? {
                    match event::read()? {
                        Event::Key(k) => app.key(k),
                        Event::Mouse(m) => app.mouse(m),
                        _ => {}
                    }
                }
            }
            if last.elapsed() >= FRAME {
                app.update();
                last = Instant::now();
            }
            if app.quit {
                // Let a running clean stop at a safe point before leaving.
                if let Some(run) = &app.clean {
                    run.progress.cancel();
                    while app.report.is_none() && app.screen == app::Screen::Cleaning {
                        std::thread::sleep(Duration::from_millis(50));
                        app.update();
                        if app.report.is_some() {
                            break;
                        }
                    }
                }
                return Ok(());
            }
        }
    })();
    restore();
    if let Some(p) = &app.card_path {
        println!("Your card is saved here: {}", p.display());
    }
    if let Some(r) = &app.report {
        println!("agent-litter freed {}.", crate::fmt::bytes(r.freed_bytes));
    }
    result
}
