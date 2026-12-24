use gpui_kit::test::TestWindowExt;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, ElementId, Entity, ExternalPaths, FileDropEvent,
    Point, Render, ScrollDelta, TestAppContext, VisualTestContext, Window, WindowBounds, WindowOptions, point,
    px, size,
};

pub fn open<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    cx.update(gpui_kit::init);
    let opened = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1400.), px(1200.)),
                })),
                ..Default::default()
            },
            cx,
            build,
        )
    });
    cx.foreground_executor().block_test(opened).expect("open test window")
}

pub fn settle(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

pub fn advance(window: AnyWindowHandle, time: Duration, cx: &mut TestAppContext) {
    settle(window, cx);
    cx.executor().advance_clock(time);
    settle(window, cx);
}

pub fn exists(window: AnyWindowHandle, id: impl Into<ElementId>, cx: &mut TestAppContext) -> bool {
    settle(window, cx);
    let id = id.into();
    cx.update_window(window, |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

pub fn count(window: AnyWindowHandle, name: &'static str, cx: &mut TestAppContext) -> usize {
    settle(window, cx);
    cx.update_window(window, |_, window, _| {
        (0usize..)
            .take_while(|ix| window.try_find((name, *ix)).is_some())
            .count()
    })
    .unwrap()
}

pub fn click(window: AnyWindowHandle, id: impl Into<ElementId>, cx: &mut TestAppContext) {
    settle(window, cx);
    let id = id.into();
    cx.update_window(window, |_, window, cx| window.click(id, cx))
        .unwrap();
    settle(window, cx);
}

pub fn double_click(window: AnyWindowHandle, id: impl Into<ElementId>, cx: &mut TestAppContext) {
    settle(window, cx);
    let id = id.into();
    cx.update_window(window, |_, window, cx| window.double_click(id, cx))
        .unwrap();
    settle(window, cx);
}

pub fn scroll_down(
    window: AnyWindowHandle,
    id: impl Into<ElementId>,
    distance: f32,
    cx: &mut TestAppContext,
) {
    settle(window, cx);
    let id = id.into();
    let delta = ScrollDelta::Pixels(point(px(0.), px(-distance)));
    cx.update_window(window, |_, window, cx| window.scroll(id, delta, cx))
        .unwrap();
    settle(window, cx);
}

pub fn type_into(
    window: AnyWindowHandle,
    id: impl Into<ElementId>,
    text: &str,
    cx: &mut TestAppContext,
) {
    click(window, id, cx);
    cx.update_window(window, |_, window, cx| window.input(text, cx))
        .unwrap();
    settle(window, cx);
}

pub fn drop_paths(window: AnyWindowHandle, paths: Vec<PathBuf>, cx: &mut TestAppContext) {
    let position = point(px(700.), px(600.));
    let mut vcx = VisualTestContext::from_window(window, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.into_iter().collect()),
    });
    vcx.simulate_event(FileDropEvent::Submit { position });
    settle(window, cx);
}

pub fn press(window: AnyWindowHandle, key: &str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| window.press(key, cx))
        .unwrap();
    settle(window, cx);
}

pub fn choose(window: AnyWindowHandle, select: &'static str, index: usize, cx: &mut TestAppContext) {
    settle(window, cx);
    cx.update_window(window, |_, window, cx| {
        window.within(select).click("input", cx);
        for _ in 0..=index {
            window.press("down", cx);
        }
        window.press("enter", cx);
    })
    .unwrap();
    settle(window, cx);
}

pub fn clear(window: AnyWindowHandle, select: &'static str, cx: &mut TestAppContext) {
    settle(window, cx);
    cx.update_window(window, |_, window, cx| window.within(select).click("clean", cx))
        .unwrap();
    settle(window, cx);
}

pub fn activate(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    settle(window, cx);
}

pub fn width(window: AnyWindowHandle, id: impl Into<ElementId>, cx: &mut TestAppContext) -> f32 {
    settle(window, cx);
    let id = id.into();
    cx.update_window(window, |_, window, _| f32::from(window.find(id).bounds().size.width))
        .unwrap()
}

pub fn drag_by(window: AnyWindowHandle, id: impl Into<ElementId>, distance: f32, cx: &mut TestAppContext) {
    settle(window, cx);
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        let from = window.find(id).bounds().center();
        window.drag(from, point(from.x + px(distance), from.y), cx);
    })
    .unwrap();
    settle(window, cx);
}
