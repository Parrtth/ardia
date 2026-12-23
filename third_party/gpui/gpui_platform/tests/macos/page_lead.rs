use super::*;
use objc2_core_graphics::CGColor;
use std::time::{Duration, Instant};

const TOOLBAR: f64 = 50.;
const MARGIN: f64 = 8.;
const RADIUS: f64 = 12.;
const FULL_SIZE: u32 = (1 << 1) | (1 << 4);

const FIRST: u64 = 201;
const SECOND: u64 = 202;

#[repr(C)]
#[derive(Clone, Copy)]
struct Extent {
    width: f64,
    height: f64,
}

unsafe impl objc2::Encode for Extent {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

thread_local! {
    static RESIZED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

extern "C" fn set_frame_size(this: &AnyObject, _: Sel, size: Extent) {
    unsafe {
        let before: Rect = msg_send![this, frame];
        if [before.width, before.height] != [size.width, size.height] {
            RESIZED.with_borrow_mut(|resized| resized.push(ptr::from_ref(this) as usize));
        }
        let _: () = msg_send![super(this, class!(NSView)), setFrameSize: size];
    }
}

fn layer_filled_with([red, green, blue]: [f64; 3]) -> Retained<AnyObject> {
    unsafe {
        let color: *mut AnyObject = msg_send![class!(NSColor), colorWithSRGBRed: red, green: green, blue: blue, alpha: 1f64];
        let color: *const CGColor = msg_send![color, CGColor];
        let layer: Retained<AnyObject> = msg_send![class!(CALayer), layer];
        let _: () = msg_send![&*layer, setBackgroundColor: color];
        layer
    }
}

fn green_page_on_red() -> Retained<AnyObject> {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"RenderWidgetHostViewCocoa", class!(NSView)).unwrap();
        unsafe {
            builder.add_method(
                sel!(setFrameSize:),
                set_frame_size as extern "C" fn(_, Sel, Extent),
            );
        }
        builder.register()
    });
    unsafe {
        let page: Retained<AnyObject> = msg_send![*class, new];
        let background = layer_filled_with([1., 0., 0.]);
        let content = layer_filled_with([0., 1., 0.]);
        let _: () = msg_send![&*content, setGeometryFlipped: Bool::YES];
        let _: () = msg_send![&*content, setAnchorPoint: Point { x: 0., y: 0. }];
        let _: () = msg_send![&*content, setAutoresizingMask: FULL_SIZE];
        let _: () = msg_send![&*background, addSublayer: &*content];
        let _: () = msg_send![&*page, setLayer: &*background];
        let _: () = msg_send![&*page, setWantsLayer: Bool::YES];
        page
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    Page(u64),
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Chrome {
    sidebar: f64,
    beside: f64,
    shown: Shown,
}

const DOCKED: Chrome = Chrome {
    sidebar: 200.,
    beside: MARGIN,
    shown: Shown::Page(FIRST),
};

impl Chrome {
    fn slots(self, [width, height]: [f64; 2]) -> Vec<(u64, [f64; 4])> {
        let (x, y) = (self.sidebar, TOOLBAR);
        let (width, height) = (width - x - self.beside, height - y - MARGIN);
        match self.shown {
            Shown::Page(id) => vec![(id, [x, y, width, height])],
            Shown::Split => {
                let half = (width / 2.).floor();
                vec![
                    (FIRST, [x, y, half, height]),
                    (SECOND, [x + half, y, width - half, height]),
                ]
            }
        }
    }
}

struct Dragged {
    platform: Rc<dyn Platform>,
    host: Retained<AnyObject>,
    window: Rc<dyn PlatformWindow>,
    pages: Vec<(u64, Retained<AnyObject>, Box<dyn std::any::Any>)>,
    chrome: Rc<Cell<Chrome>>,
}

fn content_of(host: &AnyObject) -> *mut AnyObject {
    unsafe { msg_send![host, contentView] }
}

fn size_of(host: &AnyObject) -> [f64; 2] {
    let bounds: Rect = unsafe { msg_send![content_of(host), bounds] };
    [bounds.width, bounds.height]
}

fn scene_for(chrome: Chrome, size: [f64; 2], scale: f32) -> Scene {
    let mut scene = Scene::default();
    for (id, slot) in chrome.slots(size) {
        let [x, y, width, height] = slot.map(|side| side as f32 * scale);
        let mut page = page_view(id, scaled(x, y, width, height));
        page.content_mask.bounds = scaled(0., 0., 1e5, 1e5);
        scene.insert_primitive(page);
    }
    scene.finish();
    scene
}

impl Dragged {
    fn open(id: u64, chrome: Chrome) -> Self {
        let platform = MacPlatform::new_attached();
        let host = offscreen_host_window();
        let _: () = unsafe { msg_send![content_of(&host), setWantsLayer: Bool::YES] };
        let (window, _) = open_hosted(&platform, id, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        let pages = [FIRST, SECOND].map(|id| {
            let page = green_page_on_red();
            let view = NativeViewId::for_test(id);
            let attachment =
                unsafe { window.attach_native_view(view, NonNull::from(&*page).cast()) }
                    .expect("the page attaches");
            window.set_native_view_corner_radius(view, px(RADIUS as f32).into());
            (id, page, attachment)
        });
        Self {
            platform,
            host,
            window,
            pages: pages.into(),
            chrome: Rc::new(Cell::new(chrome)),
        }
    }

    fn park(&self) {
        unsafe {
            let name = ns_string(c"NSWindowDidChangeOcclusionStateNotification");
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, postNotificationName: &*name, object: &*self.host];
        }
        assert!(
            !self.window.draw(&self.scene()),
            "an unseen window places its pages without drawing"
        );
    }

    fn close(self) {
        drop(self.pages);
        drop(self.window);
        let _: () = unsafe { msg_send![&*self.host, close] };
        drain_window_teardown(self.platform.as_ref());
    }

    fn scene(&self) -> Scene {
        scene_for(
            self.chrome.get(),
            size_of(&self.host),
            self.window.scale_factor(),
        )
    }

    fn set_live(&self, live: bool) {
        unsafe {
            if live {
                let _: () = msg_send![&*self.host, _startLiveResize];
            } else {
                let _: () = msg_send![&*self.host, _endLiveResize];
            }
            let now: Bool = msg_send![&*self.host, inLiveResize];
            assert_eq!(now.as_bool(), live);
        }
    }

    fn drag_top_left(&self, left: f64, up: f64) {
        let frame: Rect = unsafe { msg_send![&*self.host, frame] };
        let dragged = Rect {
            x: frame.x - left,
            y: frame.y,
            width: frame.width + left,
            height: frame.height + up,
        };
        let _: () = unsafe { msg_send![&*self.host, setFrame: dragged, display: Bool::NO] };
    }

    fn page(&self, id: u64) -> *mut AnyObject {
        let (_, page, _) = self.pages.iter().find(|(page, _, _)| *page == id).unwrap();
        Retained::as_ptr(page).cast_mut()
    }

    fn opening(&self, id: u64) -> *mut AnyObject {
        unsafe { msg_send![self.page(id), superview] }
    }

    fn from_top_left(&self, view: *mut AnyObject) -> [f64; 4] {
        let content = content_of(&self.host);
        let frame: Rect = unsafe {
            let bounds: Rect = msg_send![view, bounds];
            msg_send![view, convertRect: bounds, toView: content]
        };
        let [_, height] = size_of(&self.host);
        [
            frame.x,
            height - frame.y - frame.height,
            frame.width,
            frame.height,
        ]
    }

    fn slots(&self) -> Vec<(u64, [f64; 4])> {
        self.chrome.get().slots(size_of(&self.host))
    }

    fn land(&self, when: &str) {
        self.window.draw(&self.scene());
        self.assert_landed(when);
    }

    fn assert_landed(&self, when: &str) {
        for (id, slot) in self.slots() {
            assert_eq!(self.from_top_left(self.page(id)), slot, "{when}: page {id}");
            assert_eq!(
                self.from_top_left(self.opening(id)),
                slot,
                "{when}: the opening of page {id}"
            );
        }
    }

    fn prove_the_page_follows(&self) {
        for _ in 0..3 {
            self.drag_top_left(8., 8.);
            self.land("the page proves it follows");
        }
    }

    fn picture(&self) -> Composite {
        let [width, height] = size_of(&self.host);
        let layer: *mut AnyObject = unsafe {
            let _: () = msg_send![class!(CATransaction), flush];
            msg_send![content_of(&self.host), layer]
        };
        composite_layer_tree(mirror_layer_tree(layer), width as usize, height as usize)
    }

    fn assert_pages_keep_to_their_openings(&self, drawn: &[(u64, [f64; 4])], when: &str) {
        let picture = self.picture();
        let [_, height] = size_of(&self.host);
        let pages: Vec<_> = drawn
            .iter()
            .map(|(id, opening)| (*opening, self.from_top_left(self.page(*id))))
            .collect();
        let inside = |[left, top, width, height]: [f64; 4], x: f64, y: f64| {
            x > left && x < left + width && y > top && y < top + height
        };
        let past_a_corner = |[left, top, width, height]: [f64; 4], x: f64, y: f64| {
            let from_edge =
                |at: f64, start: f64, length: f64| (at - start).min(start + length - at);
            let across = RADIUS - from_edge(x, left, width);
            let down = RADIUS - from_edge(y, top, height);
            if across > 0. && down > 0. {
                across.hypot(down) - RADIUS
            } else {
                -RADIUS
            }
        };
        let mut shown = [0; 2];
        for row in 0..picture.height {
            for column in 0..picture.width {
                let (x, y) = (column as f64 + 0.5, row as f64 + 0.5);
                let within = pages.iter().find(|(opening, _)| inside(*opening, x, y));
                let expected = match within {
                    None => [false, false],
                    Some((opening, page)) => match past_a_corner(*opening, x, y) {
                        past if past > 1.5 => [false, false],
                        past if past > -1.5 => continue,
                        _ => [inside(*page, x, y), !inside(*page, x, y)],
                    },
                };
                let [red, green, blue, _] = picture.at(column, height as usize - 1 - row);
                let seen = [
                    green > 0.9 && red < 0.1 && blue < 0.1,
                    red > 0.9 && green < 0.1 && blue < 0.1,
                ];
                assert_eq!(
                    seen,
                    expected,
                    "{when}: [page, its colour] at {x}, {y} is {:?}, openings and pages {pages:?}",
                    [red, green, blue]
                );
                shown[0] += usize::from(seen[0]);
                shown[1] += usize::from(seen[1]);
            }
        }
        let uncovered = pages
            .iter()
            .any(|(opening, page)| page[2] < opening[2] || page[3] < opening[3]);
        assert!(shown[0] > 1000, "{when}: the page shows, {shown:?}");
        assert_eq!(shown[1] > 0, uncovered, "{when}: {shown:?}");
    }
}

fn resized_pages() -> Vec<usize> {
    RESIZED.take()
}

fn the_page_grows_and_shrinks_with_the_window_while_the_chrome_is_late() {
    for (id, lands_every) in [(130, 1), (131, 3), (132, usize::MAX)] {
        let dragged = Dragged::open(id, DOCKED);
        dragged.park();
        dragged.set_live(true);
        dragged.prove_the_page_follows();
        let page = dragged.page(FIRST);
        let mut drawn = dragged.slots();
        let steps = [(14., 9.); 8].into_iter().chain([(-17., -11.); 10]);
        for (step, (left, up)) in steps.enumerate() {
            let when = format!("step {step}, landing every {lands_every}");
            resized_pages();
            dragged.drag_top_left(left, up);
            let slot = dragged.slots()[0].1;
            assert_eq!(
                dragged.from_top_left(page),
                slot,
                "{when}: the page has the size the chrome is about to give it"
            );
            assert_eq!(
                dragged.from_top_left(dragged.opening(FIRST)),
                drawn[0].1,
                "{when}: the opening waits for the chrome"
            );
            dragged.assert_pages_keep_to_their_openings(&drawn, &when);
            if (step + 1) % lands_every == 0 {
                dragged.land(&when);
                drawn = dragged.slots();
            }
            assert_eq!(
                resized_pages(),
                [page as usize],
                "{when}: one size for each step, which the chrome never contradicts"
            );
        }
        dragged.set_live(false);
        dragged.land("the drag is over");
        assert!(
            resized_pages().is_empty(),
            "the last size was already right"
        );
        dragged.assert_pages_keep_to_their_openings(&dragged.slots(), "the drag is over");
        dragged.close();
    }
}

fn a_page_that_ends_up_where_it_was_gets_its_size_back() {
    let dragged = Dragged::open(133, DOCKED);
    dragged.park();
    dragged.set_live(true);
    dragged.prove_the_page_follows();
    let landed = dragged.slots()[0].1;
    for (left, up) in [(40., 25.), (-40., -25.)] {
        dragged.drag_top_left(left, up);
        dragged.drag_top_left(-left, -up);
        assert_eq!(dragged.from_top_left(dragged.page(FIRST)), landed);
        dragged.land("back where it was");
        dragged.assert_pages_keep_to_their_openings(&dragged.slots(), "back where it was");
    }
    dragged.drag_top_left(40., 0.);
    dragged.chrome.set(Chrome {
        beside: MARGIN + 40.,
        ..DOCKED
    });
    assert_eq!(dragged.slots()[0].1, landed);
    dragged.land("a panel opens in the width the window gained");
    dragged.close();
}

fn only_a_live_resize_of_a_page_proven_to_follow_leads() {
    let dragged = Dragged::open(134, DOCKED);
    dragged.park();
    let page = dragged.page(FIRST);
    let waits = |when: &str| {
        let before = dragged.from_top_left(page);
        dragged.drag_top_left(20., 10.);
        assert_eq!(dragged.from_top_left(page), before, "{when}");
        dragged.land(when);
    };
    waits("a resize that is not live waits for the chrome");
    dragged.prove_the_page_follows();
    waits("even once the page is proven to follow");
    dragged.close();

    let dragged = Dragged::open(135, DOCKED);
    dragged.park();
    dragged.set_live(true);
    let page = dragged.page(FIRST);
    let before = dragged.from_top_left(page);
    dragged.drag_top_left(20., 10.);
    assert_eq!(
        dragged.from_top_left(page),
        before,
        "the first step waits, because nothing is known about the page yet"
    );
    dragged.land("the first step");
    dragged.close();
}

fn a_split_pane_leads_only_along_the_side_that_follows_the_window() {
    let dragged = Dragged::open(
        136,
        Chrome {
            shown: Shown::Split,
            ..DOCKED
        },
    );
    dragged.park();
    dragged.set_live(true);
    dragged.prove_the_page_follows();
    let panes =
        |dragged: &Dragged| [FIRST, SECOND].map(|id| dragged.from_top_left(dragged.page(id)));
    let before = panes(&dragged);
    dragged.drag_top_left(30., 10.);
    assert_eq!(
        panes(&dragged),
        before,
        "half the width is the chrome's call"
    );
    dragged.land("wider panes");
    dragged.drag_top_left(0., 25.);
    let slots = dragged.slots();
    assert_eq!(panes(&dragged), [slots[0].1, slots[1].1]);
    dragged.land("taller panes");
    dragged.close();
}

fn a_change_mid_drag_lands_at_the_size_its_own_chrome_gives() {
    let closed = Chrome {
        sidebar: 8.,
        ..DOCKED
    };
    let split = Chrome {
        shown: Shown::Split,
        ..DOCKED
    };
    let other_tab = Chrome {
        shown: Shown::Page(SECOND),
        ..DOCKED
    };
    let changes = [
        ("the sidebar closes", DOCKED, closed),
        ("the sidebar opens", closed, DOCKED),
        ("a split opens", DOCKED, split),
        ("a split closes", split, DOCKED),
        ("the tab changes", DOCKED, other_tab),
        ("the tab changes with the sidebar", closed, other_tab),
    ];
    for (id, (when, from, to)) in (140..).zip(changes) {
        for (left, up) in [(23., 11.), (-23., -11.)] {
            let dragged = Dragged::open(id, from);
            dragged.park();
            dragged.set_live(true);
            dragged.prove_the_page_follows();
            let drawn = dragged.slots();
            dragged.drag_top_left(left, up);
            dragged.chrome.set(to);
            dragged.drag_top_left(left, up);
            dragged.assert_pages_keep_to_their_openings(&drawn, when);
            dragged.land(when);
            dragged.assert_pages_keep_to_their_openings(&dragged.slots(), when);
            dragged.drag_top_left(left, up);
            dragged.land(when);
            dragged.prove_the_page_follows();
            dragged.drag_top_left(left, up);
            dragged.set_live(false);
            dragged.land(when);
            dragged.chrome.set(from);
            dragged.land(when);
            dragged.close();
        }
    }
}

fn a_drag_that_ends_with_its_frames_in_flight_lands_at_its_final_size() {
    let dragged = Dragged::open(150, DOCKED);
    let pending = {
        let window = dragged.window.clone();
        move || {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window counts its deferred presents")
        }
    };
    let settled = || run_main_queue_until(|| pending() == 0);
    dragged.window.on_request_frame(Box::new({
        let window = Rc::downgrade(&dragged.window);
        let host = dragged.host.clone();
        let chrome = dragged.chrome.clone();
        move |_| {
            if let Some(window) = window.upgrade() {
                window.draw(&scene_for(
                    chrome.get(),
                    size_of(&host),
                    window.scale_factor(),
                ));
            }
        }
    }));
    let draw = || drawn(&*dragged.window, &dragged.scene());
    assert!(draw() && settled());
    dragged.assert_landed("the window opens");
    dragged.set_live(true);
    for _ in 0..3 {
        dragged.drag_top_left(8., 8.);
        assert!(draw() && settled());
    }
    dragged.assert_landed("the first steps land");
    dragged.set_live(false);
    for direction in [1., -1.] {
        dragged.set_live(true);
        let stall = gpui_macos::stall_gpu_queue(&*dragged.window).expect("a stalled GPU queue");
        for step in 0..4 {
            dragged.drag_top_left(13. * direction, 9. * direction);
            assert_eq!(
                dragged.from_top_left(dragged.page(FIRST)),
                dragged.slots()[0].1,
                "step {step}: the page keeps up with a window whose chrome is stuck behind the GPU"
            );
            draw();
        }
        dragged.set_live(false);
        assert!(pending() > 0, "the drag ends with a frame in flight");
        stall.release();
        assert!(settled());
        assert!(run_main_queue_until(|| {
            dragged.from_top_left(dragged.opening(FIRST)) == dragged.slots()[0].1
        }));
        dragged.assert_landed("the frame in flight lands");
    }
    dragged.close();
}

const BUSY_STEPS: usize = 24;
const BUSY_STEP: Duration = Duration::from_millis(8);
const REST: Duration = Duration::from_millis(8);

fn fetch_a_queued_event(host: &AnyObject) {
    const APPLICATION_DEFINED: usize = 15;
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let number: isize = msg_send![host, windowNumber];
        let event: *mut AnyObject = msg_send![
            class!(NSEvent),
            otherEventWithType: APPLICATION_DEFINED,
            location: Point { x: 0., y: 0. },
            modifierFlags: 0usize,
            timestamp: 0f64,
            windowNumber: number,
            context: ptr::null_mut::<AnyObject>(),
            subtype: 0i16,
            data1: 0isize,
            data2: 0isize
        ];
        let _: () = msg_send![app, postEvent: event, atStart: Bool::NO];
        let until: *mut AnyObject = msg_send![class!(NSDate), distantFuture];
        let mode = ns_string(c"NSEventTrackingRunLoopMode");
        let fetched: *mut AnyObject = msg_send![
            app,
            nextEventMatchingMask: usize::MAX,
            untilDate: until,
            inMode: &*mode,
            dequeue: Bool::YES
        ];
        assert!(!fetched.is_null());
    }
}

