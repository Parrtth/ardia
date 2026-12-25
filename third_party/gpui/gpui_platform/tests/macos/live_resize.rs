use super::*;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_nanos(8_333_333);
const STEPS: usize = 24;
const PICTURE_EVERY: usize = 12;
const SHORTEST_GPU_WAIT: Duration = Duration::from_millis(16);
const FORGETS_GPU_WAIT: Duration = Duration::from_millis(60);
const NEARLY_TOO_SLOW: Duration = Duration::from_millis(45);
const LONGEST_STALL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Chrome {
    Titled,
    Untitled,
    Fading,
}

#[derive(Clone, Copy)]
struct Pace {
    name: &'static str,
    apart: Duration,
    main_thread_work: Duration,
    gpu_delay: Duration,
}

const SMOOTH: Pace = Pace {
    name: "120 Hz",
    apart: REFRESH,
    main_thread_work: Duration::ZERO,
    gpu_delay: Duration::ZERO,
};

const PACES: [Pace; 5] = [
    SMOOTH,
    Pace {
        name: "60 Hz",
        apart: Duration::from_nanos(16_666_667),
        ..SMOOTH
    },
    Pace {
        name: "a run loop that never idles",
        apart: Duration::ZERO,
        ..SMOOTH
    },
    Pace {
        name: "7 ms of main-thread work a step",
        main_thread_work: Duration::from_millis(7),
        ..SMOOTH
    },
    Pace {
        name: "a GPU slower than the steps",
        gpu_delay: Duration::from_millis(12),
        ..SMOOTH
    },
];

#[derive(Clone, Copy, Debug)]
struct Step {
    shown: bool,
    picture: Option<(usize, usize)>,
    frames: usize,
    main_thread: Duration,
}

struct Dragged {
    window: Rc<dyn PlatformWindow>,
    ns_window: *mut AnyObject,
    layer: *mut AnyObject,
    draws: Rc<Cell<bool>>,
    frames: Rc<Cell<usize>>,
    frame_work: Rc<Cell<Duration>>,
}

fn chrome_scene(window: &dyn PlatformWindow, chrome: Chrome) -> Scene {
    let scale = window.scale_factor();
    let content = window.content_size();
    let (width, height) = (
        content.width.as_f32() * scale,
        content.height.as_f32() * scale,
    );
    let mut scene = Scene::default();
    if chrome != Chrome::Untitled {
        scene.traffic_lights = Some((point(px(18.), px(26.)), 1.));
    }
    scene.insert_primitive(solid_quad(scaled(0., 0., width, height), gpui::blue()));
    for row in 0..200 {
        let y = row as f32 * 12. % height;
        scene.insert_primitive(solid_quad(scaled(8., y, 180., 10.), gpui::green()));
    }
    let corner = 24. * scale;
    scene.insert_primitive(solid_quad(
        scaled(width - corner, height - corner, corner, corner),
        gpui::red(),
    ));
    if chrome == Chrome::Fading {
        scene.push_group(0.5);
        scene.insert_visual_effect(VisualEffectRegion {
            content_mask: scaled(0., 0., width, height),
            ..opaque_band(scaled(40., 40., width / 2., height - 120.), 1.)
        });
        scene.insert_primitive(solid_quad(scaled(60., 60., 160., 16.), gpui::black()));
        scene.pop_group();
    }
    scene.finish();
    scene
}

fn pictures(steps: &[Step]) -> usize {
    1 + steps
        .windows(2)
        .filter(|pair| pair[0].picture != pair[1].picture)
        .count()
}

fn surface_pixels(layer: *mut AnyObject) -> Option<(usize, usize)> {
    let contents = layer_contents(layer);
    if contents.is_null() {
        return None;
    }
    unsafe {
        let surface: Bool = msg_send![contents, isKindOfClass: class!(IOSurface)];
        surface.as_bool().then(|| {
            let width: isize = msg_send![contents, width];
            let height: isize = msg_send![contents, height];
            (width as usize, height as usize)
        })
    }
}

