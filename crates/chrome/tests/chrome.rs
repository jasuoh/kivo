//! The chrome driven like a user: keys in, `Command`s out, applied to an in-memory `State`.

use std::cell::RefCell;
use std::rc::Rc;

use browser_chrome::{Chrome, Theme, in_memory};
use browser_model::{Command, State};
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, point, px};

struct Harness<'a> {
    chrome: Entity<Chrome>,
    state: Rc<RefCell<State>>,
    sent: Rc<RefCell<Vec<Command>>>,
    cx: &'a mut VisualTestContext,
}

async fn open(initial: State, cx: &mut TestAppContext) -> Harness<'_> {
    cx.update(browser_chrome::init);
    let state = Rc::new(RefCell::new(initial.clone()));
    let sent = Rc::new(RefCell::new(Vec::new()));
    // Subscribe inside the build closure, before the first frame, as the app does.
    let window = cx
        .update(|cx| {
            let (state, log) = (state.clone(), sent.clone());
            cx.open_window(Default::default(), move |window, cx| {
                let chrome = cx.new(|cx| Chrome::new(initial, Theme::default(), window, cx));
                cx.subscribe(&chrome, move |_, command: &Command, _| {
                    log.borrow_mut().push(command.clone())
                })
                .detach();
                in_memory::connect(&chrome, state, cx).detach();
                chrome
            })
        })
        .await
        .unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    let chrome = window.root(cx).unwrap();
    cx.run_until_parked();
    Harness {
        chrome,
        state,
        sent,
        cx,
    }
}

impl Harness<'_> {
    fn bar_open(&mut self) -> bool {
        self.chrome
            .read_with(self.cx, |chrome, _| chrome.is_command_bar_open())
    }

    /// Commands other than the layout report `ContentBounds`.
    fn user_commands(&self) -> Vec<Command> {
        self.sent
            .borrow()
            .iter()
            .filter(|c| !matches!(c, Command::ContentBounds { .. }))
            .cloned()
            .collect()
    }
}

fn state_with_tabs(urls: &[&str]) -> State {
    let mut state = State::default();
    for url in urls {
        state
            .apply(Command::NewTab {
                input: Some((*url).into()),
            })
            .unwrap();
    }
    state
}

#[gpui::test]
async fn reports_the_content_card_bounds(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    let sent = h.sent.borrow();
    let Some(Command::ContentBounds {
        x,
        y,
        width,
        height,
    }) = sent.first()
    else {
        panic!("no ContentBounds: {sent:?}");
    };
    let theme = Theme::default();
    // Inside the card's 1 px edge: right of the sidebar, below the top margin.
    assert_eq!(*x, f64::from(theme.size.sidebar_width + 1.0));
    assert_eq!(*y, f64::from(theme.size.card_margin + 1.0));
    assert!(*width > 0.0 && *height > 0.0);
}

