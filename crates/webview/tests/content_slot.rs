//! Views in the chrome's content slots, where the webviews go, against the Trust input rules:
//! reserved shortcuts never reach them, even through a capture-phase key listener (review note
//! from #38: gpui 0.3 still calls the first key listener of the outermost node after the
//! chrome's interceptor stopped a key), and mouse input under a chrome overlay never reaches
//! them. In split view each side shows its own tab's view.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use browser_chrome::{Chrome, Theme};
use browser_model::{Command, Split, State};
use gpui::{
    AnyView, AppContext as _, Bounds, Context, Entity, FocusHandle, IntoElement, Modifiers,
    MouseButton, Pixels, Render, TestAppContext, VisualTestContext, Window, div, point, prelude::*,
    px, size,
};

#[derive(Default)]
struct Seen {
    keys: Vec<String>,
    clicks: usize,
}

/// Stands in for a webview: a focusable node with a capture-phase key listener and a mouse
/// listener (CEF cannot run in tests).
struct Probe {
    name: &'static str,
    focus: FocusHandle,
    seen: Rc<RefCell<Seen>>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (keys, clicks) = (self.seen.clone(), self.seen.clone());
        let name = self.name;
        div()
            .id(name)
            .debug_selector(move || name.into())
            .track_focus(&self.focus)
            .size_full()
            .capture_key_down(move |e, _, _| keys.borrow_mut().keys.push(e.keystroke.key.clone()))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                clicks.borrow_mut().clicks += 1;
                // Like the webview: the page takes the click.
                cx.stop_propagation();
            })
    }
}

/// A probe and what it saw.
type Probed = (Entity<Probe>, Rc<RefCell<Seen>>);

struct Harness<'a> {
    chrome: Entity<Chrome>,
    probes: Vec<Probed>,
    card: Bounds<Pixels>,
    sent: Rc<RefCell<Vec<Command>>>,
    tab_ids: Vec<String>,
    cx: &'a mut VisualTestContext,
}

/// A window with one tab per URL, each with a probe as its view; `split` puts the first two
/// side by side.
async fn open<'a>(cx: &'a mut TestAppContext, urls: &[&str], split: bool) -> Harness<'a> {
    cx.update(browser_chrome::init);
    let mut state = State::default();
    for url in urls {
        state
            .apply(Command::NewTab {
                input: Some((*url).into()),
            })
            .unwrap();
    }
    let tab_ids: Vec<String> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    if split {
        let split = Split {
            left: tab_ids[0].clone(),
            right: tab_ids[1].clone(),
            ratio: 0.5,
        };
        state.apply(Command::Split { split: Some(split) }).unwrap();
        state
            .apply(Command::ActivateTab {
                tab_id: tab_ids[0].clone(),
            })
            .unwrap();
    }
    let names = ["probe-0", "probe-1", "probe-2"];
    let probes: Rc<RefCell<Vec<Probed>>> = Rc::default();
    let bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::default();
    let sent: Rc<RefCell<Vec<Command>>> = Rc::default();
    let (probes_in, bounds_in, sent_in, ids) = (
        probes.clone(),
        bounds.clone(),
        sent.clone(),
        tab_ids.clone(),
    );
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), move |window, cx| {
                let chrome = cx.new(|cx| Chrome::new(state, Theme::default(), window, cx));
                let mut views: HashMap<String, AnyView> = HashMap::new();
                for (id, name) in ids.iter().zip(names) {
                    let seen = Rc::new(RefCell::new(Seen::default()));
                    let probe = cx.new(|cx| Probe {
                        name,
                        focus: cx.focus_handle(),
                        seen: seen.clone(),
                    });
                    views.insert(id.clone(), probe.clone().into());
                    probes_in.borrow_mut().push((probe, seen));
                }
                chrome.update(cx, |chrome, cx| chrome.set_views(views, cx));
                cx.subscribe(&chrome, move |_, command: &Command, _| {
                    if let Command::ContentBounds {
                        x,
                        y,
                        width,
                        height,
                    } = *command
                    {
                        *bounds_in.borrow_mut() = Some(Bounds::new(
                            point(px(x as f32), px(y as f32)),
                            size(px(width as f32), px(height as f32)),
                        ));
                    } else {
                        sent_in.borrow_mut().push(command.clone());
                    }
                })
                .detach();
                chrome
            })
        })
        .await
        .unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    let chrome = window.root(cx).unwrap();
    cx.run_until_parked();
    let card = bounds.borrow().expect("card painted");
    let probes = probes.borrow().clone();
    Harness {
        chrome,
        probes,
        card,
        sent,
        tab_ids,
        cx,
    }
}

impl Harness<'_> {
    fn focus(&mut self, index: usize) {
        let probe = self.probes[index].0.clone();
        self.cx.update(|window, cx| {
            let focus = probe.read(cx).focus.clone();
            window.focus(&focus, cx);
        });
        self.cx.run_until_parked();
    }

    fn clicks(&self, index: usize) -> usize {
        self.probes[index].1.borrow().clicks
    }
}