impl Dragged {
    fn new(window: Rc<dyn PlatformWindow>, ns_window: *mut AnyObject, chrome: Chrome) -> Self {
        let draws = Rc::new(Cell::new(true));
        let frames = Rc::new(Cell::new(0));
        let frame_work = Rc::new(Cell::new(Duration::ZERO));
        window.on_resize(Box::new(|_, _| {}));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let (draws, frames, frame_work) = (draws.clone(), frames.clone(), frame_work.clone());
            move |_| {
                if let Some(window) = window.upgrade()
                    && draws.get()
                {
                    let started = Instant::now();
                    while started.elapsed() < frame_work.get() {
                        std::hint::spin_loop();
                    }
                    frames.set(frames.get() + 1);
                    window.draw(&chrome_scene(&*window, chrome));
                }
            }
        }));
        let layer = metal_layer(&*window);
        Self {
            window,
            ns_window,
            layer,
            draws,
            frames,
            frame_work,
        }
    }

    fn open(id: u64, chrome: Chrome) -> Self {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.bounds = Bounds::new(point(px(0.), px(0.)), size(px(1200.), px(800.)));
        if chrome != Chrome::Untitled {
            params.titlebar = Some(gpui::TitlebarOptions {
                appears_transparent: true,
                traffic_light_position: Some(point(px(18.), px(26.))),
                ..Default::default()
            });
        }
        let window: Rc<dyn PlatformWindow> = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(id)).into(),
                params,
            )
            .expect("a resizable window")
            .into();
        let ns_window = gpui_ns_window(&*window);
        let dragged = Self::new(window, ns_window, chrome);
        assert!(drawn(
            &*dragged.window,
            &chrome_scene(&*dragged.window, chrome)
        ));
        run_main_queue(0.02);
        assert!(run_main_queue_until(|| dragged
            .renderer("deferred_presents_pending")
            == 0));
        dragged
    }

    fn renderer(&self, key: &str) -> u64 {
        self.window.debug_state()["renderer"][key]
            .as_u64()
            .unwrap_or_else(|| panic!("the window reports {key}"))
    }

    fn view_pixels(&self) -> (usize, usize) {
        let scale = self.window.scale_factor();
        let content = self.window.content_size();
        (
            (content.width.as_f32() * scale) as usize,
            (content.height.as_f32() * scale) as usize,
        )
    }

    fn shows_its_size(&self) -> bool {
        surface_pixels(self.layer) == Some(self.view_pixels())
    }

    fn group_pixels(&self) -> Option<(usize, usize)> {
        let content: *mut AnyObject = unsafe { msg_send![self.ns_window, contentView] };
        let group = subviews(content)
            .into_iter()
            .find(|view| class_name(*view) == "GPUICompositedGroupView")?;
        let overlay = subviews(group)
            .into_iter()
            .find(|view| class_name(*view) == "GPUICompositedContentView")?;
        let layer: *mut AnyObject = unsafe { msg_send![overlay, layer] };
        let shown: Rect = unsafe { msg_send![layer, contentsRect] };
        let (width, height) = surface_pixels(layer)?;
        Some((
            (width as f64 * shown.width).round() as usize,
            (height as f64 * shown.height).round() as usize,
        ))
    }

    fn picture_reaches_the_corner(&self) -> bool {
        let (root, bounds): (*mut AnyObject, Rect) = unsafe {
            let content: *mut AnyObject = msg_send![self.ns_window, contentView];
            let parent: *mut AnyObject = msg_send![content, superview];
            (msg_send![parent, layer], msg_send![content, bounds])
        };
        let (width, height) = (bounds.width as usize, bounds.height as usize);
        let picture = composite_layer_tree(mirror_layer_tree(root), width, height);
        [3, height - 4].into_iter().any(|row| {
            let [red, green, blue, _] = picture.at(width - 4, row);
            red > 0.8 && green < 0.2 && blue < 0.2
        })
    }

    fn set_live(&self, live: bool) {
        unsafe {
            if live {
                let _: () = msg_send![self.ns_window, _startLiveResize];
            } else {
                let _: () = msg_send![self.ns_window, _endLiveResize];
            }
            let now: Bool = msg_send![self.ns_window, inLiveResize];
            assert_eq!(now.as_bool(), live);
        }
    }

    fn step(&self, dx: f64, dy: f64) -> Step {
        let frame: Rect = unsafe { msg_send![self.ns_window, frame] };
        let moved = Rect {
            x: frame.x - dx,
            y: frame.y,
            width: frame.width + dx,
            height: frame.height + dy,
        };
        let frames = self.frames.get();
        let started = Instant::now();
        unsafe {
            let _: () = msg_send![self.ns_window, setFrame: moved, display: Bool::YES];
        }
        Step {
            main_thread: started.elapsed(),
            shown: self.shows_its_size(),
            picture: surface_pixels(self.layer),
            frames: self.frames.get() - frames,
        }
    }

    fn drag(&self, pace: Pace, mut after_step: impl FnMut(usize, Step)) -> Vec<Step> {
        self.frame_work.set(pace.main_thread_work);
        self.set_live(true);
        let mut next = Instant::now();
        let steps = (0..STEPS)
            .map(|index| {
                if !pace.gpu_delay.is_zero() {
                    let stall =
                        gpui_macos::stall_gpu_queue(&*self.window).expect("a stalled GPU queue");
                    std::thread::spawn(move || {
                        std::thread::sleep(pace.gpu_delay);
                        stall.release();
                    });
                }
                let step = objc2::rc::autoreleasepool(|_| {
                    if index < STEPS / 2 {
                        self.step(5., 3.)
                    } else {
                        self.step(-5., -2.)
                    }
                });
                after_step(index, step);
                next = (next + pace.apart).max(Instant::now());
                run_main_queue(next.duration_since(Instant::now()).as_secs_f64());
                step
            })
            .collect();
        self.set_live(false);
        steps
    }

    fn check(&self, name: &str, steps: &[Step]) {
        let missed = steps.iter().filter(|step| !step.shown).count();
        let dropped = self.renderer("deferred_presents_superseded");
        let mut waits = steps
            .iter()
            .map(|step| step.main_thread)
            .collect::<Vec<_>>();
        waits.sort();
        let at = |share: f64| waits[((waits.len() - 1) as f64 * share) as usize];
        println!(
            "Live resize, {name}: {}/{} steps shown with the window, {dropped} frames dropped, main thread p50 {:?} p95 {:?} max {:?}",
            steps.len() - missed,
            steps.len(),
            at(0.5),
            at(0.95),
            at(1.),
        );
        let mut behind = false;
        for (index, step) in steps.iter().enumerate() {
            assert!(
                step.shown || behind || step.main_thread >= SHORTEST_GPU_WAIT,
                "{name}: step {index} left the chrome at its old size: {step:?}, {}",
                self.window.debug_state()["renderer"]
            );
            assert!(
                step.frames == 1 || (behind && step.frames == 0),
                "{name}: step {index} drew {step:?}"
            );
            assert!(
                step.main_thread < LONGEST_STALL,
                "{name}: step {index} held the main thread: {step:?}"
            );
            behind = !step.shown || step.main_thread >= NEARLY_TOO_SLOW;
        }
        assert!(
            dropped <= missed as u64,
            "{name}: {dropped} finished frames were dropped, {missed} steps missed"
        );
        assert!(
            pictures(steps) > 1,
            "{name}: the chrome never moved: {steps:?}"
        );
        assert!(
            run_main_queue_until(
                || self.shows_its_size() && self.renderer("deferred_presents_pending") == 0
            ),
            "{name}: the chrome never reached the window's last size"
        );
    }
}

