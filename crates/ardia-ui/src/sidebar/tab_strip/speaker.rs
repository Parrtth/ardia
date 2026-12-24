use super::*;
use crate::sidebar::tab_badge_motion::{self, SpeakerFrame};
use crate::sidebar::tab_row;

pub(super) fn chip_speaker_frame(c: &Chrome, tab: &Tab) -> (SpeakerFrame, bool) {
    let mute = ardia_state::mute::mute_state(c.state, tab);
    let sound = tab.live.audible || mute.is_some();
    let speaker_frame =
        tab_badge_motion::speaker(c.window.id.as_str(), &tab.id, sound, mute.is_some());
    (speaker_frame, sound)
}

pub(super) fn inline_speaker(
    c: &Chrome,
    tab: &Tab,
    speaker_frame: SpeakerFrame,
    sound: bool,
    ink: Hsla,
    reserved: f32,
) -> gpui::Div {
    let glyph = tab_row::animated_speaker_glyph(speaker_frame, 11., ink);
    let content = if sound {
        tab_row::speaker_badge(
            c,
            tab,
            tab_row::SpeakerBadge {
                id: "strip-mute",
                size: (SPEAKER_BOX, SPEAKER_BOX),
                radius: strip_control_radius(SPEAKER_BOX),
                backing: None,
            },
            glyph,
        )
        .relative()
        .flex_none()
        .opacity(speaker_frame.presence)
        .scale(speaker_frame.scale())
        .into_any_element()
    } else {
        div()
            .flex_none()
            .size(px(SPEAKER_BOX))
            .flex()
            .items_center()
            .justify_center()
            .opacity(speaker_frame.presence)
            .scale(speaker_frame.scale())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(glyph)
            .into_any_element()
    };
    div()
        .flex_none()
        .ml(px(CHIP_LABEL_GAP * reserved))
        .w(px(SPEAKER_BOX * reserved))
        .h(px(SPEAKER_BOX))
        .when(!sound, |d| d.overflow_hidden())
        .flex()
        .items_center()
        .justify_center()
        .child(content)
        .when(speaker_frame.moving, |d| d.child(tab_row::frame_pump()))
}
