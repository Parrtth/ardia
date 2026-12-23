use super::{
    MacWindowState,
    hosted::{self, NextMethod},
    layout_writes,
};
use block2::RcBlock;
use core_foundation_sys::runloop::{CFRunLoopRunInMode, kCFRunLoopRunFinished};
use objc2::{
    MainThreadMarker, ffi, msg_send,
    runtime::{AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::NSApplication;
use objc2_foundation::NSUInteger;
use parking_lot::Mutex;
use std::{
    cell::RefCell,
    mem,
    rc::{Rc, Weak},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const LONGEST_BUSY: Duration = Duration::from_millis(12);
const REST: Duration = Duration::from_nanos(8_333_333);

type NextEvent = unsafe extern "C-unwind" fn(
    *mut AnyObject,
    Sel,
    NSUInteger,
    *mut AnyObject,
    *mut AnyObject,
    Bool,
) -> *mut AnyObject;

struct Drag {
    window: Weak<Mutex<MacWindowState>>,
    busy_since: Instant,
    resting: bool,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

impl Drag {
    fn needs_rest(&self, now: Instant) -> bool {
        !self.resting && now.saturating_duration_since(self.busy_since) >= LONGEST_BUSY
    }

    fn rested(&mut self, now: Instant) {
        self.busy_since = now;
    }
}

pub(super) fn begin(window_state: &Rc<Mutex<MacWindowState>>) {
    if !layout_writes::watching_turns() || !hook_event_fetches() {
        return;
    }
    DRAG.set(Some(Drag {
        window: Rc::downgrade(window_state),
        busy_since: Instant::now(),
        resting: false,
    }));
}

pub(super) fn end() {
    DRAG.set(None);
}

fn hook_event_fetches() -> bool {
    MainThreadMarker::new().is_some_and(|marker| {
        let app = NSApplication::sharedApplication(marker);
        unsafe {
            hosted::patch_method(
                &app,
                sel!(nextEventMatchingMask:untilDate:inMode:dequeue:),
                next_event_imp,
            )
        }
    })
}

fn next_event_imp(next: NextMethod) -> Imp {
    let block = RcBlock::new(
        move |this: *mut AnyObject,
              mask: NSUInteger,
              until: *mut AnyObject,
              mode: *mut AnyObject,
              dequeue: Bool|
              -> *mut AnyObject {
            let fetch = || match next {
                NextMethod::Own(original) => unsafe {
                    mem::transmute::<Imp, NextEvent>(original)(
                        this,
                        sel!(nextEventMatchingMask:untilDate:inMode:dequeue:),
                        mask,
                        until,
                        mode,
                        dequeue,
                    )
                },
                NextMethod::Superclass(superclass) => unsafe {
                    msg_send![
                        super(this, superclass),
                        nextEventMatchingMask: mask,
                        untilDate: until,
                        inMode: mode,
                        dequeue: dequeue
                    ]
                },
            };
            if DRAG.with_borrow(Option::is_none) {
                return fetch();
            }
            if dequeue.as_bool() && can_wait(until) && page_is_due_a_rest() {
                rest(mode);
            }
            let turn = layout_writes::turn();
            let event = fetch();
            if layout_writes::turn() != turn {
                with_drag(|drag| drag.rested(Instant::now()));
            }
            event
        },
    );
    unsafe { ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) }
}

fn with_drag(change: impl FnOnce(&mut Drag)) {
    DRAG.with_borrow_mut(|drag| {
        if let Some(drag) = drag {
            change(drag);
        }
    });
}

fn can_wait(until: *mut AnyObject) -> bool {
    if until.is_null() {
        return false;
    }
    let left: f64 = unsafe { msg_send![until, timeIntervalSinceNow] };
    left > REST.as_secs_f64()
}

fn page_is_due_a_rest() -> bool {
    let window = DRAG.with_borrow(|drag| {
        drag.as_ref()
            .filter(|drag| drag.needs_rest(Instant::now()))
            .and_then(|drag| drag.window.upgrade())
    });
    window.is_some_and(|window| {
        window.try_lock().is_some_and(|window| {
            !window.closed.load(Ordering::Acquire)
                && window.native_views.is_showing_any()
                && window.native_window().inLiveResize()
        })
    })
}

fn rest(mode: *mut AnyObject) {
    with_drag(|drag| drag.resting = true);
    let end = Instant::now() + REST;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero()
            || unsafe { CFRunLoopRunInMode(mode.cast(), left.as_secs_f64(), 0) }
                == kCFRunLoopRunFinished
        {
            break;
        }
    }
    with_drag(|drag| {
        drag.resting = false;
        drag.rested(Instant::now());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(8);

    fn drag(now: Instant) -> Drag {
        Drag {
            window: Weak::new(),
            busy_since: now,
            resting: false,
        }
    }

    #[test]
    fn a_rest_is_due_once_the_steps_leave_no_idle_moment() {
        let start = Instant::now();
        let mut drag = drag(start);
        assert!(!drag.needs_rest(start));
        assert!(!drag.needs_rest(start + STEP));
        assert!(drag.needs_rest(start + STEP * 2));
        drag.rested(start + STEP * 3);
        assert!(!drag.needs_rest(start + STEP * 4));
        assert!(drag.needs_rest(start + STEP * 5));
    }

    #[test]
    fn steps_with_idle_moments_between_them_never_rest() {
        let mut now = Instant::now();
        let mut drag = drag(now);
        for _ in 0..100 {
            now += STEP;
            assert!(!drag.needs_rest(now));
            drag.rested(now);
        }
    }

    #[test]
    fn a_rest_never_holds_another() {
        let start = Instant::now();
        let mut drag = drag(start);
        drag.resting = true;
        assert!(!drag.needs_rest(start + STEP * 10));
    }
}