fn a_drag_needs_no_drawable_from_the_layer() {
    let dragged = Dragged::open(150, Chrome::Titled);
    let hold = gpui_macos::hold_drawable_fetches(&*dragged.window).expect("hold the fetches");
    let steps = dragged.drag(SMOOTH, |_, _| {});
    dragged.check("no drawable to be had", &steps);
    drop(hold);
}

fn every_step_shows_the_chrome_at_the_windows_new_size() {
    let mut id = 151;
    for chrome in [Chrome::Titled, Chrome::Untitled, Chrome::Fading] {
        for pace in PACES {
            let dragged = Dragged::open(id, chrome);
            id += 1;
            let steps = dragged.drag(pace, |index, step| {
                if !step.shown {
                    return;
                }
                if chrome == Chrome::Fading {
                    let (width, height) = dragged.view_pixels();
                    let (group_width, group_height) =
                        dragged.group_pixels().expect("the fading group is shown");
                    assert!(
                        group_width.abs_diff(width / 2) <= 1 && group_height == height - 120,
                        "step {index}: the group is {group_width}x{group_height} in a {width}x{height} window"
                    );
                }
                if index % PICTURE_EVERY == 0 {
                    assert!(
                        dragged.picture_reaches_the_corner(),
                        "step {index}: the picture stops short of the window's corner"
                    );
                }
            });
            dragged.check(&format!("{chrome:?}, {}", pace.name), &steps);
        }
    }
}

