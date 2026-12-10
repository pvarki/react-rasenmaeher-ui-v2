//! The PIN prompt of a security key.

use std::sync::mpsc;

use block2::RcBlock;
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSOperationQueue, NSPoint, NSRect, NSSize, NSString, NSThread, ns_string};

/// `NSAlertFirstButtonReturn`.
const FIRST_BUTTON: isize = 1000;

/// Ask the user for the PIN of a security key. Return `None` if the user
/// cancels. Any thread can call this: the dialog runs on the main thread.
// shortcut: the prompt is in English only, translate it when the security key leaves the prototype stage.
pub fn ask(text: &str) -> Option<String> {
    if NSThread::isMainThread_class() {
        return dialog(text);
    }
    let text = text.to_owned();
    let (answer, reply) = mpsc::channel();
    let work = RcBlock::new(move || {
        let _ = answer.send(dialog(&text));
    });
    // SAFETY: the block owns what it uses.
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&work) };
    reply.recv().ok().flatten()
}

/// Call this on the main thread.
fn dialog(text: &str) -> Option<String> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(240.0, 24.0));
    // An Objective-C exception must not go through the Rust code of the caller.
    objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the classes and the selectors exist in AppKit, and this is
        // the main thread.
        unsafe {
            let alert: Retained<AnyObject> = msg_send![class!(NSAlert), new];
            let _: () = msg_send![&*alert, setMessageText: ns_string!("OpenDefence")];
            let _: () = msg_send![&*alert, setInformativeText: &*NSString::from_str(text)];
            let _: Retained<AnyObject> = msg_send![&*alert, addButtonWithTitle: ns_string!("OK")];
            let _: Retained<AnyObject> =
                msg_send![&*alert, addButtonWithTitle: ns_string!("Cancel")];
            let field: Retained<AnyObject> =
                msg_send![msg_send![class!(NSSecureTextField), alloc], initWithFrame: frame];
            let _: () = msg_send![&*alert, setAccessoryView: &*field];
            let window: Retained<AnyObject> = msg_send![&*alert, window];
            let _: () = msg_send![&*window, setInitialFirstResponder: &*field];
            // A TLS handshake can ask for the PIN while another app is in front.
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![&*app, activateIgnoringOtherApps: true];
            let response: isize = msg_send![&*alert, runModal];
            let pin: Retained<NSString> = msg_send![&*field, stringValue];
            let pin = pin.to_string();
            (response == FIRST_BUTTON && !pin.is_empty()).then_some(pin)
        }
    }))
    .ok()
    .flatten()
}
