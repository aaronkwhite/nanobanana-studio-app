//! The few things only the Mac itself can do. All of it does nothing where there is no Mac to ask, like in tests.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource, NSEvent, NSEventModifierFlags, NSEventType, NSImage, NSPasteboard, NSPasteboardTypePNG,
    NSView, NSWorkspace,
};
use objc2_foundation::{NSActivityOptions, NSArray, NSBundle, NSData, NSError, NSPoint, NSProcessInfo, NSRect, NSString, NSURL};
use objc2_user_notifications::{UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotificationRequest, UNNotificationSettings, UNUserNotificationCenter};
use objc2_web_kit::WKWebView;
use tokio::sync::oneshot::Sender;

pub fn reduce_transparency() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

pub fn copy_png(png: &[u8]) -> bool {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: the type is a constant from AppKit.
    board.setData_forType(Some(&NSData::with_bytes(png)), unsafe { NSPasteboardTypePNG })
}

struct Drag {
    page: Retained<NSView>,
    ended: Cell<Option<Sender<()>>>,
}

define_class!(
    /// What the Mac asks while a picture is dragged out.
    // SAFETY: NSObject has no rules for its subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NanaStudioDragSource"]
    #[ivars = Drag]
    struct DragSource;

    unsafe impl NSObjectProtocol for DragSource {}

    unsafe impl NSDraggingSource for DragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn allowed(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSDraggingSession, _: NSPoint, _: NSDragOperation) {
            // The drag took the release of the button for itself. Without one the page misses the next press. It is far
            // outside, so it is not a click on anything.
            let page = &self.ivars().page;
            if let Some(up) = page.window().and_then(|w| mouse(NSEventType::LeftMouseUp, NSPoint::new(-50.0, -50.0), w.windowNumber())) {
                page.mouseUp(&up);
            }
            if let Some(ended) = self.ivars().ended.take() {
                let _ = ended.send(());
            }
        }
    }
);

fn mouse(kind: NSEventType, at: NSPoint, window: isize) -> Option<Retained<NSEvent>> {
    let now = NSProcessInfo::processInfo().systemUptime();
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind, at, NSEventModifierFlags::empty(), now, window, None, 0, 1, 1.0)
}

/// The web page inside a window's view.
fn page_in(view: &NSView) -> Option<Retained<NSView>> {
    view.subviews().iter().find_map(|v| if v.downcast_ref::<WKWebView>().is_some() { Some(v) } else { page_in(&v) })
}

/// Starts dragging a file out of the window, with a small picture under the pointer. `ended` hears when it is let go, and
/// is dropped when nothing was started.
///
/// # Safety
/// `view` has to be a live NSView of the window.
pub unsafe fn drag_file(view: *mut c_void, file: &Path, picture: &[u8], ended: Sender<()>) {
    let Some(main) = MainThreadMarker::new() else { return };
    // The button may be up again by now, and a drag without it would stick to the pointer.
    if NSEvent::pressedMouseButtons() & 1 == 0 {
        return;
    }
    let view: &NSView = &*view.cast();
    let (Some(window), Some(picture)) = (view.window(), NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(picture))) else { return };
    let (at, size) = (window.mouseLocationOutsideOfEventStream(), picture.size());
    let Some(event) = mouse(NSEventType::LeftMouseDragged, at, window.windowNumber()) else { return };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
    let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*url));
    let Some(content) = window.contentView() else { return };
    let Some(page) = page_in(&content) else { return };
    let place = content.convertPoint_fromView(at, None);
    let frame = NSRect::new(NSPoint::new(place.x - size.width / 2.0, place.y - size.height / 2.0), size);
    item.setDraggingFrame_contents(frame, Some(&picture));
    let source: Retained<DragSource> = msg_send![super(DragSource::alloc(main).set_ivars(Drag { page, ended: Cell::new(Some(ended)) })), init];
    content.beginDraggingSessionWithItems_event_source(&NSArray::from_retained_slice(&[item]), &event, ProtocolObject::from_ref(&*source));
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