fn a_resize_outside_a_drag_ignores_a_drawable_of_the_old_size() {
    let dragged = Dragged::open(170, Chrome::Titled);
    let hold = gpui_macos::hold_drawable_fetches(&*dragged.window).expect("hold the fetches");
    assert!(
        !dragged
            .window
            .draw(&chrome_scene(&*dragged.window, Chrome::Titled))
    );
    assert_eq!(
        dragged.window.debug_state()["renderer"]["drawable_acquisition_pending"],
        true
    );
    let steps = (0..STEPS)
        .map(|index| dragged.step(if index % 2 == 0 { 40. } else { -40. }, 0.))
        .collect::<Vec<_>>();
    dragged.check("set by the program", &steps);
    drop(hold);
    assert!(drawn(
        &*dragged.window,
        &chrome_scene(&*dragged.window, Chrome::Titled)
    ));
    gpui_macos::wait_for_last_frame(&*dragged.window).expect("the last frame renders");
}

fn a_slow_gpu_still_moves_the_chrome() {
    for (id, gpu_delay) in [(175, 40), (176, 70)] {
        let name = format!("a GPU that takes {gpu_delay} ms a frame");
        let dragged = Dragged::open(id, Chrome::Titled);
        let pace = Pace {
            name: "60 Hz",
            apart: REFRESH * 2,
            gpu_delay: Duration::from_millis(gpu_delay),
            ..SMOOTH
        };
        let steps = dragged.drag(pace, |_, _| {});
        dragged.check(&name, &steps);
        assert!(
            pictures(&steps) > 2,
            "{name}: the chrome barely moved: {steps:?}"
        );
    }
}

fn a_stalled_gpu_holds_one_step_and_the_next_shows_it_late() {
    let dragged = Dragged::open(171, Chrome::Titled);
    let before = surface_pixels(dragged.layer);
    let stall = gpui_macos::stall_gpu_queue(&*dragged.window).expect("a stalled GPU queue");
    dragged.set_live(true);
    let held = dragged.step(5., 3.);
    let late = Some(dragged.view_pixels());
    assert!(!held.shown && held.frames == 1, "{held:?}");
    assert!(held.main_thread < LONGEST_STALL, "{held:?}");
    for _ in 0..6 {
        let step = dragged.step(5., 3.);
        assert!(!step.shown && step.frames == 0, "{step:?}");
        assert!(step.main_thread < LONGEST_STALL, "{step:?}");
    }
    std::thread::sleep(FORGETS_GPU_WAIT);
    stall.release();
    let step_until = |done: &dyn Fn(&Step) -> bool| {
        let give_up = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < give_up, "the chrome never caught up");
            std::thread::sleep(Duration::from_millis(5));
            let step = dragged.step(5., 3.);
            if done(&step) {
                return step;
            }
        }
    };
    assert_eq!(step_until(&|step| step.picture != before).picture, late);
    step_until(&|step| step.shown);
    dragged.set_live(false);
    assert!(run_main_queue_until(|| dragged.shows_its_size()));
}

