//! The setup window: it installs, updates, repairs or removes Sondar, and asks before it changes anything. How it looks
//! is in ui.rs; what it really does to the PC is in install.rs.
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use slint::ComponentHandle;

use crate::install::{self, Found};
use crate::ui::Setup;
use crate::window::{self, Frame, Ui, Win};

const CLASS: &str = "SondarSetup";
const WORKING: i32 = 4;
const FAILED: i32 = 5;
const REMOVED: i32 = 7;

/// The program is gone: the last thing this process does is to take its own file away.
static GONE: AtomicBool = AtomicBool::new(false);

/// Runs until the window is closed.
pub fn run(removing: bool) {
    if !window::only_one(CLASS, None) {
        return;
    }
    let Some((page, canvas)) = window::load(Setup::new) else { return };
    start(&page, removing);
    let title = if removing { "Remove Sondar" } else { "Sondar setup" };
    if window::open(Ui::Setup(page), canvas, Frame { class: CLASS, title, size: (520.0, 380.0), smallest: None }).is_none() {
        return;
    }
    window::run();
    if GONE.load(Ordering::Relaxed) {
        install::leave();
    }
}

/// Draws it without showing it: `steps` as window.rs plays them, "step 5", "finish" (waits for the work), and "tell".
pub fn shots(steps: &str, out: &Path) {
    window::PRETEND.set(Some(Default::default()));
    let Some((page, canvas)) = window::load(Setup::new) else { return };
    start(&page, false);
    page.set_folder(r"C:\Users\you\.sondar".into());
    let win = Win::new(Ui::Setup(page.clone_strong()), canvas, None);
    win.ui.t().set_dark(true);
    let _ = std::fs::create_dir_all(out);
    window::play(&win, steps, out, |what, rest| match what {
        "step" => {
            page.set_step(rest.parse().unwrap_or(0));
            page.set_removing(page.get_step() >= 6);
        }
        "found" => page.set_found(rest.into()),
        "problem" => page.set_problem(rest.into()),
        "finish" => while page.get_step() == WORKING && window::pretend(|p| p.opened.is_empty()) == Some(true) {
            thread::sleep(std::time::Duration::from_millis(50));
            window::run_jobs();
        },
        "tell" => println!("{}", serde_json::json!({
            "step": page.get_step(), "found": page.get_found().as_str(), "problem": page.get_problem().as_str(), "with windows": page.get_with_windows(),
            "opened": window::pretend(|p| p.opened.clone()), "closed": window::pretend(|p| p.closed),
        })),
        _ => println!("unknown step: {what} {rest}"),
    });
    if GONE.load(Ordering::Relaxed) {
        install::leave();
    }
}

fn with(f: impl FnOnce(&Setup, &Win)) {
    if let Some(win) = window::win() {
        if let Ui::Setup(page) = &win.ui {
            f(page, &win);
        }
    }
}

fn start(page: &Setup, removing: bool) {
    page.set_logo(window::logo());
    page.set_big_logo(window::logo());
    page.set_version(env!("CARGO_PKG_VERSION").into());
    page.set_folder(crate::util::home().display().to_string().into());
    page.set_removing(removing);
    // only a look: util::key would lock the keys, and if you press Cancel, version 1 could not read them any more
    page.set_needs_key(crate::util::load_json("keys.json")["deepgram"].as_str().unwrap_or("").trim().is_empty());
    let (step, found) = match install::found() {
        _ if removing => (6, String::new()),
        Found::Nothing => (0, String::new()),
        Found::Older(v) => (1, v),
        Found::Same => (2, String::new()),
        Found::Newer(v) => (3, v),
    };
    page.set_step(step);
    page.set_found(found.into());
    if step != 0 {
        page.set_with_windows(install::starts_with_windows()); // as you left it
    }
    page.on_begin(|| with(work));
    page.on_open(|| with(|_, win| {
        install::open_installed();
        win.close();
    }));
    page.on_leave(|| with(|_, win| win.close()));
    page.on_go(|what| window::go(what.into()));
}

/// Installs or removes, away from the window so that it stays alive meanwhile.
fn work(page: &Setup, _: &Win) {
    let (removing, windows, data) = (page.get_removing(), page.get_with_windows(), page.get_my_data());
    page.set_step(WORKING);
    thread::spawn(move || {
        let done = if removing { install::remove(data) } else { install::install(windows) };
        window::later(move || with(|page, win| match done {
            Err(problem) => {
                page.set_problem(problem.into());
                page.set_step(FAILED);
            }
            Ok(()) if removing => {
                GONE.store(true, Ordering::Relaxed);
                page.set_step(REMOVED);
            }
            Ok(()) => {
                install::open_installed();
                win.close_after(1);
            }
        }));
    });
}
