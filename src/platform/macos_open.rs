//! Files opened from Finder: a double-click, "Open With", or a drop on the
//! Dock icon. macOS delivers these as an "open documents" Apple Event, never
//! as an argument, and neither winit 0.30 nor iced 0.14 surfaces it.
//!
//! Winit's application delegate cannot be replaced to add the missing method,
//! since winit panics on finding any other. The event is handled one level
//! down instead, through `NSAppleEventManager`.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Opened files, one entry per event. Unbounded and created at install, so
/// the event that launched the app waits here until the subscription runs.
static OPENS: OnceLock<Mutex<Option<UnboundedReceiver<Vec<PathBuf>>>>> = OnceLock::new();

// Four-character codes from Apple's AppleEvents.h and AEDataModel.h.
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const LIST_TYPE: u32 = u32::from_be_bytes(*b"list");

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class does
    // not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ScryglassOpenHandler"]
    #[ivars = UnboundedSender<Vec<PathBuf>>]
    struct OpenHandler;

    impl OpenHandler {
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _notification: &NSNotification) {
            // SAFETY: the selector names the method below, whose signature is
            // the one this API calls, and `install` leaks the handler, which
            // the manager does not retain.
            unsafe {
                NSAppleEventManager::sharedAppleEventManager()
                    .setEventHandler_andSelector_forEventClass_andEventID(
                        self,
                        sel!(openDocuments:withReplyEvent:),
                        CORE_EVENT_CLASS,
                        OPEN_DOCUMENTS,
                    );
            }
        }

        #[unsafe(method(openDocuments:withReplyEvent:))]
        fn open_documents(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let paths = event_paths(event);
            if !paths.is_empty() {
                let _ = self.ivars().send(paths);
            }
        }
    }
);

impl OpenHandler {
    fn new(mtm: MainThreadMarker, opens: UnboundedSender<Vec<PathBuf>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(opens);
        // SAFETY: NSObject's init takes no arguments and returns the object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Start listening for files opened from Finder. Call on the main thread
/// before the event loop runs. Later calls do nothing.
///
/// Registration itself waits for `applicationWillFinishLaunching`. AppKit has
/// installed its own handler by then and would overwrite an earlier one, and
/// the event that launched the app is dispatched right after.
/// <https://developer.apple.com/documentation/appkit/nsapplication>
pub fn install() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let (tx, rx) = unbounded_channel();
    if OPENS.set(Mutex::new(Some(rx))).is_err() {
        return;
    }
    let handler = OpenHandler::new(mtm, tx);
    // SAFETY: the selector names a method of the handler taking the single
    // notification argument.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &handler,
            sel!(willFinishLaunching:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        );
    }
    // Neither the notification center nor the event manager retains it, and
    // it has to answer for as long as the process lives.
    std::mem::forget(handler);
}

/// Take the receiver of opened files. Returns `Some` once after [`install`].
pub fn take_opens() -> Option<UnboundedReceiver<Vec<PathBuf>>> {
    OPENS
        .get()
        .and_then(|m| m.lock().ok().and_then(|mut g| g.take()))
}

/// The files named by an "open documents" event, in Finder's order.
fn event_paths(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    let Some(files) = event
        .paramDescriptorForKeyword(DIRECT_OBJECT)
        // A lone file may arrive bare. Coercion wraps it in a list.
        .and_then(|object| object.coerceToDescriptorType(LIST_TYPE))
    else {
        return Vec::new();
    };
    // Descriptor lists count from 1.
    (1..=files.numberOfItems())
        .filter_map(|i| files.descriptorAtIndex(i)?.fileURLValue()?.to_file_path())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSURL;

    fn open_event(object: &NSAppleEventDescriptor) -> Retained<NSAppleEventDescriptor> {
        // -1 and 0 are kAutoGenerateReturnID and kAnyTransactionID.
        let event = NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            CORE_EVENT_CLASS,
            OPEN_DOCUMENTS,
            None,
            -1,
            0,
        );
        event.setParamDescriptor_forKeyword(object, DIRECT_OBJECT);
        event
    }

    fn file(path: &str) -> Retained<NSAppleEventDescriptor> {
        NSAppleEventDescriptor::descriptorWithFileURL(&NSURL::from_file_path(path).unwrap())
    }

    #[test]
    fn an_open_event_yields_every_file_in_order() {
        let list = NSAppleEventDescriptor::listDescriptor();
        list.insertDescriptor_atIndex(&file("/tmp/with space.png"), 1);
        list.insertDescriptor_atIndex(&file("/tmp/日本 100%.png"), 2);
        assert_eq!(
            event_paths(&open_event(&list)),
            ["/tmp/with space.png", "/tmp/日本 100%.png"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_lone_file_outside_a_list_still_opens() {
        assert_eq!(
            event_paths(&open_event(&file("/tmp/a.png"))),
            [PathBuf::from("/tmp/a.png")]
        );
    }
}
