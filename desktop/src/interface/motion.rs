use eframe::egui::{self, Color32, Id, Rect, Response, Ui};

pub(super) fn animation_time() -> f32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };

        let mut enabled = 1_i32;
        // SPI_GETCLIENTAREAANIMATION writes a BOOL to the supplied pointer.
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            )
        };
        if result != 0 && enabled == 0 {
            return 0.0;
        }
    }
    0.16
}

pub(super) fn transition(ui: &Ui, id: Id, active: bool, seconds: f32) -> f32 {
    if ui.style().animation_time == 0.0 {
        return u8::from(active) as f32;
    }
    let t = ui.ctx().animate_bool_with_time(id, active, seconds);
    t * t * (3.0 - 2.0 * t)
}

pub(super) struct Feedback {
    pub hover: f32,
    pub press: f32,
}

impl Feedback {
    pub fn color(&self, normal: Color32, hover: Color32, pressed: Color32) -> Color32 {
        normal
            .lerp_to_gamma(hover, self.hover)
            .lerp_to_gamma(pressed, self.press)
    }
}

pub(super) fn feedback(ui: &Ui, response: &Response, active: bool) -> Feedback {
    let enabled = response.enabled();
    Feedback {
        hover: transition(
            ui,
            response.id.with("hover"),
            enabled && (response.hovered() || active),
            0.13,
        ),
        press: transition(
            ui,
            response.id.with("press"),
            enabled && response.is_pointer_button_down_on(),
            0.08,
        ),
    }
}

#[derive(Clone, Copy)]
struct SlidingRect {
    from: Rect,
    target: Rect,
    started: f64,
}

pub(super) fn slide(ui: &Ui, id: Id, target: Option<Rect>) -> Option<Rect> {
    let ctx = ui.ctx();
    let duration = if ui.style().animation_time > 0.0 {
        0.22
    } else {
        0.0
    };
    let Some(target) = target else {
        ctx.data_mut(|data| data.remove::<SlidingRect>(id));
        return None;
    };
    if duration == 0.0 {
        return Some(target);
    }

    let time = ctx.input(|input| input.time);
    let (current, moving) = ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_insert_with(id, || SlidingRect {
            from: target,
            target,
            started: time,
        });
        let t = ((time - state.started) / duration).clamp(0.0, 1.0) as f32;
        let eased = egui::emath::easing::cubic_out(t);
        let current = Rect::from_min_max(
            state.from.min.lerp(state.target.min, eased),
            state.from.max.lerp(state.target.max, eased),
        );
        if state.target != target {
            *state = SlidingRect {
                from: current,
                target,
                started: time,
            };
        }
        (current, current != target)
    });
    if moving {
        ctx.request_repaint();
    }
    Some(current)
}
