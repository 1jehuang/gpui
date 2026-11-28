//! Headless regressions and query-count evidence for Div's content-bounds gate.

use crate::fast::div_content_bounds::{SKIPPED_QUERIES, can_skip, unobserved};
use crate::{
    AnyElement, AppContext as _, Bounds, Context, InteractiveElement, Interactivity, IntoElement,
    ParentElement, Pixels, Render, ScrollHandle, StatefulInteractiveElement, Styled,
    TestAppContext, Window, canvas, div, point, px, size,
};
use std::{cell::RefCell, rc::Rc};

#[test]
fn each_content_bounds_consumer_disables_the_fast_path() {
    let mut interactivity = Interactivity::default();
    assert!(unobserved(&interactivity, false, false));
    assert!(!unobserved(&interactivity, true, false));
    assert!(!unobserved(&interactivity, false, true));
    interactivity.scroll_offset = Some(Rc::default());
    assert!(!unobserved(&interactivity, false, false));
    interactivity.scroll_offset = None;
    interactivity.tracked_scroll_handle = Some(ScrollHandle::new());
    assert!(!unobserved(&interactivity, false, false));
}

struct ContentView {
    probes: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    listener: Option<Rc<RefCell<Vec<Bounds<Pixels>>>>>,
    scroll: Option<ScrollHandle>,
}

impl Render for ContentView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.probes.borrow_mut().clear();
        let mut root = div().flex().flex_col().w(px(100.)).h(px(40.));
        for _ in 0..64 {
            let probes = self.probes.clone();
            root = root.child(
                canvas(
                    move |bounds, _, _| probes.borrow_mut().push(bounds),
                    |_, _, _, _| {},
                )
                .w(px(20.))
                .h(px(20.))
                .flex_shrink_0(),
            );
        }
        if let Some(listener) = self.listener.clone() {
            root = root.on_children_prepainted(move |bounds, _, _| *listener.borrow_mut() = bounds);
        }
        let root = root.id("content");
        let element: AnyElement = if let Some(scroll) = &self.scroll {
            root.overflow_y_scroll()
                .track_scroll(scroll)
                .into_any_element()
        } else {
            root.into_any_element()
        };
        element
    }
}

fn render_content(
    listener: bool,
    scroll: Option<ScrollHandle>,
) -> (Vec<Bounds<Pixels>>, Vec<Bounds<Pixels>>, usize) {
    let mut cx = TestAppContext::single();
    let probes = Rc::new(RefCell::new(Vec::new()));
    let observed = Rc::new(RefCell::new(Vec::new()));
    let window = cx.add_window({
        let probes = probes.clone();
        let observed = observed.clone();
        move |_, _| ContentView {
            probes,
            listener: listener.then_some(observed),
            scroll,
        }
    });
    SKIPPED_QUERIES.with(|count| count.set(0));
    cx.update_window(window.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .unwrap();
    let saved = SKIPPED_QUERIES.with(|count| count.get());
    let probes = probes.borrow().clone();
    let observed = observed.borrow().clone();
    (probes, observed, saved)
}

#[test]
fn plain_container_saves_64_queries_without_skipping_any_child_prepaint() {
    let (plain, _, saved) = render_content(false, None);
    let (listened, observed, listener_saved) = render_content(true, None);
    assert_eq!(saved, 64);
    assert_eq!(listener_saved, 0);
    assert_eq!(plain.len(), 64);
    assert_eq!(plain, listened);
    assert_eq!(listened, observed);
    for (index, bounds) in plain.iter().enumerate() {
        assert_eq!(bounds.size, size(px(20.), px(20.)));
        assert_eq!(bounds.origin.y, px(index as f32 * 20.));
    }
    eprintln!(
        "Div content bounds: plain=0 union queries, listener=64 union queries, 64/64 children prepainted with identical bounds"
    );
}

#[test]
fn tracked_scrolling_keeps_child_bounds_extent_and_clamping() {
    let scroll = ScrollHandle::new();
    scroll.set_offset(point(px(0.), px(-5000.)));
    let (probes, _, saved) = render_content(false, Some(scroll.clone()));
    assert_eq!(saved, 0);
    assert_eq!(scroll.max_offset().y, px(1240.));
    assert_eq!(scroll.offset().y, px(-1240.));
    assert_eq!(
        scroll.bounds_for_item(63).unwrap().size,
        size(px(20.), px(20.))
    );
    assert_eq!(scroll.bounds_for_item(63).unwrap().origin.y, px(1260.));
    assert_eq!(probes[63].origin.y, px(20.));
}

#[test]
#[cfg(any(feature = "inspector", debug_assertions))]
fn opening_and_closing_inspector_changes_the_gate_immediately() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| ContentView {
        probes: Rc::default(),
        listener: None,
        scroll: None,
    });
    cx.update_window(window.into(), |_, window, cx| {
        let interactivity = Interactivity::default();
        assert!(can_skip(&interactivity, false, window, 64));
        window.toggle_inspector(cx);
        assert!(!can_skip(&interactivity, false, window, 64));
        window.toggle_inspector(cx);
        assert!(can_skip(&interactivity, false, window, 64));
    })
    .unwrap();
}
