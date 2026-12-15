//! A view in the chrome's content slot, where the webview goes, against the Trust input rules:
//! reserved shortcuts never reach it, even through a capture-phase key listener (review note
//! from #38: gpui 0.3 still calls the first key listener of the outermost node after the
//! chrome's interceptor stopped a key), and mouse input under a chrome overlay never reaches it.

use std::cell::RefCell;
use std::rc::Rc;

use browser_chrome::{Chrome, Theme};
use browser_model::{Command, State};
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, IntoElement, Modifiers, MouseButton,
    Pixels, Render, TestAppContext, VisualTestContext, Window, div, point, prelude::*, px, size,
};

#[derive(Default)]
struct Seen {
    keys: Vec<String>,
    clicks: usize,
}

/// Stands in for the webview: a focusable node with a capture-phase key listener and a mouse
/// listener (CEF cannot run in tests).
struct Probe {
    focus: FocusHandle,
    seen: Rc<RefCell<Seen>>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (keys, clicks) = (self.seen.clone(), self.seen.clone());
        div()
            .id("probe")
            .track_focus(&self.focus)
            .size_full()
            .capture_key_down(move |e, _, _| keys.borrow_mut().keys.push(e.keystroke.key.clone()))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                clicks.borrow_mut().clicks += 1
            })
    }
}

async fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<Chrome>,
    Entity<Probe>,
    Bounds<Pixels>,
    Rc<RefCell<Seen>>,
    &mut VisualTestContext,
) {
    cx.update(browser_chrome::init);
    let mut state = State::default();
    state
        .apply(Command::NewTab {
            input: Some("https://example.com/".into()),
        })
        .unwrap();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let probe_seen = seen.clone();
    let slot: Rc<RefCell<Option<Entity<Probe>>>> = Rc::default();
    let bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::default();
    let (slot_in, bounds_in) = (slot.clone(), bounds.clone());
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), move |window, cx| {
                let chrome = cx.new(|cx| Chrome::new(state, Theme::default(), window, cx));
                let probe = cx.new(|cx| Probe {
                    focus: cx.focus_handle(),
                    seen: probe_seen,
                });
                chrome.update(cx, |chrome, cx| {
                    chrome.set_content(Some(probe.clone().into()), cx)
                });
                *slot_in.borrow_mut() = Some(probe);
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
    let probe = slot.borrow().clone().expect("probe created");
    let card = bounds.borrow().expect("card painted");
    (chrome, probe, card, seen, cx)
}

fn focus_probe(probe: &Entity<Probe>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let focus = probe.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
async fn reserved_shortcuts_never_reach_a_capture_listener_in_the_slot(cx: &mut TestAppContext) {
    let (chrome, probe, _, seen, cx) = open(cx).await;
    focus_probe(&probe, cx);
    cx.simulate_keystrokes("a");
    assert_eq!(seen.borrow().keys, ["a"], "the probe gets ordinary keys");

    cx.simulate_keystrokes("ctrl-l");
    assert!(chrome.read_with(cx, |c, _| c.is_command_bar_open()));
    cx.simulate_keystrokes("escape");
    focus_probe(&probe, cx);
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(
        seen.borrow().keys,
        ["a"],
        "ctrl-l / ctrl-w leaked into the slot"
    );
}

#[gpui::test]
async fn clicks_on_the_command_bar_never_reach_the_slot(cx: &mut TestAppContext) {
    let (chrome, probe, card, seen, cx) = open(cx).await;
    let center = card.center();

    focus_probe(&probe, cx);
    cx.simulate_click(center, Modifiers::none());
    assert_eq!(
        seen.borrow().clicks,
        1,
        "the probe gets clicks without an overlay"
    );

    cx.simulate_keystrokes("ctrl-l");
    assert!(chrome.read_with(cx, |c, _| c.is_command_bar_open()));
    // Inside the bar's backdrop, far from the bar itself: the backdrop closes the bar.
    cx.simulate_click(center, Modifiers::none());
    assert_eq!(
        seen.borrow().clicks,
        1,
        "a click under the overlay reached the slot"
    );
}
