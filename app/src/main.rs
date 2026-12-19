//! Purser for Linux: starts GPUI, binds the command registry's keys, and opens the window with
//! the shell (see `lib.rs` for the module map and `config.rs` for the development hooks).

use gpui::{
    App, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowDecorations, WindowOptions, px,
    size,
};
use gpui_component::{Root, TitleBar};
use purser_desktop::instance::{self, Instance};
use purser_desktop::{APP_ID, commands, config::Config, shell};

fn main() {
    // Logs go to stderr and to the log file "Copy logs" reads (DESIGN.md §13); never anywhere else.
    let file = purser_release::logs::log_dir()
        .and_then(|dir| purser_release::logs::open_log_file(&dir).ok());
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,purser_desktop=info,gpui_wgpu=info"),
    )
    .target(env_logger::Target::Pipe(Box::new(
        purser_release::logs::Tee {
            first: std::io::stderr(),
            second: file,
        },
    )))
    .init();
    // The desktop opens a `purser://connect` link by starting the app with it (`%u`).
    let link = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let links = match instance::claim(link.as_deref()) {
        Instance::Forwarded => {
            log::info!("handed the link to the running Purser");
            return;
        }
        Instance::First(rx) => rx,
    };
    let mut config = Config::from_env();
    config.link = link;
    config.links = Some(links);
    gpui_platform::application()
        // The whole Lucide catalog: the Accounts list's account icons (issue #12) are not in
        // gpui-kit's default bundle.
        .with_assets(gpui_kit_assets::AllAssets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);
            let bindings = commands::key_bindings(cx);
            cx.bind_keys(bindings);
            let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Ask for the desktop's frame; DESIGN.md §8 covers what happens when it says no.
                window_decorations: Some(WindowDecorations::Server),
                app_id: Some(APP_ID.into()),
                ..TitleBar::window_options()
            };
            cx.open_window(options, move |window, cx| {
                let view = shell::build(config, window, cx);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
