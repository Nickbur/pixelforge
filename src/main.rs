#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod associations;
mod config;
mod engine;
mod instance;
mod logging;
mod picture;
mod quit;
#[cfg(debug_assertions)]
mod scenario;
#[cfg(all(windows, test))]
mod scratch_registry;
mod settings;
#[cfg(test)]
mod testing;
mod ui;
mod update;
mod window_frame;

use anyhow::Result;
use gpui_kit::*;
use instance::Wish;
use settings::Settings;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ui::{Workbench, menus, theme};
use window_frame::Opening;

/// How often the window looks for a picture handed over by a second launch.
const LOOK: Duration = Duration::from_millis(200);

/// How long `--quit` waits for the running copy.
const QUIT_WAIT: Duration = Duration::from_secs(20);

fn main() -> Result<()> {
    #[cfg(debug_assertions)]
    let stage = scenario::from_args(std::env::args())?;
    #[cfg(debug_assertions)]
    let sandbox = stage.as_ref().map(|stage| stage.folder.clone());
    #[cfg(not(debug_assertions))]
    let sandbox: Option<PathBuf> = None;

    let wish = instance::wish_from_args(std::env::args_os().skip(1));
    #[cfg(windows)]
    match wish {
        Wish::RegisterTypes => return associations::install(&std::env::current_exe()?),
        Wish::RemoveTypes => return associations::remove(),
        _ => {}
    }
    let data_dir = match &sandbox {
        Some(folder) => folder.clone(),
        None => config::data_dir()?,
    };
    // A scenario is a window of its own next to the running app.
    // Held until the process ends: `run` returns only then.
    let _guard = match &sandbox {
        Some(_) => None,
        None => {
            let id = config::single_instance_id(&data_dir);
            let guard = single_instance::SingleInstance::new(&id)?;
            if !guard.is_single() {
                instance::send(&data_dir, &wish)?;
                if wish == Wish::Quit {
                    drop(guard);
                    anyhow::ensure!(
                        instance::wait_for_exit(&id, QUIT_WAIT),
                        "Pixelforge did not quit within {} seconds",
                        QUIT_WAIT.as_secs()
                    );
                }
                return Ok(());
            }
            // Requests left over from a run that ended badly are stale.
            let _ = instance::take(&data_dir);
            engine::history::clear_scratch(&data_dir.join("scratch"));
            Some(guard)
        }
    };
    let Wish::Open(files) = wish else {
        // Nothing runs, so there is nothing to quit.
        return Ok(());
    };
    logging::init(&data_dir);
    let settings_path = config::settings_path(&data_dir);
    let settings = Settings::load(&settings_path);

    let application = gpui_kit::application().with_assets(assets::Assets);
    // macOS hands pictures opened from Finder to the app as an event, on the
    // first launch as well as later ones.
    let dropped: Arc<Mutex<Option<PathBuf>>> = Arc::default();
    application.on_open_urls({
        let dropped = dropped.clone();
        move |urls| {
            if let Some(path) = instance::files_from_urls(&urls).pop() {
                *dropped.lock().expect("no panic holds the lock") = Some(path);
            }
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale("en");
        // There is no tray and nothing to do without a window.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        ui::command::rebind(settings.keys.clone(), cx);
        let mac_menus = cfg!(target_os = "macos");
        menus::install(cx, mac_menus);
        theme::apply(cx, settings.appearance);
        ui::watch_devices();

        let opening = Opening::new(settings.window, size(px(1280.), px(930.)), cx);
        let options = WindowOptions {
            window_bounds: Some(opening.bounds),
            display_id: opening.display,
            window_min_size: Some(size(px(560.), px(420.))),
            titlebar: Some(TitlebarOptions {
                title: Some(config::PRODUCT_NAME.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| Workbench::new(window, cx, settings, settings_path, !mac_menus))
        });
        cx.spawn(async move |cx: &mut AsyncApp| {
            let (window, workbench) = match task.await {
                Ok(opened) => opened,
                Err(e) => {
                    log::error!("cannot open the window: {e}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let gone = Rc::new(Cell::new(false));
            let closed = gone.clone();
            cx.update(|cx| cx.on_window_closed(move |_, _| closed.set(true)).detach());
            let may_quit = {
                let gone = gone.clone();
                let (cx, workbench) = (cx.clone(), workbench.clone());
                move || {
                    let may = window.update(&mut cx.clone(), |_, window, cx| {
                        let may =
                            workbench.update(cx, |workbench, cx| workbench.may_close(window, cx));
                        // The question is in the window, which may be behind
                        // others or in the Dock.
                        if !may {
                            cx.activate(true);
                            window.activate_window();
                        }
                        may
                    });
                    // A window that is gone has nothing to ask. One with a menu
                    // of the system open is out of reach until that closes.
                    may.ok().or(gone.get().then_some(true))
                }
            };
            let _ = window.update(cx, |_, window, _| quit::watch(window, may_quit));
            let show = |path: PathBuf, cx: &mut AsyncApp| {
                window.update(cx, |_, window, cx| {
                    window.activate_window();
                    workbench.update(cx, |workbench, cx| workbench.open(path, window, cx));
                })
            };
            #[cfg(debug_assertions)]
            if let Some(stage) = stage {
                let _ = window.update(cx, |_, window, cx| {
                    workbench.update(cx, |workbench, cx| workbench.begin(stage, window, cx));
                });
            }
            if sandbox.is_none() {
                let _ = window.update(cx, |_, _, cx| {
                    workbench.update(cx, |workbench, cx| {
                        workbench.check_at_start(update::Feed::official(), cx);
                    });
                });
                if let Some(path) = files.into_iter().next() {
                    let _ = show(path, cx);
                }
            }
            // What came while a menu of the system held the window waits for
            // the next look; only a window that is gone ends the looking.
            let mut held_cmd = None;
            let mut held_wish = None;
            loop {
                let quit = quit::take().then_some(ui::command::Cmd::Close);
                if let Some(cmd) = held_cmd.take().or(quit).or_else(ui::media::take) {
                    let ran = window.update(cx, |_, window, cx| {
                        workbench.update(cx, |workbench, cx| workbench.run(cmd, window, cx));
                    });
                    if ran.is_err() {
                        held_cmd = Some(cmd);
                    }
                }
                let event = dropped.lock().expect("no panic holds the lock").take();
                if let Some(path) = event
                    && show(path.clone(), cx).is_err()
                {
                    // A newer one that came meanwhile goes first.
                    let mut dropped = dropped.lock().expect("no panic holds the lock");
                    dropped.get_or_insert(path);
                }
                if let Some(wish) = held_wish.take().or_else(|| instance::take(&data_dir)) {
                    let shown = match wish.clone() {
                        Wish::Open(mut files) if !files.is_empty() => {
                            show(files.swap_remove(0), cx)
                        }
                        // Unsaved changes are asked about, with the window in
                        // front.
                        Wish::Quit => window.update(cx, |_, window, cx| {
                            window.activate_window();
                            workbench.update(cx, |workbench, cx| {
                                workbench.run(ui::command::Cmd::Close, window, cx);
                            });
                        }),
                        _ => window.update(cx, |_, window, _| window.activate_window()),
                    };
                    if shown.is_err() {
                        held_wish = Some(wish);
                    }
                }
                if gone.get() {
                    return;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    });
    Ok(())
}
