// Release builds are a GUI app, no console window. Debug builds keep
// the console for decoder and panic output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod app;
mod components;
mod config;
#[cfg(feature = "video")]
mod gpu_keepalive;
mod i18n;
mod ipc;
mod media;
mod nav;
#[cfg(any(feature = "favorites", feature = "folder-panel"))]
mod paths;
mod platform;
mod ui;
#[cfg(feature = "update-check")]
mod update_check;
#[cfg(feature = "video")]
mod video;
#[cfg(not(feature = "video"))]
#[path = "video_stub.rs"]
mod video;

use std::path::PathBuf;

/// Set when relaunching after the remembered backend failed, to a handle on the
/// process being replaced.
#[cfg(target_os = "windows")]
const ALL_BACKENDS_ENV: &str = "SCRYGLASS_ALL_BACKENDS";

fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    let explorer_source = platform::explorer_sort::foreground_window();

    // A file passed by the OS (file association, "Open with", or the shell).
    let initial_path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .map(ipc::launch_path);

    // Off Windows there is no driver probe, so the present mode is applied
    // up front, before any thread exists, keeping the env write sound.
    #[cfg(not(target_os = "windows"))]
    apply_present_mode(|mode| mode);

    #[cfg(target_os = "windows")]
    let all_backends = wait_for_replaced_process();

    // If another instance is running, hand it the path and exit. It opens the
    // file as a new window.
    if let ipc::Role::Forwarded = ipc::establish(initial_path.as_deref()) {
        return Ok(());
    }

    // On Windows the mode may need a GPU driver probe, so it runs only in
    // the process that will own windows. A forwarding launch stays snappy.
    #[cfg(target_os = "windows")]
    let mut one_backend = false;
    // iced fails to start on a mode the driver lacks.
    #[cfg(target_os = "windows")]
    apply_present_mode(|mode| {
        if !mode.needs_probe() {
            return mode;
        }
        let probe = platform::graphics_probe();
        one_backend = !all_backends && probe.as_ref().is_some_and(use_backend);
        mode.resolve(probe.as_ref().map(|probe| probe.modes.as_slice()))
    });

    let boot = move || {
        // Boot runs once winit owns the application and before its event loop
        // starts, the only gap iced leaves to hook the launch.
        #[cfg(target_os = "macos")]
        platform::macos_open::install();
        app::boot(
            initial_path.clone(),
            #[cfg(windows)]
            explorer_source,
        )
    };

    // A daemon owns its windows: boot opens the first, and the app keeps
    // running until the last one closes (see update's Closed handler).
    let result = iced::daemon(boot, app::update, app::view)
        .title(app::title)
        .theme(app::theme)
        .subscription(app::subscription)
        // .settings() replaces the whole struct, so it must precede .font()
        // (fonts accumulate inside settings). vsync picks the synced auto mode
        // when `[advanced.startup]` present_mode is "auto". Any other value
        // has already been handed to iced by apply_present_mode, which
        // overrides this flag.
        .settings(iced::Settings {
            vsync: true,
            ..Default::default()
        })
        .font(iced_fonts::BOOTSTRAP_FONT_BYTES)
        .run();

    #[cfg(target_os = "windows")]
    if one_backend && matches!(result, Err(iced::Error::GraphicsCreationFailed(_))) {
        platform::forget_graphics_probe();
        let this = platform::relaunch::own_process()?;
        all_backends_command(
            &std::env::current_exe()?,
            std::env::args_os().skip(1),
            &platform::relaunch::to_value(&this),
        )
        .spawn()?;
        platform::relaunch::exit_now();
    }
    Ok(result?)
}

/// Load only the probed backend, unless the environment already picks one.
/// Returns whether it did.
#[cfg(target_os = "windows")]
fn use_backend(probe: &platform::GraphicsProbe) -> bool {
    if ["WGPU_BACKEND", "ICED_BACKEND"]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
    {
        return false;
    }
    // SAFETY: Windows synchronizes environment access.
    unsafe {
        std::env::set_var("WGPU_BACKEND", &probe.backend);
        // Fail instead of falling back to software, which can't draw images.
        std::env::set_var("ICED_BACKEND", "wgpu");
    }
    true
}

/// Whether this process replaces one whose backend failed. If so, returns once
/// that one has exited, since it would otherwise still answer as the primary.
#[cfg(target_os = "windows")]
fn wait_for_replaced_process() -> bool {
    let Some(replaced) = std::env::var_os(ALL_BACKENDS_ENV) else {
        return false;
    };
    // The handle means nothing to processes started from here.
    // SAFETY: Windows synchronizes environment access.
    unsafe { std::env::remove_var(ALL_BACKENDS_ENV) };
    platform::relaunch::wait_for_exit(&replaced.to_string_lossy());
    true
}

/// The same launch with every backend, replacing the process behind `replaced`.
#[cfg(target_os = "windows")]
fn all_backends_command(
    exe: &std::path::Path,
    args: impl Iterator<Item = std::ffi::OsString>,
    replaced: &str,
) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    command
        .args(args)
        .env(ALL_BACKENDS_ENV, replaced)
        .env_remove("WGPU_BACKEND")
        .env_remove("ICED_BACKEND")
        .env_remove("ICED_PRESENT_MODE");
    command
}

/// Hand iced the configured `[advanced.startup]` present mode through
/// `ICED_PRESENT_MODE`, the only channel iced exposes for the explicit wgpu
/// modes. A value already set in the environment wins, unvalidated, exactly
/// as iced would read it. The config is re-read with error reporting in
/// `boot`. This early read only feeds the env var.
fn apply_present_mode(resolve: impl FnOnce(config::PresentMode) -> config::PresentMode) {
    if std::env::var_os("ICED_PRESENT_MODE").is_some() {
        return;
    }
    let mode = config::AppConfig::load_reporting()
        .0
        .advanced
        .startup
        .present_mode;
    let Some(value) = resolve(mode).env_value() else {
        return;
    };
    // SAFETY: on Windows environment access goes through OS calls that the
    // kernel synchronizes. Elsewhere this runs before any thread is spawned.
    unsafe { std::env::set_var("ICED_PRESENT_MODE", value) };
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn the_retry_keeps_the_file_and_drops_our_graphics_choices() {
        let command = all_backends_command(
            "scryglass.exe".as_ref(),
            ["a photo.png".into()].into_iter(),
            "42",
        );
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["a photo.png"]);
        let envs: Vec<_> = command.get_envs().collect();
        assert!(envs.contains(&(OsStr::new(ALL_BACKENDS_ENV), Some(OsStr::new("42")))));
        for key in ["WGPU_BACKEND", "ICED_BACKEND", "ICED_PRESENT_MODE"] {
            assert!(envs.contains(&(OsStr::new(key), None)), "{key} is cleared");
        }
    }
}