#[gpui::test]
async fn command_bar_navigates_to_a_typed_url(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["example.com"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-l");
    assert!(h.bar_open());
    h.cx.simulate_input("rust-lang.org");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(
        h.user_commands(),
        [Command::Navigate {
            input: "rust-lang.org".into()
        }]
    );
    assert!(!h.bar_open());
    let state = h.state.borrow();
    assert_eq!(state.spaces[0].tabs[0].url, "https://rust-lang.org");
}

#[gpui::test]
async fn ctrl_t_opens_a_new_tab(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-t");
    h.cx.simulate_input("privacy");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(
        h.user_commands(),
        [Command::NewTab {
            input: Some("privacy".into())
        }]
    );
    assert_eq!(h.state.borrow().spaces[0].tabs.len(), 1);
}

#[gpui::test]
async fn new_space_then_switch_back_with_ctrl_1(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    let first = h.state.borrow().spaces[0].id.clone();
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_input("new space");
    // The first row is "Search for …"; move to the "New space" action.
    h.cx.simulate_keystrokes("down enter");
    {
        let state = h.state.borrow();
        assert_eq!(state.spaces.len(), 2);
        assert_eq!(state.spaces[1].name, "Space 2");
        assert_eq!(state.active_space_id, state.spaces[1].id);
    }
    h.cx.simulate_keystrokes("ctrl-1");
    let second = h.state.borrow().spaces[1].id.clone();
    assert_eq!(
        h.user_commands(),
        [
            Command::NewSpace {
                name: "Space 2".into(),
                color: Theme::default().color.space_palette[1].clone(),
                icon: browser_model::Icon::Work,
            },
            Command::ActivateSpace {
                space_id: first.clone()
            },
        ]
    );
    assert_ne!(second, first);
    assert_eq!(h.state.borrow().active_space_id, first);
    let shown = h
        .chrome
        .read_with(h.cx, |chrome, _| chrome.state().active_space_id.clone());
    assert_eq!(shown, first);
}

#[gpui::test]
async fn ctrl_w_closes_the_active_tab(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let active = h.state.borrow().spaces[0].active_tab_id.clone().unwrap();
    h.cx.simulate_keystrokes("ctrl-w");
    assert_eq!(h.user_commands(), [Command::CloseTab { tab_id: active }]);
    let state = h.state.borrow();
    assert_eq!(state.spaces[0].tabs.len(), 1);
    assert_eq!(state.spaces[0].tabs[0].url, "https://a.example");
}

#[gpui::test]
async fn escape_closes_the_bar_without_a_command(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-t");
    assert!(h.bar_open());
    h.cx.simulate_input("half typed");
    h.cx.simulate_keystrokes("escape");
    assert!(!h.bar_open());
    assert_eq!(h.user_commands(), []);
}

#[gpui::test]
async fn ctrl_s_toggles_compact_mode(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-s");
    assert_eq!(h.user_commands(), [Command::SetCompact { compact: true }]);
    assert!(h.state.borrow().compact);
}

#[gpui::test]
async fn ctrl_digit_beyond_the_spaces_does_nothing(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-2 ctrl-9");
    assert_eq!(h.user_commands(), []);
}

#[gpui::test]
async fn ctrl_w_while_the_bar_is_open_closes_tab_and_bar(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let active = h.state.borrow().spaces[0].active_tab_id.clone().unwrap();
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_keystrokes("ctrl-w");
    assert!(!h.bar_open());
    assert_eq!(h.user_commands(), [Command::CloseTab { tab_id: active }]);
}

/// The content card's rectangle as reported in `ContentBounds`.
fn card(h: &Harness<'_>) -> (f32, f32, f32, f32) {
    let sent = h.sent.borrow();
    let Some(Command::ContentBounds {
        x,
        y,
        width,
        height,
    }) = sent
        .iter()
        .rev()
        .find(|c| matches!(c, Command::ContentBounds { .. }))
    else {
        panic!("no ContentBounds");
    };
    (*x as f32, *y as f32, *width as f32, *height as f32)
}

#[gpui::test]
async fn clicking_outside_the_bar_closes_it(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    let (x, y, width, height) = card(&h);
    // Below the bar, inside the card.
    let below_bar = point(px(x + width / 2.0), px(y + height - 20.0));
    // In the sidebar.
    let sidebar = point(px(x / 2.0), px(y + height / 2.0));
    for position in [below_bar, sidebar] {
        h.cx.simulate_keystrokes("ctrl-t");
        assert!(h.bar_open());
        h.cx.simulate_click(position, Modifiers::none());
        assert!(!h.bar_open(), "click at {position:?} left the bar open");
    }
    assert_eq!(h.user_commands(), []);
}

fn tab_ids(h: &Harness<'_>) -> Vec<String> {
    let state = h.state.borrow();
    let space = &state.spaces[0];
    space.pinned.iter().chain(&space.tabs).map(|t| t.id.clone()).collect()
}

fn activate(id: &str) -> Command {
    Command::ActivateTab { tab_id: id.into() }
}

#[gpui::test]
async fn ctrl_tab_and_ctrl_page_keys_cycle_through_the_tabs(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["a.example", "b.example", "c.example"]), cx).await;
    let ids = tab_ids(&h);
    // The last opened tab (c) is active; Ctrl+Tab wraps to the first.
    h.cx.simulate_keystrokes("ctrl-tab");
    h.cx.simulate_keystrokes("ctrl-shift-tab");
    h.cx.simulate_keystrokes("ctrl-pageup");
    h.cx.simulate_keystrokes("ctrl-pagedown");
    assert_eq!(
        h.user_commands(),
        [
            activate(&ids[0]),
            activate(&ids[2]),
            activate(&ids[1]),
            activate(&ids[2]),
        ]
    );
}

#[gpui::test]
async fn ctrl_tab_without_tabs_is_still_reserved(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-tab ctrl-pagedown");
    assert_eq!(h.user_commands(), []);
}

#[gpui::test]
async fn tab_keeps_focus_in_the_open_command_bar(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-t");
    h.cx.simulate_keystrokes("tab shift-tab tab");
    assert!(h.bar_open());
    // Typing still goes into the bar.
    h.cx.simulate_input("example.org");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(
        h.user_commands(),
        [Command::NewTab {
            input: Some("example.org".into())
        }]
    );
}
