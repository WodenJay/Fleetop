use crate::{model::Sample, ui::palette};
use gpui_kit::{
    Bounds, IntoElement, PathBuilder, Pixels, Styled, Window, canvas, fill, point, px, rgb, rgba,
    size,
};

fn runs(samples: &[Sample]) -> impl Iterator<Item = &[Sample]> {
    samples
        .split(|s| s.value.is_none())
        .filter(|run| !run.is_empty())
}

fn age_fraction(sample: &Sample, latest: &Sample) -> f32 {
    (latest.at - sample.at).as_seconds_f32() / Sample::WINDOW.as_seconds_f32()
}

pub(in crate::ui) fn chart(
    values: &[Sample],
    memory: Option<&[Sample]>,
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
    samples: &[Sample],
    bounds: Bounds<Pixels>,
    color: u32,
    dashed: bool,
    window: &mut Window,
) {
    let base = bounds.bottom() - px(2.);
    let Some(latest) = samples.last() else { return };
    let at = |sample: &Sample| {
        point(
            bounds.right() - px(2.) - (bounds.size.width - px(4.)) * age_fraction(sample, latest),
            base - (bounds.size.height - px(4.)) * (sample.value.unwrap().clamp(0., 100.) / 100.),
        )
    };
    for run in runs(samples) {
        let first = at(&run[0]);
        let last = at(&run[run.len() - 1]);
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
        for sample in &run[1..] {
            let point = at(sample);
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
fn slow_samples_form_one_line() {
    use crate::model::{Gpu, Snapshot};
    let mut host = Snapshot::default();
    for i in 0..30 {
        host.observe(Snapshot {
            last_seen: Some(time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(i * 2)),
            cpu_percent: Some(100),
            gpus: vec![Gpu {
                utilization: Some(100),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    let samples = &host.gpus[0].utilization_history;
    for series in [samples, &host.cpu_history] {
        assert_eq!(runs(series).map(<[_]>::len).collect::<Vec<_>>(), [30]);
        assert_eq!(age_fraction(&series[0], &series[29]), 58. / 60.);
    }
}

#[test]
fn missing_samples_leave_gaps_at_their_original_times() {
    let mut host = crate::model::Snapshot::default();
    for (i, cpu_percent) in [Some(9), Some(0), None, None, Some(45)]
        .into_iter()
        .enumerate()
    {
        host.observe(crate::model::Snapshot {
            last_seen: Some(time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(i as i64)),
            cpu_percent,
            ..Default::default()
        });
    }
    let samples = &host.cpu_history;
    assert_eq!(runs(samples).map(<[_]>::len).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(age_fraction(&samples[1], &samples[4]), 3. / 60.);
}
