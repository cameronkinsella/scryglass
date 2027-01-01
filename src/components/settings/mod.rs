#[derive(Debug, Clone)]
pub enum Message {
    Open,
    Close,
    ShowHelp,
    OpenAdvanced,
    DiskCacheSize(u64),
    #[cfg(feature = "disk-thumbs")]
    ClearDiskThumbs,
    /// The saved thumbnails are gone, for every window.
    #[cfg(feature = "disk-thumbs")]
    DiskThumbsCleared,
    SetLanguage(LanguageChoice),
    SetPrefetchDepth(usize),
    ToggleReadOnly,
    ToggleConfirmDelete,
    ToggleMouseNav,
    #[cfg(feature = "disk-thumbs")]
    ToggleDiskThumbs,
    #[cfg(feature = "video")]
    ToggleHardwareDecode,
    ToggleFileAssociations,
    #[cfg(feature = "update-check")]
    CheckForUpdates,
    #[cfg(feature = "update-check")]
    UpdateChecked(crate::update_check::UpdateStatus),
    #[cfg(feature = "update-check")]
    OpenReleasePage(String),
}
use iced::{Element, Task};

use crate::app::update::{probe_disk_cache_size, push_toast, save_config};
use crate::app::{Message as AppMessage, Modal, Shared, Window};
use crate::components::empty;
use crate::components::toasts::ToastKind;
use crate::config::AppConfig;
use crate::config::LanguageChoice;
use crate::i18n::fl;

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    match win.modal {
        Some(Modal::Settings) => widget::settings(
            &shared.config,
            shared.disk_cache_size,
            shared.associations_registered,
            #[cfg(feature = "update-check")]
            shared.update_status.as_ref(),
        )
        .map(AppMessage::Settings),
        _ => empty(),
    }
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::Open => {
            win.open_menu = None;
            win.modal = Some(Modal::Settings);
            shared.disk_cache_size = None;
            shared.associations_registered = crate::platform::file_associations_registered();
            probe_disk_cache_size(&shared.pipeline)
        }

        Message::Close => {
            win.modal = None;
            // Start fresh next open, so a reopen never shows a stale verdict.
            #[cfg(feature = "update-check")]
            {
                shared.update_status = None;
            }
            Task::none()
        }

        Message::ShowHelp => {
            win.modal = None;
            win.help_open = true;
            Task::none()
        }

        Message::OpenAdvanced => {
            let Some(path) = AppConfig::path() else {
                return push_toast(win, shared, ToastKind::Error, fl!("config-no-location"));
            };
            // Ensure the file exists for the editor, writing the current settings
            // if it is missing. The open (and any write) runs off the UI thread;
            // the watcher applies whatever the user saves.
            let config = shared.config.clone();
            Task::future(async move {
                if !path.exists() {
                    config.save().await;
                }
                let _ = tokio::task::spawn_blocking(move || open::that(path)).await;
            })
            .discard()
        }

        Message::ToggleFileAssociations => {
            let result = if shared.associations_registered {
                crate::platform::unregister_file_associations().map(|_| false)
            } else {
                crate::platform::register_file_associations().map(|_| true)
            };
            match result {
                Ok(registered) => {
                    shared.associations_registered = registered;
                    let note = if registered {
                        fl!("associations-added")
                    } else {
                        fl!("associations-removed")
                    };
                    push_toast(win, shared, ToastKind::Info, note)
                }
                Err(e) => push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!("failed-update", reason = e.to_string()),
                ),
            }
        }

        Message::DiskCacheSize(bytes) => {
            shared.disk_cache_size = Some(bytes);
            Task::none()
        }

        #[cfg(feature = "disk-thumbs")]
        Message::ClearDiskThumbs => {
            let Some(disk) = shared.pipeline.disk() else {
                return Task::none();
            };
            shared.disk_cache_size = None;
            let note = widget::cache_cleared(widget::has_gallery(&shared.config));
            let pipeline = shared.pipeline.clone();
            Task::batch([
                Task::future(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        disk.clear();
                        crate::components::gallery::clear_saved();
                    })
                    .await;
                })
                .then(move |_| {
                    Task::batch([
                        Task::done(AppMessage::Settings(Message::DiskThumbsCleared)),
                        probe_disk_cache_size(&pipeline),
                    ])
                }),
                push_toast(win, shared, ToastKind::Info, note),
            ])
        }

        // Handled for all windows in `route`.
        #[cfg(feature = "disk-thumbs")]
        Message::DiskThumbsCleared => Task::none(),

        Message::SetLanguage(language) => {
            shared.config.standard.display.language = language;
            crate::i18n::set(language);
            save_config(win, shared)
        }

        Message::SetPrefetchDepth(depth) => {
            shared.config.standard.browsing.prefetch_depth = depth.min(10);
            save_config(win, shared)
        }

        Message::ToggleReadOnly => {
            shared.config.standard.files.read_only = !shared.config.standard.files.read_only;
            save_config(win, shared)
        }

        Message::ToggleConfirmDelete => {
            shared.config.standard.files.confirm_delete =
                !shared.config.standard.files.confirm_delete;
            save_config(win, shared)
        }

        Message::ToggleMouseNav => {
            shared.config.standard.files.mouse_nav = !shared.config.standard.files.mouse_nav;
            save_config(win, shared)
        }

        #[cfg(feature = "disk-thumbs")]
        Message::ToggleDiskThumbs => {
            shared.config.standard.browsing.disk_thumbs =
                !shared.config.standard.browsing.disk_thumbs;
            shared
                .pipeline
                .set_disk(crate::media::disk_thumbs::DiskThumbs::create(
                    shared.config.standard.browsing.disk_thumbs,
                ));
            shared.disk_cache_size = None;
            Task::batch([
                save_config(win, shared),
                probe_disk_cache_size(&shared.pipeline),
                crate::components::gallery::on_config_change(win, shared),
            ])
        }

        // Applies to the next video opened.
        #[cfg(feature = "video")]
        Message::ToggleHardwareDecode => {
            shared.config.standard.video.hardware_decode =
                !shared.config.standard.video.hardware_decode;
            save_config(win, shared)
        }

        #[cfg(feature = "update-check")]
        Message::CheckForUpdates => {
            shared.update_status = Some(crate::update_check::UpdateStatus::Checking);
            Task::perform(crate::update_check::fetch_latest(), |status| {
                AppMessage::Settings(Message::UpdateChecked(status))
            })
        }

        #[cfg(feature = "update-check")]
        Message::UpdateChecked(status) => {
            shared.update_status = Some(status);
            Task::none()
        }

        #[cfg(feature = "update-check")]
        Message::OpenReleasePage(url) => {
            let _ = open::that(url);
            Task::none()
        }
    }
}
mod widget;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::empty_app;

    #[cfg(feature = "disk-thumbs")]
    #[tokio::test]
    async fn clearing_the_store_reports_when_it_is_empty() {
        use iced::futures::StreamExt;

        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("bucket");
        std::fs::create_dir(&saved).unwrap();
        let mut app = empty_app();
        let disk = crate::media::disk_thumbs::DiskThumbs::at(dir.path().to_path_buf());
        app.shared.pipeline = crate::media::pipeline::Pipeline::new(Some(disk));
        let task = update(&mut app.window, &mut app.shared, Message::ClearDiskThumbs);
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(AppMessage::Settings(Message::DiskThumbsCleared)) =
                action
            {
                assert!(!saved.exists());
                return;
            }
        }
        panic!("the windows were never told");
    }

    #[test]
    fn choosing_a_language_records_it() {
        let mut app = empty_app();
        let english = LanguageChoice::Fixed(&crate::i18n::LANGUAGES[0]);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetLanguage(english),
        );
        assert_eq!(app.shared.config.standard.display.language, english);
    }

    #[test]
    fn toggle_read_only_flips_the_flag() {
        let mut app = empty_app();
        let before = app.shared.config.standard.files.read_only;
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleReadOnly);
        assert_eq!(app.shared.config.standard.files.read_only, !before);
    }

    #[test]
    fn toggle_confirm_delete_flips_the_flag() {
        let mut app = empty_app();
        let before = app.shared.config.standard.files.confirm_delete;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleConfirmDelete,
        );
        assert_eq!(app.shared.config.standard.files.confirm_delete, !before);
    }

    #[test]
    fn toggle_mouse_nav_flips_the_flag() {
        let mut app = empty_app();
        let before = app.shared.config.standard.files.mouse_nav;
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleMouseNav);
        assert_eq!(app.shared.config.standard.files.mouse_nav, !before);
    }

    #[cfg(feature = "video")]
    #[test]
    fn toggle_hardware_decode_flips_the_flag() {
        let mut app = empty_app();
        let before = app.shared.config.standard.video.hardware_decode;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleHardwareDecode,
        );
        assert_eq!(app.shared.config.standard.video.hardware_decode, !before);
    }

    #[test]
    fn prefetch_depth_clamps_to_zero_through_ten() {
        let mut app = empty_app();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetPrefetchDepth(0),
        );
        // Zero is a real choice: it turns prefetch off entirely.
        assert_eq!(app.shared.config.standard.browsing.prefetch_depth, 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetPrefetchDepth(99),
        );
        assert_eq!(app.shared.config.standard.browsing.prefetch_depth, 10);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetPrefetchDepth(4),
        );
        assert_eq!(app.shared.config.standard.browsing.prefetch_depth, 4);
    }

    #[test]
    fn show_help_closes_settings_and_opens_help() {
        let mut app = empty_app();
        app.window.modal = Some(Modal::Settings);
        let _ = update(&mut app.window, &mut app.shared, Message::ShowHelp);
        assert!(app.window.modal.is_none());
        assert!(app.window.help_open);
    }

    #[cfg(feature = "update-check")]
    #[test]
    fn update_checked_stores_the_status() {
        use crate::update_check::UpdateStatus;
        let mut app = empty_app();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::UpdateChecked(UpdateStatus::UpToDate),
        );
        assert_eq!(app.shared.update_status, Some(UpdateStatus::UpToDate));
    }

    #[cfg(feature = "update-check")]
    #[test]
    fn closing_settings_clears_the_update_status() {
        use crate::update_check::UpdateStatus;
        let mut app = empty_app();
        app.window.modal = Some(Modal::Settings);
        app.shared.update_status = Some(UpdateStatus::UpToDate);
        let _ = update(&mut app.window, &mut app.shared, Message::Close);
        assert!(app.shared.update_status.is_none());
    }
}
