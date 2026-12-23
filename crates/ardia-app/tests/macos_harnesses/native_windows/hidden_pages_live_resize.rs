use std::cell::Cell;
use std::ffi::c_void;
use std::ops::Range;
use std::time::Duration;

use ardia_app::hidden_pages::mac;
use ardia_engine::EngineTabId;
use objc2::rc::{Retained, Weak, autoreleasepool};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_app_kit::{NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::common::native::{Run, pump, pump_until};

const TITLED: usize = 1 | 2 | 4 | 8;
const FILLS_SUPERVIEW: usize = 2 | 16;
const SIDEBAR: f32 = 199.0;
const WIDE_SIDEBAR: f32 = 400.0;
const TOP_BAR: f64 = 59.0;
const STEPS: u32 = 20;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaNativeTestParkedPage"]
    #[ivars = Cell<usize>]
    struct ParkedPage;

    impl ParkedPage {
        #[unsafe(method(setFrameSize:))]
        fn resized(&self, size: NSSize) {
            self.ivars().set(self.ivars().get() + 1);
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
        }
    }
);

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaNativeTestDraggedWindow"]
    #[ivars = Cell<bool>]
    struct DraggedWindow;

    impl DraggedWindow {
        #[unsafe(method(inLiveResize))]
        fn in_live_resize(&self) -> bool {
            !self.ivars().get() && unsafe { msg_send![super(self), inLiveResize] }
        }
    }
);

fn on_main() -> MainThreadMarker {
    MainThreadMarker::new().expect("the harness runs on the main thread")
}

fn ptr(view: &NSView) -> *mut c_void {
    std::ptr::from_ref(view).cast_mut().cast()
}

fn new_view() -> Retained<NSView> {
    unsafe { msg_send![class!(NSView), new] }
}

fn new_page() -> Retained<ParkedPage> {
    let page = ParkedPage::alloc(on_main()).set_ivars(Cell::new(0));
    unsafe { msg_send![super(page), init] }
}

struct Rig {
    window: Retained<DraggedWindow>,
    host: Retained<NSView>,
    slots: Vec<Retained<NSView>>,
    shown: Vec<Retained<NSView>>,
    sidebar: f32,
    pages: Vec<Retained<ParkedPage>>,
}