fn a_drag_that_ends_on_a_stalled_gpu_shows_the_last_size_once_it_runs() {
    let dragged = Dragged::open(177, Chrome::Titled);
    let stall = gpui_macos::stall_gpu_queue(&*dragged.window).expect("a stalled GPU queue");
    dragged.set_live(true);
    let steps = (0..6).map(|_| dragged.step(5., 3.)).collect::<Vec<_>>();
    dragged.set_live(false);
    println!("Live resize, a stalled GPU: {steps:?}");
    assert_eq!(steps.iter().map(|step| step.frames).sum::<usize>(), 1);
    stall.release();
    assert!(run_main_queue_until(
        || dragged.shows_its_size() && dragged.renderer("deferred_presents_pending") == 0
    ));
}

fn a_window_that_restarts_on_a_stalled_gpu_draws_its_next_step() {
    let platform = MacPlatform::new_attached();
    let host = display_link_host();
    let (window, _) = open_hosted(&platform, 178, &host, None);
    set_host_visible(&host, true);
    let ns_window = Retained::as_ptr(&host).cast_mut();
    let dragged = Dragged::new(window.into(), ns_window, Chrome::Titled);
    let stall = gpui_macos::stall_gpu_queue(&*dragged.window).expect("a stalled GPU queue");
    dragged.set_live(true);
    assert_eq!(dragged.step(5., 3.).frames, 1);
    assert_eq!(dragged.step(5., 3.).frames, 0);
    assert!(dragged.window.recover_frame_source());
    assert_eq!(
        dragged.step(5., 3.).frames,
        1,
        "a restarted window still waits for the GPU that stalled it"
    );
    stall.release();
    dragged.set_live(false);
    assert!(run_main_queue_until(|| dragged.shows_its_size()));
    set_host_visible(&host, false);
    let _: () = unsafe { msg_send![&*host, close] };
}

fn a_late_step_brings_a_renewed_layer_into_view() {
    let platform = MacPlatform::new_attached();
    let host = display_link_host();
    let (window, _) = open_hosted(&platform, 179, &host, None);
    set_host_visible(&host, true);
    let ns_window = Retained::as_ptr(&host).cast_mut();
    let mut dragged = Dragged::new(window.into(), ns_window, Chrome::Titled);
    let state = dragged.window.debug_state();
    if state["frame_source"]["kind"] == "CAMetalDisplayLink"
        && state["present_mode"]["direct_present"] == true
    {
        for _ in 0..3 {
            assert!(dragged.window.recover_frame_source());
        }
        let stall = gpui_macos::stall_gpu_queue(&*dragged.window).expect("a stalled GPU queue");
        dragged.set_live(true);
        assert_eq!(dragged.step(5., 3.).frames, 1);
        let late = Some(dragged.view_pixels());
        assert_eq!(dragged.step(5., 3.).frames, 0);
        assert_eq!(
            metal_layer(&*dragged.window),
            dragged.layer,
            "the old picture stays until the new layer has one"
        );
        dragged.draws.set(false);
        stall.release();
        assert!(
            run_main_queue_until(|| metal_layer(&*dragged.window) != dragged.layer),
            "the late step went into a layer nobody sees: {}",
            dragged.window.debug_state()
        );
        dragged.layer = metal_layer(&*dragged.window);
        assert_eq!(surface_pixels(dragged.layer), late);
        dragged.draws.set(true);
        dragged.set_live(false);
        assert!(run_main_queue_until(|| dragged.shows_its_size()));
    }
    set_host_visible(&host, false);
    let _: () = unsafe { msg_send![&*host, close] };
}

