//! The few things only the Mac itself can do. All of it does nothing where there is no Mac to ask, like in tests.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSPasteboard, NSPasteboardTypePNG, NSWorkspace};
use objc2_foundation::{NSActivityOptions, NSBundle, NSData, NSError, NSProcessInfo, NSString};
use objc2_user_notifications::{UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotificationRequest, UNNotificationSettings, UNUserNotificationCenter};
use objc2_web_kit::WKWebView;

pub fn reduce_transparency() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

pub fn copy_png(png: &[u8]) -> bool {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: the type is a constant from AppKit.
    board.setData_forType(Some(&NSData::with_bytes(png)), unsafe { NSPasteboardTypePNG })
}

/// Keeps the Mac from falling asleep by itself. Dropping it lets go.
pub struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Awake {
    pub fn new() -> Awake {
        let why = NSString::from_str("Waiting for pictures from Google");
        Awake(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &why))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: this is the object that beginning gave us, ended once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) }
    }
}

/// Lets Tab reach buttons and links without a change in System Settings.
///
/// # Safety
/// `web_view` has to be the window's live WKWebView, on the main thread.
pub unsafe fn tab_reaches_everything(web_view: *mut c_void) {
    let web_view: &WKWebView = &*web_view.cast();
    web_view.configuration().preferences().setTabFocusesLinks(true);
}

/// There are two Zoom In items, because a Mac menu item has one shortcut. The first shows Command and plus, the second
/// is hidden and answers to Command and equals, the same key without Shift.
pub fn tidy_zoom_items(title: &str) {
    let Some(menu) = MainThreadMarker::new().and_then(|m| NSApplication::sharedApplication(m).mainMenu()) else { return };
    let items = menu.itemArray().into_iter().filter_map(|i| i.submenu()).flat_map(|m| m.itemArray().to_vec());
    let mut zoom = items.filter(|i| i.title().to_string() == title);
    if let (Some(shown), Some(hidden)) = (zoom.next(), zoom.next()) {
        shown.setKeyEquivalent(&NSString::from_str("+"));
        shown.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        hidden.setHidden(true);
        hidden.setAllowsKeyEquivalentWhenHidden(true);
    }
}

type MayQuit = Box<dyn Fn() -> bool + Send + Sync>;
static MAY_QUIT: OnceLock<MayQuit> = OnceLock::new();

/// Asked before every kind of quitting: the menu, the Dock, and logging out. The window library has no such question,
/// so the method is added to its app delegate.
pub fn ask_before_quitting(may_quit: MayQuit) {
    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        // NSTerminateNow is 1, NSTerminateCancel is 0.
        usize::from(MAY_QUIT.get().is_none_or(|may| may()))
    }
    let Some(delegate) = MainThreadMarker::new().and_then(|m| NSApplication::sharedApplication(m).delegate()) else { return };
    if MAY_QUIT.set(may_quit).is_err() {
        return;
    }
    let object: &AnyObject = (*delegate).as_ref();
    let class: *const AnyClass = object.class();
    // SAFETY: the function has the arguments and result that the type text and AppKit's applicationShouldTerminate: say.
    let added = unsafe {
        let f: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize = should_terminate;
        class_addMethod(class.cast_mut(), sel!(applicationShouldTerminate:), std::mem::transmute::<_, Imp>(f), c"Q@:@".as_ptr())
    };
    if !added.as_bool() {
        log::error!("The app cannot ask before quitting.");
    }
}

/// Shows a notification, and asks for permission the first time. The center only works for a real app bundle: in a bare
/// program it throws.
pub fn notify(title: &str, text: &str) {
    let bundle = NSBundle::mainBundle();
    if bundle.bundleIdentifier().is_none() || !bundle.bundlePath().to_string().ends_with(".app") {
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(text));
    let id = NSString::from_str(&uuid::Uuid::new_v4().to_string());
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let again = center.clone();
    let known = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the center passes a live object for the length of this call.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        if status == UNAuthorizationStatus::NotDetermined {
            let (center, request) = (again.clone(), request.clone());
            let answered = RcBlock::new(move |yes: Bool, _: *mut NSError| {
                if yes.as_bool() {
                    center.addNotificationRequest_withCompletionHandler(&request, None);
                }
            });
            again.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &answered);
        } else if status != UNAuthorizationStatus::Denied {
            again.addNotificationRequest_withCompletionHandler(&request, None);
        }
    });
    center.getNotificationSettingsWithCompletionHandler(&known);
}