#[gpui::test]
async fn reserved_shortcuts_never_reach_a_capture_listener_in_the_slot(cx: &mut TestAppContext) {
    let mut h = open(cx, &["https://example.com/"], false).await;
    h.focus(0);
    h.cx.simulate_keystrokes("a");
    assert_eq!(
        h.probes[0].1.borrow().keys,
        ["a"],
        "the probe gets ordinary keys"
    );

    h.cx.simulate_keystrokes("ctrl-l");
    assert!(h.chrome.read_with(h.cx, |c, _| c.is_command_bar_open()));
    h.cx.simulate_keystrokes("escape");
    h.focus(0);
    for keys in ["ctrl-w", "f12", "ctrl-shift-i"] {
        h.cx.simulate_keystrokes(keys);
    }
    assert_eq!(
        h.probes[0].1.borrow().keys,
        ["a"],
        "ctrl-l / ctrl-w / f12 / ctrl-shift-i leaked into the slot"
    );
}

#[gpui::test]
async fn clicks_on_the_command_bar_never_reach_the_slot(cx: &mut TestAppContext) {
    let mut h = open(cx, &["https://example.com/"], false).await;
    let center = h.card.center();

    h.focus(0);
    h.cx.simulate_click(center, Modifiers::none());
    assert_eq!(h.clicks(0), 1, "the probe gets clicks without an overlay");

    h.cx.simulate_keystrokes("ctrl-l");
    assert!(h.chrome.read_with(h.cx, |c, _| c.is_command_bar_open()));
    // Inside the bar's backdrop, far from the bar itself: the backdrop closes the bar.
    h.cx.simulate_click(center, Modifiers::none());
    assert_eq!(h.clicks(0), 1, "a click under the overlay reached the slot");
}

#[gpui::test]
async fn clicks_on_the_toast_never_reach_the_slot(cx: &mut TestAppContext) {
    let h = open(cx, &["https://example.com/"], false).await;
    h.chrome.update(h.cx, |chrome, cx| {
        chrome.show_error("Something failed.", cx)
    });
    h.cx.run_until_parked();
    let toast = h.cx.debug_bounds("toast").expect("toast shown");
    h.cx.simulate_click(toast.center(), Modifiers::none());
    assert_eq!(h.clicks(0), 0, "a click on the toast reached the slot");
}

#[gpui::test]
async fn only_the_active_tabs_view_is_shown(cx: &mut TestAppContext) {
    let h = open(cx, &["https://a.example/", "https://b.example/"], false).await;
    assert!(
        h.cx.debug_bounds("probe-0").is_none(),
        "inactive tab hidden"
    );
    let shown = h.cx.debug_bounds("probe-1").expect("active tab shown");
    assert_eq!(shown, h.card, "the view fills the content card");
}

#[gpui::test]
async fn split_view_shows_each_tab_in_its_own_half(cx: &mut TestAppContext) {
    let h = open(
        cx,
        &[
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ],
        true,
    )
    .await;
    let left = h.cx.debug_bounds("probe-0").expect("left view");
    let right = h.cx.debug_bounds("probe-1").expect("right view");
    assert!(
        h.cx.debug_bounds("probe-2").is_none(),
        "c is not in the split"
    );

    // Divided like the app divides `ContentBounds`: ratio of the width minus an 8 px gap.
    let (x, width) = (f32::from(h.card.origin.x), f32::from(h.card.size.width));
    let half = (width - 8.0) / 2.0;
    assert!((f32::from(left.origin.x) - x).abs() < 0.5, "{left:?}");
    assert!((f32::from(left.size.width) - half).abs() < 0.5, "{left:?}");
    assert!(
        (f32::from(right.size.width) - half).abs() < 0.5,
        "{right:?}"
    );
    assert_eq!(left.size.height, h.card.size.height);

    // A click on the inactive side reaches its page and activates its tab.
    h.cx.simulate_click(right.center(), Modifiers::none());
    assert_eq!((h.clicks(0), h.clicks(1)), (0, 1));
    assert_eq!(
        h.sent.borrow().last(),
        Some(&Command::ActivateTab {
            tab_id: h.tab_ids[1].clone()
        })
    );
    // A click on the divider reaches neither page and activates no tab.
    let divider = h.cx.debug_bounds("split-divider").expect("divider");
    let sent = h.sent.borrow().len();
    // Its hit area is wider than the gap: click where it overlaps the left page.
    let over_left = point(divider.origin.x + px(2.), divider.center().y);
    assert!(left.contains(&over_left));
    h.cx.simulate_click(over_left, Modifiers::none());
    assert_eq!((h.clicks(0), h.clicks(1)), (0, 1));
    assert_eq!(h.sent.borrow().len(), sent, "{:?}", h.sent.borrow());
}
