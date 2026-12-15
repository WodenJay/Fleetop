use crate::ui::palette;
use gpui_kit::{
    Bounds, IntoElement, PathBuilder, Pixels, Styled, Window, canvas, fill, point, px, rgb, rgba,
    size,
};

fn runs(samples: &[Option<f32>]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < samples.len() && samples[i].is_none() {
            i += 1;
        }
        let start = i;
        while i < samples.len() && samples[i].is_some() {
            i += 1;
        }
        (start < i).then_some(start..i)
    })
}

pub(in crate::ui) fn chart(
    values: &[Option<f32>],
    memory: Option<&[Option<f32>]>,
    color: u32,
) -> impl IntoElement {
    let values = values.to_vec();
    let memory = memory.map(<[_]>::to_vec);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let p = palette(cx);
            if memory.is_some() {
                for level in [0.25, 0.5, 0.75] {
                    let origin = bounds.origin + point(px(0.), bounds.size.height * level);
                    window.paint_quad(fill(
                        Bounds::new(origin, size(bounds.size.width, px(1.))),
                        rgb(p.line),
                    ));
                }
            }
            series(&values, bounds, color, false, window);
            if let Some(memory) = memory {
                series(&memory, bounds, p.secondary, true, window);
            }
        },
    )
    .size_full()
}

fn series(
    samples: &[Option<f32>],
    bounds: Bounds<Pixels>,
    color: u32,
    dashed: bool,
    window: &mut Window,
) {
    let base = bounds.bottom() - px(2.);
    let step = (bounds.size.width - px(4.)) / (samples.len().max(60) - 1) as f32;
    let at = |i: usize| {
        point(
            bounds.right() - px(2.) - step * (samples.len() - 1 - i) as f32,
            base - (bounds.size.height - px(4.)) * (samples[i].unwrap().clamp(0., 100.) / 100.),
        )
    };
    for run in runs(samples) {
        let first = at(run.start);
        let last = at(run.end - 1);
        if run.len() == 1 {
            window.paint_quad(fill(
                Bounds::new(first - point(px(1.), px(1.)), size(px(2.), px(2.))),
                rgb(color),
            ));
            continue;
        }
        let mut line = if dashed {
            PathBuilder::stroke(px(1.4)).dash_array(&[px(3.), px(3.)])
        } else {
            PathBuilder::stroke(px(1.7))
        };
        let mut area = PathBuilder::fill();
        area.move_to(point(first.x, base));
        area.line_to(first);
        line.move_to(first);
        for i in run.skip(1) {
            let point = at(i);
            if !dashed {
                area.line_to(point);
            }
            line.line_to(point);
        }
        if !dashed {
            area.line_to(point(last.x, base));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, rgba(color << 8 | 0x32));
            }
        }
        if let Ok(path) = line.build() {
            window.paint_path(path, rgb(color));
        }
    }
}

#[test]
fn missing_samples_leave_gaps_at_their_original_times() {
    let samples = [Some(9.), Some(0.), None, None, Some(45.)];
    assert_eq!(runs(&samples).collect::<Vec<_>>(), [0..2, 4..5]);
}