struct Fetch {
    took: Duration,
    replies: usize,
}

impl Dragged {
    fn fetches_between_busy_steps(&self) -> Vec<Fetch> {
        let replies = Rc::new(Cell::new(0));
        let conversation = self.platform.foreground_executor().spawn({
            let replies = replies.clone();
            let other_side = self.platform.background_executor();
            async move {
                loop {
                    other_side.spawn(async {}).await;
                    replies.set(replies.get() + 1);
                }
            }
        });
        assert!(run_main_queue_until(|| replies.get() > 0));
        let fetches = (0..BUSY_STEPS)
            .map(|step| {
                objc2::rc::autoreleasepool(|_| {
                    let (started, heard) = (Instant::now(), replies.get());
                    self.drag_top_left(if step % 2 == 0 { 4. } else { -4. }, 0.);
                    while started.elapsed() < BUSY_STEP {
                        std::hint::spin_loop();
                    }
                    let asked = Instant::now();
                    fetch_a_queued_event(&self.host);
                    Fetch {
                        took: asked.elapsed(),
                        replies: replies.get() - heard,
                    }
                })
            })
            .collect();
        drop(conversation);
        fetches
    }
}

fn a_drag_that_never_idles_still_gives_the_page_time() {
    let mut dragged = Dragged::open(247, DOCKED);
    dragged.park();
    dragged.land("the page opens");
    let before = dragged.fetches_between_busy_steps();
    dragged.set_live(true);
    let beside_a_page = dragged.fetches_between_busy_steps();
    dragged.set_live(false);
    let after = dragged.fetches_between_busy_steps();
    dragged.pages.clear();
    dragged.set_live(true);
    let without_a_page = dragged.fetches_between_busy_steps();
    dragged.set_live(false);

    let rests = |fetches: &[Fetch]| fetches.iter().filter(|fetch| fetch.took >= REST).count();
    let replies = |fetches: &[Fetch]| fetches.iter().map(|fetch| fetch.replies).max().unwrap_or(0);
    let every_other_fetch_rests = |fetches: &[Fetch]| {
        fetches
            .windows(2)
            .all(|pair| pair.iter().any(|fetch| fetch.took >= REST))
    };
    for (when, fetches) in [
        ("before a drag", &before),
        ("in a drag, beside a page", &beside_a_page),
        ("after the drag", &after),
        ("in a drag, without a page", &without_a_page),
    ] {
        println!(
            "Busy steps {when}: {} of {BUSY_STEPS} fetches rest, at most {} replies in one",
            rests(fetches),
            replies(fetches)
        );
    }
    assert!(every_other_fetch_rests(&beside_a_page));
    assert!(replies(&beside_a_page) > 3);
    for unhurried in [&before, &after, &without_a_page] {
        assert!(!every_other_fetch_rests(unhurried));
    }
    dragged.close();
}

pub(super) fn run() {
    a_drag_that_never_idles_still_gives_the_page_time();
    the_page_grows_and_shrinks_with_the_window_while_the_chrome_is_late();
    a_page_that_ends_up_where_it_was_gets_its_size_back();
    only_a_live_resize_of_a_page_proven_to_follow_leads();
    a_split_pane_leads_only_along_the_side_that_follows_the_window();
    a_change_mid_drag_lands_at_the_size_its_own_chrome_gives();
    a_drag_that_ends_with_its_frames_in_flight_lands_at_its_final_size();
    println!("attached_macos: pages keep up with a live resize");
}