impl Rig {
    fn new(tabs: Range<u64>, panes: usize, sidebar: f32) -> Self {
        let rect = NSRect::new(NSPoint::new(40.0, 40.0), NSSize::new(1280.0, 800.0));
        let window = DraggedWindow::alloc(on_main()).set_ivars(Cell::new(false));
        let window: Retained<DraggedWindow> = unsafe {
            msg_send![
                super(window),
                initWithContentRect: rect,
                styleMask: TITLED,
                backing: 2usize,
                defer: false
            ]
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let content = window.contentView().expect("a content view");
        let host = new_view();
        host.setFrame(content.bounds());
        unsafe {
            let _: () = msg_send![&*host, setAutoresizingMask: FILLS_SUPERVIEW];
        }
        content.addSubview(&host);
        let mut rig = Self {
            window,
            host,
            slots: Vec::new(),
            shown: Vec::new(),
            sidebar,
            pages: Vec::new(),
        };
        for _ in 0..panes {
            let (slot, shown) = (new_view(), new_view());
            rig.host.addSubview(&slot);
            slot.addSubview(&shown);
            rig.slots.push(slot);
            rig.shown.push(shown);
        }
        rig.draw();
        rig.reconcile();
        for tab in tabs {
            let page = new_page();
            rig.park(tab, &page);
            rig.pages.push(page);
        }
        rig.resizes();
        rig
    }

    fn park(&self, tab: u64, page: &NSView) {
        let tab = EngineTabId::from_raw(tab).expect("a tab id");
        mac::park(ptr(&self.host), tab, ptr(page), false);
    }

    fn reconcile(&self) {
        let shown: Vec<*mut c_void> = self.shown.iter().map(|page| ptr(page)).collect();
        mac::follow_shown_pages(ptr(&self.host), &shown);
    }

    fn page_area(&self) -> NSRect {
        let bounds = self.host.bounds();
        if self.slots.is_empty() {
            return bounds;
        }
        let NSSize { width, height } = bounds.size;
        let sidebar = f64::from(ardia_theme::layout::shown_sidebar_width(
            self.sidebar,
            Some(width as f32),
        ));
        NSRect::new(
            NSPoint::new(sidebar, 0.0),
            NSSize::new(width - sidebar, height - TOP_BAR),
        )
    }

    fn draw(&self) {
        let area = self.page_area();
        let width = area.size.width / self.slots.len() as f64;
        for (pane, slot) in self.slots.iter().enumerate() {
            slot.setFrame(NSRect::new(
                NSPoint::new(area.origin.x + width * pane as f64, 0.0),
                NSSize::new(width, area.size.height),
            ));
        }
    }

    fn resize(&self, width: f64, height: f64) {
        self.window.setContentSize(NSSize::new(width, height));
    }

    fn step(&self, width: f64, height: f64) {
        self.resize(width, height);
        self.draw();
    }

    fn grab(&self) {
        unsafe {
            let _: () = msg_send![&*self.window, _startLiveResize];
        }
    }

    fn let_go(&self) {
        unsafe {
            let _: () = msg_send![&*self.window, _endLiveResize];
        }
    }

    fn resizes(&self) -> Vec<usize> {
        self.pages.iter().map(|page| page.ivars().take()).collect()
    }

    fn fits(&self) -> bool {
        let size = self.page_area().size;
        self.pages.iter().all(|page| page.frame().size == size)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        mac::forget_host(ptr(&self.host));
        self.window.close();
    }
}

pub(super) fn check(run: &mut Run) {
    every_step(run);
    other_layouts(run);
    around_the_end(run);
    tabs_that_move(run);
    missed_ends(run);
    two_windows(run);
    a_closed_window(run);
}

fn every_step(run: &mut Run) {
    for (tabs, reconciling) in [(1, false), (15, false), (15, true)] {
        let rig = Rig::new(100..100 + tabs, 1, SIDEBAR);
        rig.grab();
        for step in (1..=STEPS).map(f64::from) {
            rig.resize(1280.0 - 9.0 * step, 800.0 - 5.0 * step);
            if reconciling {
                rig.reconcile();
            }
            rig.draw();
        }
        let during: usize = rig.resizes().iter().sum();
        rig.let_go();
        let after = rig.resizes();
        let with = if reconciling {
            " with a state change in every step"
        } else {
            ""
        };
        eprintln!(
            "     {tabs} parked{with}: {during} page resizes in {STEPS} steps, {} at the end",
            after.iter().sum::<usize>(),
        );
        run.check(
            &format!("a live resize{with} leaves {tabs} parked page(s) still, then fits each once"),
            during == 0 && after.iter().all(|resizes| *resizes == 1) && rig.fits(),
        );
    }
}

fn other_layouts(run: &mut Run) {
    for (layout, panes, sidebar) in [
        ("a split", 2, SIDEBAR),
        ("a sidebar that narrows with its window", 1, WIDE_SIDEBAR),
        ("no page on show", 0, SIDEBAR),
    ] {
        let rig = Rig::new(100..102, panes, sidebar);
        rig.grab();
        for width in [1100.0, 900.0, 700.0, 560.0] {
            rig.step(width, 640.0);
        }
        let during = rig.resizes();
        rig.let_go();
        run.check(
            &format!("with {layout}, a live resize leaves parked pages still, then fits each once"),
            during == [0, 0] && rig.resizes() == [1, 1] && rig.fits(),
        );
    }
}

fn around_the_end(run: &mut Run) {
    let rig = Rig::new(100..102, 1, SIDEBAR);
    rig.grab();
    rig.step(1200.0, 780.0);
    rig.resize(1100.0, 700.0);
    rig.let_go();
    let fitted = rig.resizes() == [1, 1] && rig.fits();
    rig.draw();
    run.check(
        "a live resize whose last frame is drawn after it ended still fits parked pages once",
        fitted && rig.resizes() == [0, 0] && rig.fits(),
    );
    let followed = [1000.0, 940.0, 1210.0].into_iter().all(|width| {
        rig.step(width, 650.0);
        rig.resizes() == [1, 1] && rig.fits()
    });
    run.check(
        "parked pages follow every step of a resize that is not live",
        followed,
    );
}

fn tabs_that_move(run: &mut Run) {
    let mut rig = Rig::new(100..102, 1, SIDEBAR);
    rig.grab();
    rig.step(1200.0, 780.0);
    let switched = rig.pages[0].clone();
    rig.slots[0].addSubview(&switched);
    switched.setFrame(rig.slots[0].bounds());
    rig.step(1150.0, 760.0);
    run.check(
        "a parked page shown during a live resize takes the slot's size and follows it",
        switched.frame().size == rig.page_area().size,
    );
    switched.removeFromSuperview();
    rig.park(100, &switched);
    let opened = new_page();
    rig.park(102, &opened);
    rig.pages.push(opened);
    rig.step(1100.0, 700.0);
    rig.resizes();
    rig.let_go();
    run.check(
        "pages hidden or opened in the background during a live resize are fitted once at its end",
        rig.resizes() == [1, 1, 1] && rig.fits(),
    );

    let mut empty = Rig::new(200..200, 1, SIDEBAR);
    empty.grab();
    empty.step(1200.0, 780.0);
    let first = new_page();
    empty.park(200, &first);
    empty.pages.push(first);
    let placed = empty.fits();
    empty.step(1100.0, 700.0);
    empty.resizes();
    empty.let_go();
    run.check(
        "the first page parked during a live resize starts at the page area and is fitted at its end",
        placed && empty.resizes() == [1] && empty.fits(),
    );
}

fn missed_ends(run: &mut Run) {
    let rig = Rig::new(100..102, 1, SIDEBAR);
    rig.grab();
    rig.step(1100.0, 700.0);
    pump(Duration::from_millis(600));
    run.check(
        "a pause in a live resize is not taken for its end",
        rig.resizes() == [0, 0],
    );
    rig.window.ivars().set(true);
    run.check(
        "a live resize that ends without notice still leaves parked pages fitted, once",
        pump_until(5, || rig.fits()) && rig.resizes() == [1, 1],
    );
    rig.window.ivars().set(false);
    rig.let_go();
    rig.grab();
    rig.step(1000.0, 650.0);
    rig.window.ivars().set(true);
    rig.resize(1512.0, 982.0);
    run.check(
        "a window that leaves a live resize for full screen takes its parked pages at once",
        rig.resizes() == [1, 1] && rig.fits(),
    );
    rig.window.ivars().set(false);
    rig.let_go();
}

fn two_windows(run: &mut Run) {
    let dragged = Rig::new(100..102, 1, SIDEBAR);
    let other = Rig::new(200..202, 1, SIDEBAR);
    dragged.grab();
    dragged.step(1100.0, 700.0);
    other.step(1000.0, 650.0);
    let apart = dragged.resizes() == [0, 0] && other.resizes() == [1, 1] && other.fits();
    dragged.let_go();
    run.check(
        "a live resize holds only its own window's parked pages",
        apart && dragged.resizes() == [1, 1] && dragged.fits() && other.resizes() == [0, 0],
    );
}

fn a_closed_window(run: &mut Run) {
    let (rig, page) = autoreleasepool(|_| {
        let mut rig = Rig::new(100..101, 1, SIDEBAR);
        rig.grab();
        rig.step(1100.0, 700.0);
        mac::forget_host(ptr(&rig.host));
        let page = rig.pages.pop().expect("a parked page");
        (rig, Weak::from_retained(&page))
    });
    run.check(
        "a window closed during a live resize lets go of its shelf and parked pages at once",
        mac::shelf_count() == 0 && mac::parked_count() == 0 && page.load().is_none(),
    );
    rig.let_go();
}
