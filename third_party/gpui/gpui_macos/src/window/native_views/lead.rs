use super::*;
use objc2_core_graphics::CGColor;

const SAME_LENGTH: f64 = 0.01;
const PROVEN_OVER: f64 = 36.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Axis {
    since: Option<[f64; 2]>,
    share: Option<f64>,
}

impl Axis {
    fn observe(&mut self, host: f64, page: f64) {
        let [first_host, first_page] = *self.since.get_or_insert([host, page]);
        let grown = host - first_host;
        let fits = |share: &f64| (page - first_page - share * grown).abs() < SAME_LENGTH;
        let share = match self.share {
            Some(share) => Some(share).filter(fits),
            None => [1., 0.].into_iter().find(fits),
        };
        match share {
            Some(share) if grown.abs() >= PROVEN_OVER => self.share = Some(share),
            Some(_) => {}
            None => {
                *self = Self {
                    since: Some([host, page]),
                    share: None,
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Lead {
    host: Option<[f64; 2]>,
    axes: [Axis; 2],
    ahead: bool,
}

impl Lead {
    pub(super) fn is_ahead(&self) -> bool {
        self.ahead
    }

    pub(super) fn placed(&mut self, placement: Option<&Placement>, host: [f64; 2]) {
        let Some(placement) = placement else {
            *self = Self::default();
            return;
        };
        self.host = Some(host);
        self.ahead = false;
        for (index, axis) in self.axes.iter_mut().enumerate() {
            axis.observe(host[index], placement.view[index + 2]);
        }
    }

    fn step(&mut self, placement: &Placement, host: [f64; 2]) -> Option<Placement> {
        let placed_in = self.host?;
        let [_, _, width, height] = placement.container;
        let fills =
            placement.view == [0., 0., width, height] && placement.bounds == [width, height];
        if !fills || placement.layer.is_some() || placement.alpha < 1. {
            return None;
        }
        let mut size = [width, height];
        for (index, side) in size.iter_mut().enumerate() {
            let grown = host[index] - placed_in[index];
            if grown.abs() >= SAME_LENGTH {
                *side += self.axes[index].share? * grown;
            }
        }
        let [led_width, led_height] = size;
        let view = [0., height - led_height, led_width, led_height];
        if led_width < 1. || led_height < 1. || (view == placement.view && !self.ahead) {
            return None;
        }
        self.ahead = true;
        Some(Placement { view, ..*placement })
    }
}

fn lead(container: &NSView, old_host: NSSize) -> Option<(Retained<NSView>, Placement)> {
    if container.isHidden()
        || layout_writes::in_layout_or_display_callback()
        || !container.window()?.inLiveResize()
    {
        return None;
    }
    let host = unsafe { container.superview() }?;
    let size = host.bounds().size;
    let gpui_view = host
        .subviews()
        .iter()
        .find(|sibling| sibling.isKindOfClass(class!(GPUIView)))?;
    if size == old_host || ![old_host, size].contains(&gpui_view.frame().size) {
        return None;
    }
    let state = unsafe { window_state_if_set(&gpui_view) }?;
    let mut lock = state.try_lock()?;
    let attached = lock
        .native_views
        .views
        .iter_mut()
        .find(|attached| ptr::eq(&*attached.container, container))?;
    let steady = !attached.warming
        && attached.warp.wanted.is_none()
        && attached.warp.shown.is_none()
        && attached.is_in_container();
    let placement = attached.placement.filter(|_| steady)?;
    let led = attached.lead.step(&placement, [size.width, size.height])?;
    let frame = container.frame();
    let container = [
        frame.origin.x,
        frame.origin.y,
        frame.size.width,
        frame.size.height,
    ];
    Some((attached.view.clone(), Placement { container, ..led }))
}

fn fill_like_page(container: &NSView, page: &NSView) {
    let Some(widget) = fit_render_widget_layers(page).into_iter().next() else {
        return;
    };
    let color: *const CGColor = unsafe { msg_send![&*widget, backgroundColor] };
    let layer: Option<Retained<AnyObject>> = unsafe { msg_send![container, layer] };
    if let (Some(layer), Some(shown)) = (layer, unsafe { color.as_ref() })
        && CGColor::alpha(Some(shown)) >= 1.
    {
        let _: () = unsafe { msg_send![&*layer, setBackgroundColor: color] };
    }
}

pub(super) extern "C-unwind" fn resized_with_host(container: &NSView, _: Sel, old_host: NSSize) {
    let _: () = unsafe {
        msg_send![super(container, class!(NSView)), resizeWithOldSuperviewSize: old_host]
    };
    let Some((page, led)) = lead(container, old_host) else {
        return;
    };
    with_disabled_actions(|| {
        let [_, _, width, height] = led.container;
        if led.view[2] < width || led.view[3] < height {
            fill_like_page(container, &page);
        }
        place_in_window(&page, container, &led, container.window().as_deref(), false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filling(x: f64, y: f64, width: f64, height: f64) -> Placement {
        Placement {
            container: [x, y, width, height],
            bounds: [width, height],
            view: [0., 0., width, height],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        }
    }

    fn page_in([width, height]: [f64; 2]) -> Placement {
        filling(200., 8., width - 208., height - 58.)
    }

    fn proven(page: impl Fn([f64; 2]) -> Placement) -> Lead {
        let mut lead = Lead::default();
        for host in [[876., 670.], [893., 692.], [912., 711.]] {
            lead.placed(Some(&page(host)), host);
        }
        lead
    }

    fn led_size(lead: &mut Lead, placement: &Placement, host: [f64; 2]) -> Option<[f64; 2]> {
        let led = lead.step(placement, host)?;
        assert_eq!(led.container, placement.container);
        assert_eq!(led.view[0], 0.);
        assert_eq!(
            led.view[1] + led.view[3],
            placement.view[3],
            "the page's top edge stays at its container's"
        );
        Some([led.view[2], led.view[3]])
    }

    #[test]
    fn a_page_leads_once_its_layouts_prove_it_follows_the_window() {
        let mut lead = Lead::default();
        let first = [900., 700.];
        assert_eq!(led_size(&mut lead, &page_in(first), [950., 750.]), None);
        lead.placed(Some(&page_in(first)), first);
        assert_eq!(led_size(&mut lead, &page_in(first), [950., 750.]), None);
        let near = [935., 735.];
        lead.placed(Some(&page_in(near)), near);
        assert_eq!(
            led_size(&mut lead, &page_in(near), [950., 750.]),
            None,
            "a few points are no proof"
        );
        let far = [936., 736.];
        lead.placed(Some(&page_in(far)), far);
        for host in [[950., 750.], [700., 500.], [2000., 1400.], far] {
            let expected = page_in(host).bounds;
            assert_eq!(led_size(&mut lead, &page_in(far), host), Some(expected));
            assert!(lead.is_ahead());
        }
        lead.placed(Some(&page_in(far)), far);
        assert!(!lead.is_ahead());
        assert_eq!(led_size(&mut lead, &page_in(far), far), None);
    }

    #[test]
    fn a_split_pane_never_leads_along_the_split_even_where_rounding_hides_its_share() {
        let last_of_two = |width: f64, share: f64| width - (width * (1. - share)).round();
        let middle_of_three = |width: f64, share: f64| {
            let [left, right] = [(1. - share) / 2., (1. + share) / 2.];
            (width * right).round() - (width * left).round()
        };
        let cuts: [(&dyn Fn(f64, f64) -> f64, &[f64]); 2] = [
            (&last_of_two, &[0.2, 0.5, 0.8, 0.9, 0.95, 1. - 220. / 7680.]),
            (&middle_of_three, &[0.3, 0.6, 0.9, 1. - 440. / 7680.]),
        ];
        for (cut, share) in cuts
            .iter()
            .flat_map(|(cut, shares)| shares.iter().map(move |share| (cut, *share)))
        {
            for step in [1., 2., 3., 7.] {
                let pane = |[width, height]: [f64; 2]| {
                    filling(200., 8., cut(width - 208., share), height - 58.)
                };
                let mut lead = Lead::default();
                let mut host = [900., 700.];
                for _ in 0..400 {
                    lead.placed(Some(&pane(host)), host);
                    let next = [host[0] + step, host[1] + 1.];
                    assert_eq!(
                        led_size(&mut lead, &pane(host), next),
                        None,
                        "{share} of the window, {step} points at a time, at {host:?}"
                    );
                    host = next;
                }
                let taller = [host[0], host[1] + 40.];
                lead.placed(Some(&pane(host)), host);
                assert_eq!(
                    led_size(&mut lead, &pane(host), taller),
                    Some(pane(taller).bounds)
                );
            }
        }
    }

    #[test]
    fn a_panel_of_fixed_width_leads_only_in_height() {
        let panel = |[_, height]: [f64; 2]| filling(200., 8., 320., height - 58.);
        let mut lead = proven(panel);
        let last = [912., 711.];
        assert_eq!(led_size(&mut lead, &panel(last), [990., 711.]), None);
        assert!(!lead.is_ahead());
        assert_eq!(
            led_size(&mut lead, &panel(last), [990., 780.]),
            Some([320., 722.])
        );
    }

    #[test]
    fn a_size_the_window_did_not_cause_ends_the_lead_until_it_is_proven_again() {
        let beside = |sidebar: f64| {
            move |[width, height]: [f64; 2]| {
                filling(sidebar, 8., width - sidebar - 8., height - 58.)
            }
        };
        let last = [912., 711.];
        for wide in [last, [920., 711.]] {
            let mut lead = proven(beside(200.));
            lead.placed(Some(&beside(60.)(wide)), wide);
            let next = [wide[0] + 5., 711.];
            assert_eq!(led_size(&mut lead, &beside(60.)(wide), next), None);
            let later = [wide[0] + 36., 711.];
            lead.placed(Some(&beside(60.)(later)), later);
            assert_eq!(
                led_size(&mut lead, &beside(60.)(later), [1000., 711.]),
                Some(beside(60.)([1000., 711.]).bounds)
            );
        }
        let mut lead = proven(beside(200.));
        lead.placed(None, last);
        lead.placed(Some(&beside(200.)(last)), last);
        assert_eq!(
            led_size(&mut lead, &beside(200.)(last), [990., 711.]),
            None,
            "a page shown again proves itself again"
        );
    }

    #[test]
    fn a_page_that_is_clipped_scaled_or_faded_waits_for_its_layout() {
        let last = [912., 711.];
        let page = page_in(last);
        let next = [990., 780.];
        assert!(proven(page_in).step(&page, next).is_some());
        let scale = LayerScale {
            scale: [0.9; 2],
            center: [350., 300.],
            clip: page.view,
        };
        for (case, placement) in [
            (
                "clipped",
                Placement {
                    view: [0., -40., page.bounds[0], page.bounds[1] + 40.],
                    ..page
                },
            ),
            (
                "scaled",
                Placement {
                    bounds: [page.bounds[0] * 2., page.bounds[1] * 2.],
                    ..page
                },
            ),
            (
                "scaled by its layer",
                Placement {
                    layer: Some(scale),
                    ..page
                },
            ),
            ("faded", Placement { alpha: 0.5, ..page }),
        ] {
            assert!(proven(page_in).step(&placement, next).is_none(), "{case}");
        }
        assert!(
            proven(page_in).step(&page, [150., 780.]).is_none(),
            "a window too small for the page leaves it to the layout"
        );
    }
}