fn the_end_of_a_drag_draws_a_step_that_never_was() {
    let dragged = Dragged::open(172, Chrome::Titled);
    dragged.set_live(true);
    dragged.step(5., 3.);
    dragged.draws.set(false);
    assert!(!dragged.step(5., 3.).shown);
    dragged.draws.set(true);
    let ended = Instant::now();
    dragged.set_live(false);
    assert!(
        dragged.shows_its_size() || ended.elapsed() >= SHORTEST_GPU_WAIT,
        "the drag ended on the size before last"
    );
    assert!(run_main_queue_until(|| dragged.shows_its_size()));
}

fn a_drag_that_starts_under_a_display_link_shows_its_first_step() {
    let platform = MacPlatform::new_attached();
    let host = display_link_host();
    let (window, _) = open_hosted(&platform, 173, &host, None);
    let window: Rc<dyn PlatformWindow> = window.into();
    set_host_visible(&host, true);
    if window.debug_state()["frame_source"]["kind"] == "CAMetalDisplayLink" {
        for _ in 0..3 {
            start_link_burst(&*window);
            let ns_window = Retained::as_ptr(&host).cast_mut();
            let dragged = Dragged::new(window.clone(), ns_window, Chrome::Titled);
            dragged.set_live(true);
            let step = dragged.step(5., 3.);
            assert!(
                step.shown || step.main_thread >= SHORTEST_GPU_WAIT,
                "{step:?}, {}",
                window.debug_state()
            );
            dragged.set_live(false);
        }
        gpui_macos::wait_for_last_frame(&*window).expect("the last frame renders");
    }
    set_host_visible(&host, false);
    let _: () = unsafe { msg_send![&*host, close] };
}

fn a_hidden_window_resizes_without_a_surface() {
    let platform = MacPlatform::new_attached();
    let host = display_link_host();
    let (window, _) = open_hosted(&platform, 174, &host, None);
    let window: Rc<dyn PlatformWindow> = window.into();
    let ns_window = Retained::as_ptr(&host).cast_mut();
    let dragged = Dragged::new(window, ns_window, Chrome::Titled);
    set_host_visible(&host, false);
    let before = layer_contents(dragged.layer);
    for _ in 0..4 {
        dragged.step(40., 24.);
        run_main_queue(0.01);
    }
    let state = dragged.window.debug_state();
    let drawable_size = &state["renderer"]["layer"]["drawable_size"];
    assert_eq!(
        (drawable_size[0].as_f64(), drawable_size[1].as_f64()),
        (Some(1.), Some(1.)),
        "{state}"
    );
    assert_eq!(layer_contents(dragged.layer), before, "{state}");
    let _: () = unsafe { msg_send![&*host, close] };
}

fn draws_resize_steps_into_surfaces() -> bool {
    const APPLE_GPU_FAMILY_1: isize = 1001;
    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
    }
    unsafe {
        let device: Retained<AnyObject> =
            Retained::from_raw(MTLCreateSystemDefaultDevice()).expect("a Metal device");
        msg_send![&*device, supportsFamily: APPLE_GPU_FAMILY_1]
    }
}

pub(super) fn run() {
    if !draws_resize_steps_into_surfaces() {
        println!("Live resize keeps the layer's drawables on this GPU, nothing to check");
        return;
    }
    a_drag_needs_no_drawable_from_the_layer();
    every_step_shows_the_chrome_at_the_windows_new_size();
    a_resize_outside_a_drag_ignores_a_drawable_of_the_old_size();
    a_slow_gpu_still_moves_the_chrome();
    a_stalled_gpu_holds_one_step_and_the_next_shows_it_late();
    a_drag_that_ends_on_a_stalled_gpu_shows_the_last_size_once_it_runs();
    a_window_that_restarts_on_a_stalled_gpu_draws_its_next_step();
    a_late_step_brings_a_renewed_layer_into_view();
    the_end_of_a_drag_draws_a_step_that_never_was();
    a_drag_that_starts_under_a_display_link_shows_its_first_step();
    a_hidden_window_resizes_without_a_surface();
    println!("Live resize presents every step");
}
