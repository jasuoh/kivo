//! The chrome driven like a user: keys in, `Command`s out, applied to an in-memory `State`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Bounds, Entity, FocusHandle, Focusable as _, Modifiers, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};
use suvo_chrome::{
    Chrome, DeviceReply, DialogKind, DialogReply, DialogRequest, DownloadAction, ExitFullscreen,
    FindAction, FindKind, Hint, ListImportSources, NotificationReply, PROMPT_INPUT_DELAY,
    PageMenuAction, PageMenuItem, PageMenuReply, ProtectedContentReply, Theme, VimLabel, in_memory,
};
use suvo_model::downloads::{Download, DownloadState};
use suvo_model::{
    Appearance, Command, ExtensionInfo, ImportSource, PageAccess, SearchEngine, State, Zoom,
};
use suvo_model::{DeviceUse, Devices, Split};

struct Harness<'a> {
    chrome: Entity<Chrome>,
    state: Rc<RefCell<State>>,
    sent: Rc<RefCell<Vec<Command>>>,
    cx: &'a mut VisualTestContext,
}

async fn open(initial: State, cx: &mut TestAppContext) -> Harness<'_> {
    cx.update(suvo_chrome::init);
    let state = Rc::new(RefCell::new(initial.clone()));
    let sent = Rc::new(RefCell::new(Vec::new()));
    // Subscribe inside the build closure, before the first frame, as the app does.
    let window = cx
        .update(|cx| {
            let (state, log) = (state.clone(), sent.clone());
            cx.open_window(Default::default(), move |window, cx| {
                let chrome = cx.new(|cx| Chrome::new(initial, window, cx));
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
async fn a_page_lies_below_its_bar(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["a.example"]), cx).await;
    let (x, y, width, height) = card(&h);
    h.cx.simulate_keystrokes("ctrl-w");
    let bar = Theme::default().size.page_bar_height;
    // Without a tab there is no bar, and the area is the whole card.
    assert_eq!(card(&h), (x, y - bar, width, height + bar));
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
    assert_eq!(state.spaces[0].tabs[0].url, "https://rust-lang.org/");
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
async fn enter_in_the_empty_bar_does_nothing(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-t enter");
    assert!(h.bar_open());
    assert_eq!(h.user_commands(), []);
    // An arrow key chooses the first row, and only then Enter runs it.
    h.cx.simulate_keystrokes("down enter");
    assert_eq!(h.user_commands(), [activate(&tab_ids(&h)[0])]);
}

fn retitle(h: &mut Harness<'_>, tab: usize, title: &str) {
    let mut state = h.state.borrow().clone();
    state.spaces[0].tabs[tab].title = title.into();
    *h.state.borrow_mut() = state.clone();
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| chrome.update(cx, |chrome, cx| chrome.set_state(state, cx)));
}

#[gpui::test]
async fn a_page_cannot_change_what_enter_does_with_its_title(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-t");
    h.cx.simulate_input("bank");
    retitle(&mut h, 0, "bank");
    h.cx.simulate_keystrokes("enter");
    let input = Some("bank".into());
    assert_eq!(h.user_commands(), [Command::NewTab { input }]);
}

#[gpui::test]
async fn a_chosen_row_stays_chosen_when_a_page_changes_its_title(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    // Up and Shift+Tab start at the end, Tab and Down at the first row.
    h.cx.simulate_keystrokes("ctrl-t up down down");
    retitle(&mut h, 0, "another");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(h.user_commands(), [activate(&ids[1])]);
    h.cx.simulate_keystrokes("ctrl-t shift-tab tab enter");
    assert_eq!(h.user_commands()[1..], [activate(&ids[0])]);
    h.cx.simulate_keystrokes("ctrl-t tab enter");
    assert_eq!(h.user_commands()[2..], [activate(&ids[0])]);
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
                icon: suvo_model::Icon::Work,
                isolated: true,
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
    assert_eq!(state.spaces[0].tabs[0].url, "https://a.example/");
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

#[gpui::test]
async fn ctrl_shift_t_reopens_the_last_closed_tab(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-w ctrl-l ctrl-shift-t");
    assert!(!h.bar_open());
    assert_eq!(h.user_commands().last(), Some(&Command::ReopenTab));
    assert_eq!(h.state.borrow().spaces[0].tabs[1].url, "https://b.example/");
    // The settings page must not hide it.
    h.cx.simulate_keystrokes("ctrl-w ctrl-,");
    assert!(
        h.chrome
            .read_with(h.cx, |chrome, _| chrome.is_settings_open())
    );
    h.cx.simulate_keystrokes("ctrl-shift-t");
    assert!(
        !h.chrome
            .read_with(h.cx, |chrome, _| chrome.is_settings_open())
    );
    let sent = h.user_commands().len();
    // Nothing left to reopen: the app answers with a notice.
    h.cx.simulate_keystrokes("ctrl-shift-t");
    assert_eq!(h.user_commands().len(), sent + 1);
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
    space
        .pinned
        .iter()
        .chain(&space.tabs)
        .map(|t| t.id.clone())
        .collect()
}

fn activate(id: &str) -> Command {
    Command::ActivateTab { tab_id: id.into() }
}

#[gpui::test]
async fn ctrl_tab_and_ctrl_page_keys_cycle_through_the_tabs(cx: &mut TestAppContext) {
    let h = open(
        state_with_tabs(&["a.example", "b.example", "c.example"]),
        cx,
    )
    .await;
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

impl Harness<'_> {
    fn overlay_open(&mut self) -> bool {
        self.chrome
            .read_with(self.cx, |chrome, _| chrome.is_sidebar_overlay_open())
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    fn move_to(&mut self, position: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(position, None, Modifiers::none());
    }

    /// Presses the left button at `from` and moves a little, so a drag starts.
    fn start_drag(&mut self, from: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        let nudge = point(from.x + px(6.), from.y + px(3.));
        self.cx
            .simulate_mouse_move(nudge, MouseButton::Left, Modifiers::none());
    }

    fn finish_drag(&mut self, to: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.start_drag(from);
        self.finish_drag(to);
    }
}

#[gpui::test]
async fn compact_mode_from_the_command_bar(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_input("compact");
    // The first row is "Search for …"; the second is the action.
    h.cx.simulate_keystrokes("down enter");
    assert_eq!(h.user_commands(), [Command::SetCompact { compact: true }]);
    // The card fills the window: only its margin is left of it.
    let (x, _, _, _) = card(&h);
    assert_eq!(x, Theme::default().size.card_margin + 1.0);
}

#[gpui::test]
async fn in_compact_mode_the_sidebar_slides_in_at_the_left_edge(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    state.compact = true;
    let mut h = open(state, cx).await;
    // The slide runs on the wall clock; reduced motion shows the overlay at once.
    h.cx.update(|_, cx| cx.set_reduce_motion(true));
    let ids = tab_ids(&h);
    assert!(!h.overlay_open());
    assert!(h.cx.debug_bounds("tab-row-0").is_none());
    let (x, y, width, height) = card(&h);

    h.move_to(point(px(1.), px(y + height / 2.0)));
    assert!(h.overlay_open());
    // The overlay is drawn over the card; the card keeps its bounds.
    assert_eq!(card(&h), (x, y, width, height));
    let row = h.bounds("tab-row-0");
    h.cx.simulate_click(row.center(), Modifiers::none());
    assert_eq!(h.user_commands(), [activate(&ids[0])]);
    assert!(
        h.overlay_open(),
        "the overlay stays while the pointer is on it"
    );

    h.move_to(point(px(x + width / 2.0), px(y + height / 2.0)));
    assert!(!h.overlay_open());

    // Leaving through the top margin, above the overlay, closes it too.
    h.move_to(point(px(1.), px(y + height / 2.0)));
    assert!(h.overlay_open());
    h.move_to(point(px(100.), px(2.)));
    assert!(!h.overlay_open());

    // So does leaving the window.
    h.move_to(point(px(1.), px(y + height / 2.0)));
    assert!(h.overlay_open());
    h.cx.simulate_event(MouseExitEvent {
        position: point(px(-5.), px(y + height / 2.0)),
        pressed_button: None,
        modifiers: Modifiers::none(),
    });
    assert!(!h.overlay_open());
}

#[gpui::test]
async fn the_overlay_closes_when_compact_mode_ends(cx: &mut TestAppContext) {
    let state = State {
        compact: true,
        ..State::default()
    };
    let mut h = open(state, cx).await;
    h.move_to(point(px(1.), px(200.)));
    assert!(h.overlay_open());
    h.cx.simulate_keystrokes("ctrl-s");
    assert!(!h.overlay_open());
    assert_eq!(h.user_commands(), [Command::SetCompact { compact: false }]);
}

fn split(left: &str, right: &str, ratio: f64) -> Command {
    Command::Split {
        split: Some(Split {
            left: left.into(),
            right: right.into(),
            ratio,
        }),
    }
}

/// The ratio of the last `Split` command sent.
fn last_ratio(h: &Harness<'_>) -> f64 {
    match h.user_commands().last() {
        Some(Command::Split {
            split: Some(Split { ratio, .. }),
        }) => *ratio,
        other => panic!("last command is not a split: {other:?}"),
    }
}

#[gpui::test]
async fn split_with_from_the_command_bar_shows_two_slots(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_input("split a.ex");
    h.cx.simulate_keystrokes("down enter");
    // The active tab (b) stays on the left.
    assert_eq!(h.user_commands(), [split(&ids[1], &ids[0], 0.5)]);

    let (x, _, width, _) = card(&h);
    let (left, right) = (h.bounds("split-left"), h.bounds("split-right"));
    // Between the pages: the 8 px gap and the edges of both cards.
    let half = (width - 10.0) / 2.0;
    assert!((f32::from(left.origin.x) - x).abs() < 0.5, "{left:?}");
    assert!((f32::from(left.size.width) - half).abs() < 0.5, "{left:?}");
    assert!(
        (f32::from(right.size.width) - half).abs() < 0.5,
        "{right:?}"
    );
    let right_edge = f32::from(right.origin.x + right.size.width);
    assert!((right_edge - (x + width)).abs() < 0.5, "{right:?}");

    // Clicking the right slot makes its tab the active one.
    h.cx.simulate_click(right.center(), Modifiers::none());
    assert_eq!(h.user_commands().last(), Some(&activate(&ids[0])));
}

#[gpui::test]
async fn dragging_the_divider_sends_the_ratio(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let space = &state.spaces[0];
    let (a, b) = (space.tabs[0].id.clone(), space.tabs[1].id.clone());
    state.apply(split(&a, &b, 0.5)).unwrap();
    let mut h = open(state, cx).await;
    let (x, y, width, height) = card(&h);
    let gap = 10.0;
    let divider = h.bounds("split-divider");
    assert!(divider.size.width >= px(28.), "{divider:?}");
    let at = |ratio: f32| {
        point(
            px(x + (width - gap) * ratio + gap / 2.0),
            px(y + height / 2.0),
        )
    };

    // Grabbed 10 px left of the gap's centre, over the inactive left slot (b, on the right,
    // is active): still the divider, and the slot beneath does not get activated.
    let grab = point(divider.center().x - px(10.), divider.center().y);
    h.start_drag(grab);
    assert!(
        h.cx.debug_bounds("pin-zone").is_none(),
        "the pin zone is for tabs only"
    );
    h.finish_drag(at(0.3));
    assert!(
        (last_ratio(&h) - 0.3).abs() < 0.01,
        "{:?}",
        h.user_commands()
    );
    assert_eq!(h.state.borrow().spaces[0].split.as_ref().unwrap().left, a);

    // Beyond the limits the ratio stops at 0.2 and 0.8.
    let divider = h.bounds("split-divider");
    h.drag(divider.center(), point(px(x + 2.0), px(y + height / 2.0)));
    assert_eq!(last_ratio(&h), 0.2);
    let divider = h.bounds("split-divider");
    h.drag(
        divider.center(),
        point(px(x + width - 2.0), px(y + height / 2.0)),
    );
    assert_eq!(last_ratio(&h), 0.8);

    // Keyboard: a click focuses the divider, arrows move it by 5 %.
    let divider = h.bounds("split-divider");
    let over_left = point(divider.center().x - px(10.), divider.center().y);
    h.cx.simulate_click(over_left, Modifiers::none());
    h.cx.simulate_keystrokes("left");
    assert!(
        (last_ratio(&h) - 0.75).abs() < 1e-9,
        "{:?}",
        h.user_commands()
    );
    // Grabbing and clicking the divider only ever resized the split.
    let commands = h.user_commands();
    assert!(
        commands.iter().all(|c| matches!(c, Command::Split { .. })),
        "{commands:?}"
    );
    assert_eq!(h.state.borrow().spaces[0].active_tab_id.as_ref(), Some(&b));
}

fn move_tab(tab: &str, space: &str, index: usize, pinned: bool) -> Command {
    Command::MoveTab {
        tab_id: tab.into(),
        to_space_id: space.into(),
        index,
        pinned,
    }
}

#[gpui::test]
async fn dragging_a_tab_onto_another_reorders(cx: &mut TestAppContext) {
    let mut h = open(
        state_with_tabs(&["a.example", "b.example", "c.example"]),
        cx,
    )
    .await;
    let ids = tab_ids(&h);
    let space = h.state.borrow().spaces[0].id.clone();
    let (from, to) = (
        h.bounds("tab-row-2").center(),
        h.bounds("tab-row-0").center(),
    );
    let rows = h.bounds("tab-row-0");
    h.start_drag(from);
    // The pin drop zone does not move the rows under the pointer.
    assert!(h.cx.debug_bounds("pin-zone").is_some());
    assert_eq!(h.bounds("tab-row-0"), rows);
    h.finish_drag(to);
    assert_eq!(h.user_commands(), [move_tab(&ids[2], &space, 0, false)]);
    assert_eq!(
        tab_ids(&h),
        [ids[2].clone(), ids[0].clone(), ids[1].clone()]
    );

    // Down the list: the dragged tab takes the target's place.
    let (from, to) = (
        h.bounds("tab-row-0").center(),
        h.bounds("tab-row-2").center(),
    );
    h.drag(from, to);
    assert_eq!(h.user_commands()[1], move_tab(&ids[2], &space, 2, false));
    assert_eq!(
        tab_ids(&h),
        [ids[0].clone(), ids[1].clone(), ids[2].clone()]
    );
}

#[gpui::test]
async fn dropping_a_tab_on_the_pinned_grid_pins_it(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let space = h.state.borrow().spaces[0].id.clone();
    assert!(h.cx.debug_bounds("pin-zone").is_none());
    // Without pinned tabs, a drop zone appears while a tab is dragged.
    let row = h.bounds("tab-row-1").center();
    h.start_drag(row);
    let zone = h.bounds("pin-zone").center();
    h.finish_drag(zone);
    assert_eq!(h.user_commands(), [move_tab(&ids[1], &space, 0, true)]);
    assert_eq!(h.state.borrow().spaces[0].pinned[0].id, ids[1]);

    // Onto a pinned tile: before it.
    let (from, to) = (
        h.bounds("tab-row-0").center(),
        h.bounds("pinned-0").center(),
    );
    h.drag(from, to);
    assert_eq!(h.user_commands()[1], move_tab(&ids[0], &space, 0, true));
    {
        let state = h.state.borrow();
        let pinned: Vec<_> = state.spaces[0].pinned.iter().map(|t| &t.id).collect();
        assert_eq!(pinned, [&ids[0], &ids[1]]);
    }

    // A pinned tile dropped on the tab list is unpinned, at the end.
    let (from, to) = (h.bounds("pinned-1").center(), h.bounds("new-tab").center());
    h.drag(from, to);
    assert_eq!(h.user_commands()[2], move_tab(&ids[1], &space, 0, false));
    assert_eq!(h.state.borrow().spaces[0].tabs[0].id, ids[1]);
}

#[gpui::test]
async fn dropping_a_tab_on_a_space_moves_it_there(cx: &mut TestAppContext) {
    let mut state = State::default();
    state
        .apply(Command::NewSpace {
            name: "Work".into(),
            color: "#5b8def".into(),
            icon: suvo_model::Icon::Work,
            isolated: false,
        })
        .unwrap();
    // One tab in "Work", two in the first space, which is active.
    state
        .apply(Command::NewTab {
            input: Some("w.example".into()),
        })
        .unwrap();
    let (first, work) = (state.spaces[0].id.clone(), state.spaces[1].id.clone());
    state
        .apply(Command::ActivateSpace {
            space_id: first.clone(),
        })
        .unwrap();
    for url in ["a.example", "b.example"] {
        state
            .apply(Command::NewTab {
                input: Some(url.into()),
            })
            .unwrap();
    }
    let mut h = open(state, cx).await;
    let ids = tab_ids(&h);
    let (from, to) = (h.bounds("tab-row-0").center(), h.bounds("space-1").center());
    h.drag(from, to);
    // Appended after the tab already there.
    assert_eq!(h.user_commands(), [move_tab(&ids[0], &work, 1, false)]);
    let state = h.state.borrow();
    assert_eq!(state.spaces[1].tabs[1].id, ids[0]);
    assert_eq!(state.spaces[0].tabs.len(), 1);
}

/// Two spaces with separate logins, the first active with one tab, and the question whether
/// to move that tab open. Returns the command it is about.
async fn ask_to_move(cx: &mut TestAppContext) -> (Harness<'_>, Command) {
    let mut state = state_with_tabs(&["a.example"]);
    let (first, tab) = (
        state.active_space_id.clone(),
        state.spaces[0].tabs[0].id.clone(),
    );
    state
        .apply(Command::NewSpace {
            name: "Work".into(),
            color: "#5b8def".into(),
            icon: suvo_model::Icon::Work,
            isolated: true,
        })
        .unwrap();
    let work = state.active_space_id.clone();
    state
        .apply(Command::ActivateSpace { space_id: first })
        .unwrap();
    let mut h = open(state, cx).await;
    let from = h.bounds("tab-row-0").center();
    let to = h.bounds("space-1").center();
    h.drag(from, to);
    (h, move_tab(&tab, &work, 0, false))
}

#[gpui::test]
async fn moving_a_tab_to_other_logins_asks_first(cx: &mut TestAppContext) {
    let (mut h, command) = ask_to_move(cx).await;
    assert_eq!(h.user_commands(), [], "asked, not moved");
    assert!(h.cx.debug_bounds("confirm").is_some());
    // The question is modal: no shortcut gets past it.
    h.cx.simulate_keystrokes("ctrl-w ctrl-2 ctrl-t");
    assert_eq!(h.user_commands(), []);
    assert!(!h.bar_open());
    click(&mut h, "confirm-accept".into());
    assert_eq!(h.user_commands(), [command]);
    assert!(h.cx.debug_bounds("confirm").is_none());
}

#[gpui::test]
async fn the_question_starts_on_cancel(cx: &mut TestAppContext) {
    for keys in ["enter", "escape", "space", "tab tab enter"] {
        let (h, _) = ask_to_move(cx).await;
        h.cx.simulate_keystrokes(keys);
        h.cx.run_until_parked();
        assert_eq!(h.user_commands(), [], "{keys}");
        assert!(h.cx.debug_bounds("confirm").is_none(), "{keys}");
    }
    let (h, command) = ask_to_move(cx).await;
    h.cx.simulate_keystrokes("tab enter");
    h.cx.run_until_parked();
    assert_eq!(h.user_commands(), [command]);
}

#[gpui::test]
async fn nothing_takes_the_focus_from_the_question(cx: &mut TestAppContext) {
    let (h, _) = ask_to_move(cx).await;
    h.cx.simulate_keystrokes("tab");
    // A page's popup opens meanwhile: the app focuses it and hands over a new state.
    let popup = h.cx.update(|_, cx| cx.focus_handle());
    h.cx.update(|window, cx| {
        window.focus(&popup, cx);
        window.refresh();
    });
    h.cx.run_until_parked();
    assert!(!h.cx.update(|window, _| popup.is_focused(window)));
    // Back on Cancel, whatever was chosen before.
    h.cx.simulate_keystrokes("enter");
    h.cx.run_until_parked();
    assert_eq!(h.user_commands(), []);
    assert!(h.cx.debug_bounds("confirm").is_none());
    // The popup is the newest page: it gets the focus back.
    assert!(h.cx.update(|window, _| popup.is_focused(window)));
}

#[gpui::test]
async fn deleting_a_space_from_the_command_bar_asks_first(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_input("new space");
    h.cx.simulate_keystrokes("down enter ctrl-l");
    h.cx.simulate_input("delete this space");
    h.cx.simulate_keystrokes("down enter");
    h.cx.run_until_parked();
    assert_eq!(h.state.borrow().spaces.len(), 2, "asked first");
    h.cx.simulate_keystrokes("tab enter");
    h.cx.run_until_parked();
    let state = h.state.borrow();
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.active_space_id, state.spaces[0].id);
}

#[gpui::test]
async fn a_tab_outside_the_split_shows_alone(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example", "c.example"]);
    let space = &state.spaces[0];
    let (a, b, c) = (
        space.tabs[0].id.clone(),
        space.tabs[1].id.clone(),
        space.tabs[2].id.clone(),
    );
    state.apply(split(&a, &b, 0.5)).unwrap();
    state.apply(activate(&b)).unwrap();
    let h = open(state, cx).await;
    assert!(h.cx.debug_bounds("split-left").is_some());

    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(h.user_commands(), [activate(&c)]);
    assert!(h.cx.debug_bounds("split-left").is_none(), "c shows alone");
    assert!(
        h.state.borrow().spaces[0].split.is_some(),
        "the split is kept"
    );

    // Back to a split tab: the split shows again.
    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(h.user_commands()[1], activate(&a));
    assert!(h.cx.debug_bounds("split-left").is_some());
}

#[gpui::test]
async fn f12_and_ctrl_shift_i_open_devtools(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["example.com"]), cx).await;
    h.cx.simulate_keystrokes("f12");
    h.cx.simulate_keystrokes("ctrl-shift-i");
    assert_eq!(
        h.user_commands(),
        [Command::OpenDevTools, Command::OpenDevTools]
    );
}

#[gpui::test]
async fn a_fullscreen_page_gets_a_notice(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["example.com"]), cx).await;
    assert!(h.cx.debug_bounds("fullscreen-notice").is_none());
    h.chrome
        .update(h.cx, |chrome, cx| chrome.set_fullscreen(true, cx));
    h.cx.run_until_parked();
    let notice = h.cx.debug_bounds("fullscreen-notice").unwrap();
    let address = h.cx.debug_bounds("address").unwrap();
    assert!(
        notice.top() >= address.bottom(),
        "the address stays visible"
    );
    h.chrome
        .update(h.cx, |chrome, cx| chrome.set_fullscreen(false, cx));
    h.cx.run_until_parked();
    assert!(h.cx.debug_bounds("fullscreen-notice").is_none());
}

/// Counts the `ExitFullscreen` requests the chrome emits.
fn count_exits(h: &mut Harness<'_>) -> Rc<RefCell<usize>> {
    let exits = Rc::new(RefCell::new(0));
    let counter = exits.clone();
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, _: &ExitFullscreen, _| {
            *counter.borrow_mut() += 1
        })
        .detach()
    });
    exits
}

#[gpui::test]
async fn escape_leaves_fullscreen_while_the_chrome_has_focus(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["example.com"]), cx).await;
    let exits = count_exits(&mut h);
    // Not fullscreen: Escape is the page's key, the chrome asks for nothing.
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*exits.borrow(), 0);

    h.chrome
        .update(h.cx, |chrome, cx| chrome.set_fullscreen(true, cx));
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*exits.borrow(), 1);
    assert_eq!(h.user_commands(), []);

    // The page left fullscreen: Escape is the page's key again.
    h.chrome
        .update(h.cx, |chrome, cx| chrome.set_fullscreen(false, cx));
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*exits.borrow(), 1);
}

#[gpui::test]
async fn escape_leaves_fullscreen_after_the_notice_is_gone(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["example.com"]), cx).await;
    let exits = count_exits(&mut h);
    h.chrome
        .update(h.cx, |chrome, cx| chrome.set_fullscreen(true, cx));
    h.cx.executor().advance_clock(Duration::from_secs(60));
    h.cx.run_until_parked();
    assert!(h.cx.debug_bounds("fullscreen-notice").is_none());
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*exits.borrow(), 1);
}

#[gpui::test]
async fn escape_closes_the_bar_and_leaves_fullscreen(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["example.com"]), cx).await;
    let exits = count_exits(&mut h);
    h.chrome
        .update(h.cx, |chrome, cx| chrome.set_fullscreen(true, cx));
    h.cx.simulate_keystrokes("ctrl-l");
    assert!(h.bar_open());
    h.cx.simulate_keystrokes("escape");
    assert!(!h.bar_open());
    assert_eq!(*exits.borrow(), 1);
}

fn dialog(kind: DialogKind, message: &str) -> DialogRequest {
    DialogRequest {
        kind,
        url: "https://a.example/path?secret=1".into(),
        page_url: "https://a.example/".into(),
        message: message.into(),
        default_prompt: "Ada".into(),
    }
}

/// Collects the `DialogReply`s the chrome emits.
fn replies(h: &mut Harness<'_>) -> Rc<RefCell<Vec<DialogReply>>> {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let log = replies.clone();
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, reply: &DialogReply, _| {
            log.borrow_mut().push(reply.clone())
        })
        .detach()
    });
    replies
}

/// Shows a dialog as if keyboard focus was in the tab's page.
fn show(h: &mut Harness<'_>, tab: &str, request: DialogRequest) -> Option<bool> {
    show_with(h, tab, request, true)
}

fn show_with(
    h: &mut Harness<'_>,
    tab: &str,
    request: DialogRequest,
    page_focused: bool,
) -> Option<bool> {
    let (tab, chrome) = (tab.to_owned(), h.chrome.clone());
    let answer = h.cx.update(|window, cx| {
        chrome.update(cx, |chrome, cx| {
            chrome.show_dialog(&tab, request, page_focused, window, cx)
        })
    });
    h.cx.run_until_parked();
    answer
}

fn dialog_focused(h: &mut Harness<'_>, tab: &str) -> bool {
    let chrome = h.chrome.clone();
    h.cx.update(|window, cx| chrome.read(cx).is_dialog_focused(tab, window, cx))
}

fn click(h: &mut Harness<'_>, selector: String) {
    let selector: &'static str = selector.leak();
    let bounds =
        h.cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} not drawn"));
    h.cx.simulate_click(bounds.center(), Modifiers::none());
}

#[gpui::test]
async fn a_dialog_is_modal_to_its_tab_only(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let replies = replies(&mut h);
    assert_eq!(show(&mut h, &ids[1], dialog(DialogKind::Alert, "Hi")), None);
    let selector: &'static str = format!("dialog-{}", ids[1]).leak();
    assert!(h.cx.debug_bounds(selector).is_some());

    // The chrome stays usable: switch to the other tab, which has no dialog.
    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(h.user_commands(), [activate(&ids[0])]);
    assert!(h.cx.debug_bounds(selector).is_none());
    h.cx.simulate_keystrokes("ctrl-t");
    assert!(h.bar_open());
    h.cx.simulate_keystrokes("escape");

    // Back on the tab, the dialog is still waiting.
    h.cx.simulate_keystrokes("ctrl-tab");
    assert!(h.cx.debug_bounds(selector).is_some());
    assert_eq!(*replies.borrow(), []);
    click(&mut h, format!("dialog-ok-{}", ids[1]));
    assert_eq!(
        *replies.borrow(),
        [DialogReply {
            tab_id: ids[1].clone(),
            accept: true,
            input: String::new(),
            password: String::new(),
        }]
    );
    assert!(h.cx.debug_bounds(selector).is_none());
}

#[gpui::test]
async fn a_prompt_answers_with_the_typed_text_and_escape_cancels(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    show(&mut h, &id, dialog(DialogKind::Prompt, "Name?"));
    // The field has focus with the default selected: typing replaces it.
    h.cx.simulate_input("Grace");
    h.cx.simulate_keystrokes("enter");
    show(&mut h, &id, dialog(DialogKind::Confirm, "Sure?"));
    h.cx.simulate_keystrokes("escape");
    assert_eq!(
        *replies.borrow(),
        [
            DialogReply {
                tab_id: id.clone(),
                accept: true,
                input: "Grace".into(),
                password: String::new(),
            },
            DialogReply {
                tab_id: id.clone(),
                accept: false,
                input: String::new(),
                password: String::new(),
            }
        ]
    );
    assert!(!h.chrome.read_with(h.cx, |c, _| c.has_dialog(&id)));
}

#[gpui::test]
async fn repeated_dialogs_can_be_blocked(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    show(&mut h, &id, dialog(DialogKind::Alert, "1"));
    let block: &'static str = format!("dialog-block-{id}").leak();
    assert!(
        h.cx.debug_bounds(block).is_none(),
        "not on the first dialog"
    );
    h.cx.simulate_keystrokes("enter");
    assert_eq!(replies.borrow().len(), 1);

    show(&mut h, &id, dialog(DialogKind::Confirm, "2"));
    click(&mut h, block.to_owned());
    click(&mut h, format!("dialog-cancel-{id}"));
    assert_eq!(replies.borrow().len(), 2);
    // Blocked: answered at once, nothing drawn; "Leave site?" never traps the user.
    assert_eq!(
        show(&mut h, &id, dialog(DialogKind::Confirm, "3")),
        Some(false)
    );
    assert_eq!(
        show(&mut h, &id, dialog(DialogKind::Leave { reload: false }, "")),
        Some(true)
    );
    assert!(!h.chrome.read_with(h.cx, |c, _| c.has_dialog(&id)));
}

#[gpui::test]
async fn the_box_against_more_dialogs_is_ticked_with_the_keyboard(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    // The last tab is active.
    for (id, key) in [(&ids[1], "space"), (&ids[0], "enter")] {
        show(&mut h, id, dialog(DialogKind::Confirm, "1"));
        press(&mut h, "escape");
        // Ticked and unticked, then ticked: OK has the focus, the box comes next.
        for (keys, blocked) in [([key, key].as_slice(), false), (&[key], true)] {
            show(&mut h, id, dialog(DialogKind::Confirm, "2"));
            press(&mut h, "tab");
            for key in keys {
                press(&mut h, key);
            }
            assert!(h.chrome.read_with(h.cx, |c, _| c.has_dialog(id)), "{key}");
            press(&mut h, "escape");
            let next = show(&mut h, id, dialog(DialogKind::Confirm, "3"));
            assert_eq!(next, blocked.then_some(false), "{key}");
            press(&mut h, "escape");
        }
        h.cx.simulate_keystrokes("ctrl-shift-tab");
        h.cx.run_until_parked();
    }
}

const SIGN_IN: DialogKind = DialogKind::SignIn { proxy: false };

#[gpui::test]
async fn a_sign_in_answers_with_user_name_and_password(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    show(&mut h, &id, dialog(SIGN_IN, ""));
    h.cx.simulate_input("ada");
    // Without a password, Enter goes on to its field instead of sending half an answer.
    h.cx.simulate_keystrokes("enter");
    assert_eq!(replies.borrow().len(), 0);
    h.cx.simulate_input("s3cret");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(replies.borrow().len(), 1);
    {
        let replies = replies.borrow();
        let reply = &replies[0];
        assert!(reply.accept);
        assert_eq!(
            (reply.input.as_str(), reply.password.as_str()),
            ("ada", "s3cret")
        );
    }

    // Asked again (wrong password): empty fields; Tab moves from one to the other and back.
    show(&mut h, &id, dialog(SIGN_IN, ""));
    h.cx.simulate_keystrokes("tab");
    h.cx.simulate_input("pass");
    h.cx.simulate_keystrokes("shift-tab");
    h.cx.simulate_input("user");
    click(&mut h, format!("dialog-ok-{id}"));
    {
        let replies = replies.borrow();
        let reply = &replies[1];
        assert_eq!(
            (reply.input.as_str(), reply.password.as_str()),
            ("user", "pass")
        );
    }

    show(&mut h, &id, dialog(SIGN_IN, ""));
    h.cx.simulate_input("ada");
    h.cx.simulate_keystrokes("escape");
    assert!(!replies.borrow()[2].accept);
    assert!(!h.chrome.read_with(h.cx, |c, _| c.has_dialog(&id)));
}

#[gpui::test]
async fn tab_stays_inside_a_dialog(cx: &mut TestAppContext) {
    // The page beneath is a tab stop too, and it still runs behind a sign-in.
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    for kind in [SIGN_IN, DialogKind::Prompt, DialogKind::Alert] {
        for keys in ["tab", "shift-tab"] {
            show(&mut h, &id, dialog(kind, "x"));
            for _ in 0..7 {
                h.cx.simulate_keystrokes(keys);
                assert!(dialog_focused(&mut h, &id), "{kind:?} {keys}");
            }
            h.chrome.update(h.cx, |c, cx| c.close_dialog(&id, cx));
        }
    }
    // Four stops: user name, password, Cancel, Sign in.
    show(&mut h, &id, dialog(SIGN_IN, ""));
    h.cx.simulate_keystrokes("shift-tab shift-tab enter");
    assert!(!replies.borrow()[0].accept, "Cancel is second to last");
}

#[gpui::test]
async fn a_page_cannot_swap_the_sign_in_for_its_own_prompt(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    show(&mut h, &id, dialog(SIGN_IN, ""));
    h.cx.simulate_input("ada");
    assert_eq!(
        show(&mut h, &id, dialog(DialogKind::Prompt, "Name?")),
        Some(false)
    );
    h.cx.simulate_keystrokes("tab");
    h.cx.simulate_input("s3cret");
    h.cx.simulate_keystrokes("enter");
    let replies = replies.borrow();
    assert_eq!(
        (replies[0].input.as_str(), replies[0].password.as_str()),
        ("ada", "s3cret")
    );
}

#[gpui::test]
async fn a_sign_in_of_a_hidden_tab_does_not_take_the_focus(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    show_with(&mut h, &ids[0], dialog(SIGN_IN, ""), false);
    assert!(!dialog_focused(&mut h, &ids[0]));
    let selector: &'static str = format!("dialog-{}", ids[0]).leak();
    assert!(h.cx.debug_bounds(selector).is_none());
    // Shown and focused with its tab.
    h.cx.simulate_keystrokes("ctrl-tab");
    h.cx.run_until_parked();
    assert!(h.cx.debug_bounds(selector).is_some());
    assert!(dialog_focused(&mut h, &ids[0]));
}

#[gpui::test]
async fn a_dialog_shown_by_a_page_does_not_take_the_focus(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    show_with(&mut h, &ids[0], dialog(SIGN_IN, ""), false);
    let mut state = h.chrome.read_with(h.cx, |c, _| c.state().clone());
    state.spaces[0].active_tab_id = Some(ids[0].clone());
    h.chrome.update(h.cx, |c, cx| {
        c.set_state(state, cx);
        c.keep_focus_from_dialogs();
    });
    h.cx.run_until_parked();
    let selector: &'static str = format!("dialog-{}", ids[0]).leak();
    assert!(h.cx.debug_bounds(selector).is_some());
    assert!(!dialog_focused(&mut h, &ids[0]));
}

#[gpui::test]
async fn tab_does_nothing_after_a_page_ended_a_sign_in(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let resting = |h: &mut Harness<'_>| {
        let chrome = h.chrome.clone();
        h.cx.update(|window, cx| chrome.read(cx).is_focus_resting(window))
    };
    h.chrome
        .update_in(h.cx, |c, window, cx| c.rest_focus(window, cx));
    h.cx.run_until_parked();
    for key in ["tab", "shift-tab", "enter", "a"] {
        h.cx.simulate_keystrokes(key);
        assert!(resting(&mut h), "{key}");
    }
    // Shortcuts work, and Escape gives Tab back.
    h.cx.simulate_keystrokes("ctrl-l");
    assert!(h.bar_open());
    h.cx.simulate_keystrokes("escape");
    assert!(!h.bar_open() && resting(&mut h));
    h.cx.simulate_keystrokes("escape");
    assert!(!resting(&mut h));
    let before = h.cx.update(|window, cx| window.focused(cx));
    h.cx.simulate_keystrokes("tab");
    assert_ne!(h.cx.update(|window, cx| window.focused(cx)), before);
}

#[gpui::test]
async fn closing_the_tab_drops_its_dialog(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    show(&mut h, &id, dialog(DialogKind::Leave { reload: false }, ""));
    // Ctrl+W still closes the tab while its dialog is open.
    h.cx.simulate_keystrokes("ctrl-w");
    assert_eq!(
        h.user_commands(),
        [Command::CloseTab { tab_id: id.clone() }]
    );
    assert!(!h.chrome.read_with(h.cx, |c, _| c.has_dialog(&id)));
}

#[gpui::test]
async fn a_page_reset_hides_the_dialog(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    show(&mut h, &id, dialog(DialogKind::Alert, "x"));
    h.chrome.update(h.cx, |c, cx| c.close_dialog(&id, cx));
    h.cx.run_until_parked();
    let selector: &'static str = format!("dialog-{id}").leak();
    assert!(h.cx.debug_bounds(selector).is_none());
    assert_eq!(*replies.borrow(), []);
}

#[gpui::test]
async fn in_split_view_a_dialog_covers_only_its_half(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let command = split(&ids[1], &ids[0], 0.5);
    let state = {
        let mut state = h.state.borrow().clone();
        state.apply(command).unwrap();
        state
    };
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    h.cx.run_until_parked();
    // The active tab (b, left) asks.
    show(&mut h, &ids[1], dialog(DialogKind::Confirm, "?"));
    let scrim: &'static str = format!("dialog-{}", ids[1]).leak();
    let dialog = h.bounds(scrim);
    let (left, right) = (h.bounds("split-left"), h.bounds("split-right"));
    assert!(left.contains(&dialog.center()), "{dialog:?} in {left:?}");
    assert!(dialog.origin.x + dialog.size.width <= left.origin.x + left.size.width);
    // The other half's tab is still usable: a click there activates it.
    h.cx.simulate_click(right.center(), Modifiers::none());
    assert_eq!(h.user_commands().last(), Some(&activate(&ids[0])));
}

#[gpui::test]
async fn leaving_a_split_tab_from_the_bar_does_not_focus_its_dialog(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let state = {
        let mut state = h.state.borrow().clone();
        state.apply(split(&ids[1], &ids[0], 0.5)).unwrap();
        state
    };
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    h.cx.run_until_parked();
    // b (left, active) asks while the command bar has the focus, then Ctrl+Tab goes to a.
    h.cx.simulate_keystrokes("ctrl-l");
    show_with(&mut h, &ids[1], dialog(DialogKind::Confirm, "?"), false);
    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(h.user_commands().last(), Some(&activate(&ids[0])));
    assert!(
        !dialog_focused(&mut h, &ids[1]),
        "Enter would answer b's dialog while a is active"
    );
}

#[gpui::test]
async fn long_origins_and_messages_wrap_inside_the_dialog(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let host = format!("accounts.bank.example.{}.evil.example", "x".repeat(150));
    let request = DialogRequest {
        url: format!("https://{host}/"),
        ..dialog(DialogKind::Alert, &"y".repeat(1000))
    };
    show(&mut h, &id, request);
    let leak = |s: String| -> &'static str { s.leak() };
    let panel = h.bounds(leak(format!("dialog-{id}")));
    for part in ["dialog-title", "dialog-message"] {
        let b = h.bounds(leak(format!("{part}-{id}")));
        assert!(
            b.origin.x >= panel.origin.x && b.right() <= panel.right(),
            "{part} {b:?} outside {panel:?}"
        );
        // Wrapped onto several lines, nothing cut off.
        assert!(b.size.height > px(40.), "{part} not wrapped: {b:?}");
    }
}

#[gpui::test]
async fn a_dialog_never_takes_focus_from_the_command_bar(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = replies(&mut h);
    h.cx.simulate_keystrokes("ctrl-l");
    show_with(&mut h, &id, dialog(DialogKind::Confirm, "?"), false);
    assert!(!dialog_focused(&mut h, &id));
    // Typing still goes to the bar; Enter there answers nothing.
    h.cx.simulate_input("x");
    assert!(h.bar_open());
    assert_eq!(*replies.borrow(), []);
    // Closing the bar returns focus to the tab, which means its dialog.
    h.cx.simulate_keystrokes("escape");
    assert!(!h.bar_open());
    assert!(dialog_focused(&mut h, &id));
    h.cx.simulate_keystrokes("escape");
    assert_eq!(replies.borrow().len(), 1, "Escape reached the dialog");

    // Focus elsewhere in the chrome: clicking the dialog gives it focus.
    show_with(&mut h, &id, dialog(DialogKind::Confirm, "?"), false);
    let chrome = h.chrome.clone();
    h.cx.update(|window, cx| window.focus(&chrome.focus_handle(cx), cx));
    assert!(!dialog_focused(&mut h, &id));
    let panel = h.bounds(format!("dialog-{id}").leak());
    h.cx.simulate_click(
        point(panel.origin.x + px(8.), panel.origin.y + px(8.)),
        Modifiers::none(),
    );
    assert!(dialog_focused(&mut h, &id));
}

#[gpui::test]
async fn a_dialog_in_the_other_half_waits_until_its_tab_is_activated(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let state = {
        let mut state = h.state.borrow().clone();
        state.apply(split(&ids[1], &ids[0], 0.5)).unwrap();
        state
    };
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    h.cx.run_until_parked();
    // The user works in the left half (b); the page on the right (a) asks.
    show_with(
        &mut h,
        &ids[0],
        dialog(DialogKind::Prompt, "Password?"),
        false,
    );
    assert!(
        h.cx.debug_bounds(format!("dialog-{}", ids[0]).leak())
            .is_some()
    );
    assert!(!dialog_focused(&mut h, &ids[0]));
    // Activating its tab gives it focus.
    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(h.user_commands().last(), Some(&activate(&ids[0])));
    assert!(dialog_focused(&mut h, &ids[0]));
}

#[gpui::test]
async fn the_bar_shows_the_address_and_opens_the_command_bar(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example/long/path"]), cx).await;
    let (address, host) = (h.bounds("address"), h.bounds("address-host"));
    let (_, y, _, _) = card(&h);
    assert!(f32::from(address.bottom()) <= y, "above the page");
    assert!(host.size.width > px(0.) && address.contains(&host.center()));
    click(&mut h, "address".into());
    assert!(h.bar_open());
    h.cx.simulate_keystrokes("enter");
    let input = "https://a.example/long/path".into();
    assert_eq!(h.user_commands(), [Command::Navigate { input }]);
    // Without a tab there is no page to act on.
    h.cx.simulate_keystrokes("ctrl-w");
    assert!(h.cx.debug_bounds("address").is_none());
}

#[gpui::test]
async fn a_long_host_stays_inside_the_address(cx: &mut TestAppContext) {
    let url = format!("{}.example/{}", "sub.".repeat(60), "p".repeat(300));
    let mut h = open(state_with_tabs(&[&url]), cx).await;
    let (address, host) = (h.bounds("address"), h.bounds("address-host"));
    assert!(host.right() <= address.right(), "{host:?} in {address:?}");
    let (x, _, width, _) = card(&h);
    let shield = h.bounds("shield");
    assert!(f32::from(shield.right()) <= x + width, "{shield:?}");
}

#[gpui::test]
async fn a_button_starts_and_ends_split_view(cx: &mut TestAppContext) {
    // Nothing to split with.
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    assert!(!shown(&mut h, "split"));
    let mut state = state_with_tabs(&["a.example", "b.example", "c.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    let mut h = open(state.clone(), cx).await;
    assert!(!shown(&mut h, "tab-split-0"));
    // It asks for the other tab: Enter takes the first, and typing finds another.
    let at = h.bounds("split").center();
    h.cx.simulate_mouse_move(at, None, Modifiers::none());
    click(&mut h, "split".into());
    assert!(h.bar_open());
    // A quick click, and the pointer stays: no tooltip over what it opened.
    h.cx.executor().advance_clock(Duration::from_secs(2));
    h.cx.run_until_parked();
    assert!(!shown(&mut h, "tooltip"));
    h.cx.simulate_keystrokes("enter");
    assert_eq!(h.user_commands(), [split(&ids[2], &ids[0], 0.5)]);
    h.sent.borrow_mut().clear();
    // The chosen tabs are marked in the list, the button of a half ends it with that page.
    state.apply(split(&ids[2], &ids[0], 0.5)).unwrap();
    h.cx.update(|_, cx| {
        h.chrome
            .update(cx, |chrome, cx| chrome.set_state(state, cx))
    });
    assert!(shown(&mut h, "tab-split-0") && shown(&mut h, "tab-split-2"));
    assert!(!shown(&mut h, "tab-split-1"));
    h.cx.simulate_resize(gpui::size(px(1400.), px(800.)));
    h.sent.borrow_mut().clear();
    click(&mut h, "split-other".into());
    assert_eq!(
        h.user_commands(),
        [activate(&ids[0]), Command::Split { split: None }]
    );
}

#[gpui::test]
async fn typing_after_the_split_button_finds_the_other_tab(cx: &mut TestAppContext) {
    let state = state_with_tabs(&["a.example", "b.example", "c.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    let mut h = open(state, cx).await;
    click(&mut h, "split".into());
    h.cx.simulate_input("b.ex");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(h.user_commands(), [split(&ids[2], &ids[1], 0.5)]);
}

#[gpui::test]
async fn a_new_split_view_replaces_one_that_is_not_on_screen(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example", "c.example", "d.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    state.apply(split(&ids[0], &ids[1], 0.5)).unwrap();
    state.apply(activate(&ids[2])).unwrap();
    // A pinned tab carries the sign too.
    let pin = Command::MoveTab {
        tab_id: ids[0].clone(),
        to_space_id: state.active_space_id.clone(),
        index: 0,
        pinned: true,
    };
    state.apply(pin).unwrap();
    let mut h = open(state, cx).await;
    assert!(shown(&mut h, "pinned-split-0"));
    // The menu of another tab offers it, as the button does.
    right_click(&mut h, "tab-row-2");
    click(&mut h, "tab-menu-1".into());
    assert_eq!(h.user_commands(), [split(&ids[2], &ids[3], 0.5)]);
}

#[gpui::test]
async fn the_split_button_leaves_the_focus_where_it_was(cx: &mut TestAppContext) {
    let state = state_with_tabs(&["a.example", "b.example"]);
    let mut h = open(state, cx).await;
    let focused = h.cx.update(|window, cx| window.focused(cx));
    click(&mut h, "split".into());
    h.cx.simulate_keystrokes("escape");
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), focused);
}

#[gpui::test]
async fn in_split_view_each_page_has_its_own_bar(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    state.apply(split(&ids[0], &ids[1], 0.5)).unwrap();
    state.apply(activate(&ids[1])).unwrap();
    let mut h = open(state, cx).await;
    let (left, right) = (h.bounds("split-left"), h.bounds("split-right"));
    let (own, other) = (h.bounds("address"), h.bounds("address-other"));
    assert!(own.left() > right.left() && own.bottom() <= right.top());
    assert!(other.right() < left.right() && other.bottom() <= left.top());
    // A button on the other half means that half's page.
    click(&mut h, "reload-other".into());
    assert_eq!(h.user_commands(), [activate(&ids[0]), Command::Reload]);
    h.sent.borrow_mut().clear();
    // Its address opens the command bar with that address.
    click(&mut h, "address-other".into());
    assert!(h.bar_open());
    h.cx.simulate_keystrokes("enter");
    let input = "https://b.example/".into();
    assert_eq!(
        h.user_commands(),
        [activate(&ids[1]), Command::Navigate { input }]
    );
    // From the keyboard too, without the click that activates a half.
    h.sent.borrow_mut().clear();
    click(&mut h, "back".into());
    h.cx.simulate_keystrokes("ctrl-tab enter");
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    h.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    assert_eq!(
        h.user_commands(),
        [
            Command::GoBack,
            activate(&ids[0]),
            activate(&ids[1]),
            Command::GoBack
        ]
    );
}

#[gpui::test]
async fn a_narrow_half_keeps_room_for_its_address(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    state.apply(split(&ids[0], &ids[1], 0.2)).unwrap();
    state.apply(activate(&ids[0])).unwrap();
    let mut h = open(state, cx).await;
    h.cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    h.cx.run_until_parked();
    let address = h.bounds("address");
    assert!(address.size.width > px(100.), "{address:?}");
    assert!(h.bounds("address-host").size.width > px(40.));
    assert!(h.cx.debug_bounds("reload").is_some() && h.cx.debug_bounds("shield").is_some());
    assert!(h.cx.debug_bounds("back").is_none() && h.cx.debug_bounds("bookmark").is_none());
    assert!(h.cx.debug_bounds("split").is_none());
    // In a very small window the address stays alone.
    h.cx.simulate_resize(gpui::size(px(800.), px(600.)));
    h.cx.run_until_parked();
    assert!(h.bounds("address").size.width > px(60.));
    assert!(h.cx.debug_bounds("reload").is_none() && h.cx.debug_bounds("shield").is_none());
    h.cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    h.cx.run_until_parked();
    // The wide half has all of them.
    assert!(h.cx.debug_bounds("back-other").is_some());
    // The active page asks: the prompt lies over that page, not over its neighbour.
    show_device_prompt(&mut h, &ids[0], CAMERA);
    let (prompt, page) = (h.bounds("devices"), h.bounds("split-left"));
    assert!(page.contains(&prompt.origin) && prompt.right() <= page.right());
}

#[gpui::test]
async fn a_prompt_that_moved_with_its_half_waits_again(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    state.apply(split(&ids[0], &ids[1], 0.5)).unwrap();
    state.apply(activate(&ids[0])).unwrap();
    let mut h = open(state, cx).await;
    let replies = ask_for_devices(&mut h, &ids[0], CAMERA);
    wait_out_the_input_delay(&mut h);
    // The page in the other half closes itself, and this one gets the whole card.
    let tab_id = ids[1].clone();
    h.chrome
        .update(h.cx, |_, cx| cx.emit(Command::CloseTab { tab_id }));
    h.cx.run_until_parked();
    click(&mut h, "devices-allow".into());
    assert!(replies.borrow().is_empty());
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-allow".into());
    assert_eq!(replies.borrow().len(), 1);
}

#[gpui::test]
async fn in_split_view_the_page_keys_go_to_the_half_whose_bar_has_the_focus(
    cx: &mut TestAppContext,
) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    state.apply(split(&ids[0], &ids[1], 0.5)).unwrap();
    state.apply(activate(&ids[1])).unwrap();
    let mut h = open(state, cx).await;
    let zoom = Command::Zoom { zoom: Zoom::In };
    for (key, command) in [
        ("f5", Command::Reload),
        ("ctrl-r", Command::Reload),
        ("ctrl-+", zoom),
        ("alt-left", Command::GoBack),
        ("alt-right", Command::GoForward),
    ] {
        // The click leaves the focus on the button; Ctrl+Tab makes the other half the active one.
        click(&mut h, "reload".into());
        h.cx.simulate_keystrokes("ctrl-tab");
        let other = h.state.borrow().spaces[0].active_tab_id.clone().unwrap();
        let owner = ids.iter().find(|id| **id != other).unwrap();
        h.sent.borrow_mut().clear();
        h.cx.simulate_keystrokes(key);
        assert_eq!(h.user_commands(), [activate(owner), command], "{key}");
        h.sent.borrow_mut().clear();
    }
    // The split view button is in the bar too, and a new state leaves the focus on it.
    click(&mut h, "bookmark".into());
    h.cx.simulate_keystrokes("tab");
    let focused = h.cx.update(|window, cx| window.focused(cx));
    let mut state = h.state.borrow().clone();
    let owner = state.spaces[0].active_tab_id.clone().unwrap();
    state.tab_mut(&owner).unwrap().title = "Another title".into();
    *h.state.borrow_mut() = state.clone();
    h.cx.update(|_, cx| {
        h.chrome
            .update(cx, |chrome, cx| chrome.set_state(state, cx))
    });
    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), focused);
    h.sent.borrow_mut().clear();
    h.cx.simulate_keystrokes("f5");
    assert_eq!(h.user_commands(), [activate(&owner), Command::Reload]);
}

#[gpui::test]
async fn closing_the_bar_after_a_click_on_the_address_leaves_the_focus(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let focused = h.cx.update(|window, cx| window.focused(cx));
    click(&mut h, "address".into());
    h.cx.simulate_keystrokes("escape");
    assert!(!h.bar_open());
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), focused);
}

#[gpui::test]
async fn ctrl_d_toggles_the_bookmark_and_the_star_follows(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["example.com"]), cx).await;
    assert!(
        h.cx.debug_bounds("bookmark").is_some(),
        "star for a web page"
    );
    h.cx.simulate_keystrokes("ctrl-d");
    assert_eq!(h.user_commands(), [Command::ToggleBookmark]);
    assert_eq!(h.state.borrow().spaces[0].bookmarks.len(), 1);
    click(&mut h, "bookmark".into());
    assert!(h.state.borrow().spaces[0].bookmarks.is_empty());
}

#[gpui::test]
async fn no_bookmark_star_without_a_web_page(cx: &mut TestAppContext) {
    let h = open(State::default(), cx).await;
    assert!(h.cx.debug_bounds("bookmark").is_none());
    h.cx.simulate_keystrokes("ctrl-d");
    assert!(h.user_commands().is_empty());
}

#[gpui::test]
async fn command_bar_finds_history_and_opens_it(cx: &mut TestAppContext) {
    let mut initial = state_with_tabs(&["example.com"]);
    let tab = initial.spaces[0].tabs[0].id.clone();
    initial.tab_mut(&tab).unwrap().url = "https://docs.rs/".into();
    let mut history = suvo_model::History::default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    history.record(&initial, &tab, now).unwrap();
    initial.tab_mut(&tab).unwrap().title = "Docs.rs".into();
    history.retitle(&initial, &tab).unwrap();
    let current = initial.tab_mut(&tab).unwrap();
    current.url = "https://example.com/".into();
    current.title = "Example".into();

    let h = open(initial, cx).await;
    let history = Rc::new(RefCell::new(history));
    h.chrome
        .update(h.cx, |chrome, _| chrome.set_history(history.clone()));
    h.cx.simulate_keystrokes("ctrl-t");
    h.cx.simulate_input("docs");
    h.cx.simulate_keystrokes("down enter");
    assert_eq!(
        h.user_commands(),
        [Command::NewTab {
            input: Some("https://docs.rs/".into())
        }]
    );
}

/// Shows "Play protected content?" for `tab` (as the app does) and collects the replies.
fn protected_prompt(
    h: &mut Harness<'_>,
    tab: &str,
    origin: &str,
) -> Rc<RefCell<Vec<ProtectedContentReply>>> {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let log = replies.clone();
    let chrome = h.chrome.clone();
    let prompts = [(tab.to_owned(), origin.to_owned())].into_iter().collect();
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, reply: &ProtectedContentReply, _| {
            log.borrow_mut().push(reply.clone())
        })
        .detach();
        chrome.update(cx, |c, cx| c.set_protected_content_prompts(prompts, cx));
    });
    h.cx.run_until_parked();
    replies
}

fn reply(tab: &str, allow: bool) -> ProtectedContentReply {
    ProtectedContentReply {
        tab_id: tab.into(),
        allow,
    }
}

/// Presses keys one after the other, down and up: GPUI presses a button when the key comes up.
fn press(h: &mut Harness<'_>, keys: &'static str) {
    for key in keys.split(' ') {
        h.cx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        h.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    }
}

fn wait_out_the_input_delay(h: &mut Harness<'_>) {
    std::thread::sleep(PROMPT_INPUT_DELAY + Duration::from_millis(50));
    h.cx.run_until_parked();
}

#[gpui::test]
async fn the_protected_content_prompt_names_the_origin_of_the_active_tab_only(
    cx: &mut TestAppContext,
) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    h.cx.simulate_accessibility_activation();
    let ids = tab_ids(&h);
    protected_prompt(&mut h, &ids[0], "https://a.example");
    // b.example is active: a's prompt is not drawn.
    assert!(h.cx.debug_bounds("protected-content").is_none());
    h.cx.simulate_keystrokes("ctrl-shift-tab");
    h.cx.run_until_parked();
    assert!(h.cx.debug_bounds("protected-content").is_some());
    let json =
        h.cx.update(|window, _| window.debug_a11y_tree_json())
            .expect("a11y tree built");
    assert!(
        json.contains("Play protected content on https://a.example?"),
        "{json}"
    );
}

#[gpui::test]
async fn the_protected_content_prompt_ignores_clicks_until_it_settled(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = protected_prompt(&mut h, &id, "https://a.example");
    // A click right after the prompt appeared (a page could time it under the pointer).
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*replies.borrow(), []);
    assert!(h.cx.debug_bounds("protected-content").is_some());
    wait_out_the_input_delay(&mut h);
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*replies.borrow(), [reply(&id, true)]);
    assert!(h.cx.debug_bounds("protected-content").is_none());
}

#[gpui::test]
async fn an_ignored_early_click_leaves_no_focus_for_a_later_key(cx: &mut TestAppContext) {
    for key in ["space", "enter"] {
        let mut h = open(state_with_tabs(&["a.example"]), cx).await;
        let id = tab_ids(&h)[0].clone();
        // Focus events need an active window (test windows start inactive).
        h.cx.update(|window, _| window.activate_window());
        let replies = protected_prompt(&mut h, &id, "https://a.example");
        // GPUI focuses a button on mouse down: the ignored click must not leave Allow focused,
        // or a later Space (video play/pause) or Enter would answer it.
        click(&mut h, "protected-content-allow".into());
        wait_out_the_input_delay(&mut h);
        press(&mut h, key);
        assert_eq!(*replies.borrow(), [], "{key}");
        assert!(h.cx.debug_bounds("protected-content").is_some(), "{key}");
        // Focus that comes back to Allow after the prompt settled counts.
        h.cx.simulate_keystrokes("tab shift-tab");
        press(&mut h, key);
        assert_eq!(*replies.borrow(), [reply(&id, true)], "{key}");
    }
}

#[gpui::test]
async fn the_input_delay_restarts_when_the_window_is_activated_again(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = protected_prompt(&mut h, &id, "https://a.example");
    wait_out_the_input_delay(&mut h);
    h.cx.deactivate_window();
    h.cx.update(|window, _| window.activate_window());
    h.cx.run_until_parked();
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*replies.borrow(), []);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*replies.borrow(), [reply(&id, true)]);
}

#[gpui::test]
async fn not_now_and_escape_answer_no(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = protected_prompt(&mut h, &id, "https://a.example");
    wait_out_the_input_delay(&mut h);
    click(&mut h, "protected-content-not-now".into());
    assert_eq!(*replies.borrow(), [reply(&id, false)]);

    // Escape on the focused prompt: Not now, without waiting.
    let replies = protected_prompt(&mut h, &id, "https://a.example");
    let bounds = h.cx.debug_bounds("protected-content-title").unwrap();
    h.cx.simulate_click(bounds.center(), Modifiers::none());
    h.cx.simulate_keystrokes("tab escape");
    assert_eq!(*replies.borrow(), [reply(&id, false)]);
}

fn set_build_outdated(h: &mut Harness<'_>, outdated: bool) {
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| chrome.update(cx, |c, cx| c.set_build_outdated(outdated, cx)));
    h.cx.run_until_parked();
}

#[gpui::test]
async fn an_outdated_build_shows_a_notice_until_it_is_dismissed(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    assert!(h.cx.debug_bounds("build-outdated").is_none());
    h.cx.simulate_accessibility_activation();
    set_build_outdated(&mut h, true);
    assert!(h.cx.debug_bounds("build-outdated").is_some());
    let json =
        h.cx.update(|window, _| window.debug_a11y_tree_json())
            .expect("a11y tree built");
    assert!(json.contains("more than 60 days old"), "{json}");
    click(&mut h, "build-outdated-dismiss".into());
    assert!(h.cx.debug_bounds("build-outdated").is_none());
    // The daily check finds the same: dismissed stays dismissed in this run.
    set_build_outdated(&mut h, true);
    assert!(h.cx.debug_bounds("build-outdated").is_none());
}

fn set_new_version(h: &mut Harness<'_>, version: Option<&str>) {
    let new = version.map(|v| (v.to_owned(), format!("https://releases.example/{v}")));
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| chrome.update(cx, |c, cx| c.set_new_version(new, cx)));
    h.cx.run_until_parked();
}

#[gpui::test]
async fn a_new_version_shows_a_notice_with_its_page(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    h.cx.simulate_accessibility_activation();
    set_build_outdated(&mut h, true);
    assert!(h.cx.debug_bounds("new-version-page").is_none());
    click(&mut h, "build-outdated-dismiss".into());
    // News for the user, although the notice about the age was dismissed.
    set_new_version(&mut h, Some("0.2.0"));
    let json =
        h.cx.update(|window, _| window.debug_a11y_tree_json())
            .expect("a11y tree built");
    assert!(json.contains("Suvo 0.2.0 is out"), "{json}");
    click(&mut h, "new-version-page".into());
    assert_eq!(
        h.user_commands(),
        [Command::NewTab {
            input: Some("https://releases.example/0.2.0".into())
        }]
    );
    click(&mut h, "build-outdated-dismiss".into());
    // The next day finds the same: dismissed stays dismissed, until there is another one.
    set_new_version(&mut h, Some("0.2.0"));
    assert!(h.cx.debug_bounds("build-outdated").is_none());
    set_new_version(&mut h, Some("0.3.0"));
    assert!(h.cx.debug_bounds("build-outdated").is_some());
    // Dismissed news must not hide the warning that comes later.
    set_build_outdated(&mut h, false);
    click(&mut h, "build-outdated-dismiss".into());
    set_build_outdated(&mut h, true);
    assert!(h.cx.debug_bounds("build-outdated").is_some());
    set_build_outdated(&mut h, false);
    set_new_version(&mut h, None);
    assert!(
        h.cx.debug_bounds("build-outdated").is_none(),
        "switched off"
    );
}

#[gpui::test]
async fn the_page_of_a_new_version_opens_by_keyboard(cx: &mut TestAppContext) {
    let opened = [Command::NewTab {
        input: Some("https://releases.example/0.2.0".into()),
    }];
    for tabs in 1..20 {
        let mut h = open(State::default(), cx).await;
        set_new_version(&mut h, Some("0.2.0"));
        h.cx.simulate_keystrokes(&format!("{}enter", "tab ".repeat(tabs)));
        h.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        if h.user_commands() == opened {
            return;
        }
    }
    panic!("Tab never reached the link");
}

fn set_downloads(
    h: &mut Harness<'_>,
    downloads: Vec<Download>,
) -> Rc<RefCell<Vec<DownloadAction>>> {
    let actions = Rc::new(RefCell::new(Vec::new()));
    let log = actions.clone();
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, action: &DownloadAction, _| {
            log.borrow_mut().push(*action)
        })
        .detach();
        chrome.update(cx, |c, cx| c.set_downloads(downloads, cx));
    });
    h.cx.run_until_parked();
    actions
}

#[gpui::test]
async fn the_downloads_panel_offers_cancel_open_and_folder_by_state(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    assert!(
        h.cx.debug_bounds("downloads").is_none(),
        "hidden while empty"
    );

    let running = Download::new(1, "big.iso", "http://127.0.0.1:8000", "/d/big.iso".into());
    let mut done = Download::new(
        2,
        "report.pdf",
        "http://127.0.0.1:8000",
        "/d/report.pdf".into(),
    );
    done.state = DownloadState::Complete;
    let mut script = Download::new(3, "run.sh", "http://127.0.0.1:8000", "/d/run.sh".into());
    script.state = DownloadState::Complete;
    let actions = set_downloads(&mut h, vec![running, done, script]);

    assert!(h.cx.debug_bounds("downloads").is_some());
    assert!(
        h.cx.debug_bounds("download-open-1").is_none(),
        "no open while running"
    );
    assert!(
        h.cx.debug_bounds("download-open-3").is_none(),
        "a script is never opened"
    );
    assert!(h.cx.debug_bounds("download-folder-3").is_some());
    click(&mut h, "download-cancel-1".into());
    click(&mut h, "download-open-2".into());
    click(&mut h, "download-folder-2".into());
    assert_eq!(
        *actions.borrow(),
        [
            DownloadAction::Cancel(1),
            DownloadAction::Open(2),
            DownloadAction::ShowInFolder(2)
        ]
    );
}

#[gpui::test]
async fn four_pinned_tabs_share_one_row_and_show_their_name(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.org", "b.org", "c.org", "d.org", "e.org"]);
    let space = &mut state.spaces[0];
    space.pinned = std::mem::take(&mut space.tabs);
    let mut h = open(state, cx).await;
    let tiles: Vec<_> = (0..5)
        .map(|i| h.bounds(format!("pinned-{i}").leak()))
        .collect();
    assert!(tiles[..4].iter().all(|t| t.top() == tiles[0].top()));
    assert!(tiles[4].top() > tiles[3].bottom());

    assert!(h.cx.debug_bounds("tooltip").is_none());
    h.cx.simulate_mouse_move(tiles[1].center(), None, Modifiers::none());
    h.cx.executor().advance_clock(Duration::from_secs(2));
    h.cx.run_until_parked();
    assert!(h.cx.debug_bounds("tooltip").is_some());
}

#[gpui::test]
async fn icon_buttons_show_their_name_while_the_pointer_rests(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.org"]), cx).await;
    for button in ["open-settings", "back", "shield", "space-0"] {
        h.cx.simulate_mouse_move(gpui::point(px(0.), px(0.)), None, Modifiers::none());
        h.cx.run_until_parked();
        assert!(h.cx.debug_bounds("tooltip").is_none(), "before {button}");
        let at = h.bounds(button).center();
        h.cx.simulate_mouse_move(at, None, Modifiers::none());
        h.cx.executor().advance_clock(Duration::from_secs(2));
        h.cx.run_until_parked();
        assert!(h.cx.debug_bounds("tooltip").is_some(), "{button}");
    }
    let line = h.cx.debug_bounds("tooltip").unwrap().size.height;
    // A long file name does not cut off what the button does.
    let mut file = Download::new(
        1,
        "quarterly report 2026 final version with all the numbers.pdf",
        "http://127.0.0.1:8000",
        "/d/report.pdf".into(),
    );
    file.state = DownloadState::Complete;
    set_downloads(&mut h, vec![file]);
    let at = h.bounds("download-folder-1").center();
    h.cx.simulate_mouse_move(at, None, Modifiers::none());
    h.cx.executor().advance_clock(Duration::from_secs(2));
    h.cx.run_until_parked();
    assert!(h.cx.debug_bounds("tooltip").unwrap().size.height > line * 1.5);
}

fn first_run() -> State {
    State {
        onboarding: true,
        ..State::default()
    }
}

fn shown(h: &mut Harness<'_>, selector: &'static str) -> bool {
    h.cx.run_until_parked();
    h.cx.debug_bounds(selector).is_some()
}

#[gpui::test]
async fn the_first_run_screen_is_done_by_keyboard_alone(cx: &mut TestAppContext) {
    let mut h = open(first_run(), cx).await;
    assert!(shown(&mut h, "onboarding"));
    // It starts on the mode; Tab goes to the search engine, then to security updates
    // and new versions.
    h.cx.simulate_keystrokes("right tab down down tab space tab space enter");
    assert_eq!(
        h.user_commands(),
        [
            Command::SetDeveloperMode { enabled: true },
            Command::SetSearchEngine {
                engine: SearchEngine::Startpage
            },
            Command::SetSearchEngine {
                engine: SearchEngine::Brave
            },
            Command::SetSecurityUpdates { enabled: true },
            Command::SetNewVersions { enabled: true },
            Command::FinishOnboarding,
        ]
    );
    assert!(!shown(&mut h, "onboarding"));
    h.cx.simulate_keystrokes("ctrl-t");
    assert!(h.bar_open(), "the browser is usable");
}

#[gpui::test]
async fn the_first_run_screen_keeps_the_defaults_on_enter(cx: &mut TestAppContext) {
    let mut h = open(first_run(), cx).await;
    // Nothing else works yet, and nothing takes the focus away.
    let page = h.cx.update(|_, cx| cx.focus_handle());
    h.cx.update(|window, cx| {
        window.focus(&page, cx);
        window.refresh();
    });
    h.cx.run_until_parked();
    h.cx.simulate_keystrokes("ctrl-t escape ctrl-, f12");
    assert!(!h.bar_open());
    assert!(shown(&mut h, "onboarding"));
    assert_eq!(h.user_commands(), []);
    h.cx.simulate_keystrokes("enter");
    assert_eq!(h.user_commands(), [Command::FinishOnboarding]);
    assert!(!shown(&mut h, "onboarding"));
    assert!(h.cx.update(|window, _| page.is_focused(window)));
    let state = h.state.borrow();
    assert!(!state.developer_mode && !state.security_updates && !state.new_versions);
    assert_eq!(state.search_engine, SearchEngine::DuckDuckGo);
}

#[gpui::test]
async fn the_first_run_screen_works_with_the_mouse(cx: &mut TestAppContext) {
    let mut h = open(first_run(), cx).await;
    for control in [
        "mode-developer",
        "engine-Kagi",
        "security-updates",
        "new-versions",
        "settings-done",
    ] {
        click(&mut h, control.into());
    }
    let state = h.state.borrow().clone();
    assert!(state.developer_mode && state.security_updates && !state.onboarding);
    assert!(state.new_versions);
    assert_eq!(state.search_engine, SearchEngine::Kagi);
    assert!(!shown(&mut h, "onboarding"));
}

#[gpui::test]
async fn settings_open_by_shortcut_command_bar_and_sidebar(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    assert!(!shown(&mut h, "settings"));
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(shown(&mut h, "settings"));
    h.cx.simulate_keystrokes("escape");
    assert!(!shown(&mut h, "settings"));
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_input("settings");
    h.cx.simulate_keystrokes("down enter");
    assert!(shown(&mut h, "settings"));
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(!shown(&mut h, "settings"));
    click(&mut h, "open-settings".into());
    assert!(shown(&mut h, "settings"));
    assert_eq!(h.user_commands(), [], "the app never hears of it");
}

#[gpui::test]
async fn the_settings_choose_the_colours_of_the_window(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    // After the mode and the search engine.
    h.cx.simulate_keystrokes("ctrl-, tab tab right");
    assert_eq!(h.state.borrow().appearance, Appearance::Dark);
    click(&mut h, "appearance-Like the desktop".into());
    assert_eq!(h.state.borrow().appearance, Appearance::Desktop);
}

#[gpui::test]
async fn settings_change_at_once_and_give_way_to_a_page(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-, tab up");
    assert_eq!(h.state.borrow().search_engine, SearchEngine::Google);
    // The command bar opens above them; Escape closes it first.
    h.cx.simulate_keystrokes("ctrl-l escape");
    assert!(shown(&mut h, "settings"));
    // Another tab, or the same one again: its page shows.
    h.cx.simulate_keystrokes("ctrl-tab");
    assert!(!shown(&mut h, "settings"));
    h.cx.simulate_keystrokes("ctrl-,");
    click(&mut h, "tab-row-0".into());
    assert!(!shown(&mut h, "settings"));
}

#[gpui::test]
async fn a_page_asked_for_outside_the_chrome_is_uncovered(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let page = h.cx.update(|_, cx| cx.focus_handle());
    // Above each other: both have to go, and neither takes the focus back from the page.
    h.cx.simulate_keystrokes("ctrl-, ctrl-l");
    assert!(shown(&mut h, "settings") && h.bar_open());
    h.cx.update(|window, cx| {
        h.chrome
            .update(cx, |chrome, cx| chrome.uncover_page(window, cx));
        window.focus(&page, cx);
    });
    h.cx.run_until_parked();
    assert!(!shown(&mut h, "settings") && !h.bar_open());
    assert!(h.cx.update(|window, _| page.is_focused(window)));
    // Nor does the menu of a tab stay.
    let row = h.bounds("tab-row-0").center();
    h.cx.simulate_mouse_down(row, gpui::MouseButton::Right, Modifiers::none());
    h.cx.run_until_parked();
    assert!(shown(&mut h, "tab-menu"));
    h.chrome.update_in(h.cx, |c, window, cx| {
        c.uncover_page(window, cx);
        c.give_focus(&page, window, cx);
    });
    h.cx.run_until_parked();
    assert!(!shown(&mut h, "tab-menu"));
    assert!(h.cx.update(|window, _| page.is_focused(window)));
}

#[gpui::test]
async fn a_page_gets_the_focus_only_after_the_command_bar(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let page = h.cx.update(|_, cx| cx.focus_handle());
    let show = |h: &mut Harness<'_>| {
        h.chrome
            .update_in(h.cx, |c, window, cx| c.give_focus(&page, window, cx))
    };
    let focused = |h: &mut Harness<'_>| h.cx.update(|window, _| page.is_focused(window));
    h.cx.simulate_keystrokes("ctrl-l");
    show(&mut h);
    assert!(h.bar_open() && !focused(&mut h));
    h.cx.simulate_keystrokes("escape");
    assert!(!h.bar_open() && focused(&mut h));
    // Without the bar at once.
    h.cx.update(|window, cx| window.blur(cx));
    show(&mut h);
    assert!(focused(&mut h));
}

#[gpui::test]
async fn a_page_does_not_end_the_rest_of_the_focus_behind_the_command_bar(cx: &mut TestAppContext) {
    let h = open(state_with_tabs(&["a.example"]), cx).await;
    let page = h.cx.update(|_, cx| cx.focus_handle());
    h.chrome
        .update_in(h.cx, |c, window, cx| c.rest_focus(window, cx));
    h.cx.simulate_keystrokes("ctrl-l");
    h.chrome
        .update_in(h.cx, |c, window, cx| c.give_focus(&page, window, cx));
    h.cx.simulate_keystrokes("escape");
    let chrome = h.chrome.clone();
    assert!(h.cx.update(|window, cx| chrome.read(cx).is_focus_resting(window)));
}

#[gpui::test]
async fn a_page_takes_no_key_from_a_tab_menu(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let row = h.bounds("tab-row-0").center();
    h.cx.simulate_mouse_down(row, gpui::MouseButton::Right, Modifiers::none());
    h.cx.run_until_parked();
    assert!(shown(&mut h, "tab-menu"));
    let page = h.cx.update(|_, cx| cx.focus_handle());
    h.chrome
        .update_in(h.cx, |c, window, cx| c.give_focus(&page, window, cx));
    h.cx.run_until_parked();
    assert!(shown(&mut h, "tab-menu"));
    assert!(!h.cx.update(|window, _| page.is_focused(window)));
}

#[gpui::test]
async fn a_page_takes_no_key_from_a_space_panel(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let page = h.cx.update(|_, cx| cx.focus_handle());
    let focused = |h: &mut Harness<'_>| h.cx.update(|window, _| page.is_focused(window));
    click(&mut h, "space-title".into());
    h.chrome
        .update_in(h.cx, |c, window, cx| c.give_focus(&page, window, cx));
    h.cx.run_until_parked();
    assert!(shown(&mut h, "space-panel") && !focused(&mut h));
    h.cx.simulate_keystrokes("escape");
    assert!(!shown(&mut h, "space-panel") && focused(&mut h));
    // The app closes it before it shows a page the user asked for elsewhere.
    click(&mut h, "space-title".into());
    assert!(shown(&mut h, "space-panel"));
    h.chrome
        .update_in(h.cx, |c, window, cx| c.close_menus(window, cx));
    h.cx.run_until_parked();
    assert!(!shown(&mut h, "space-panel") && focused(&mut h));
}

#[gpui::test]
async fn a_sign_in_ended_under_a_tab_menu_leaves_the_focus_at_rest(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    show(&mut h, &id, dialog(SIGN_IN, ""));
    let row = h.bounds("tab-row-0").center();
    h.cx.simulate_mouse_down(row, gpui::MouseButton::Right, Modifiers::none());
    h.cx.run_until_parked();
    assert!(shown(&mut h, "tab-menu") && dialog_focused(&mut h, &id));
    h.chrome.update_in(h.cx, |c, window, cx| {
        c.close_dialog(&id, cx);
        c.rest_focus(window, cx);
    });
    h.cx.run_until_parked();
    assert!(shown(&mut h, "tab-menu"));
    h.cx.simulate_keystrokes("escape");
    assert!(!shown(&mut h, "tab-menu"));
    let chrome = h.chrome.clone();
    assert!(h.cx.update(|window, cx| chrome.read(cx).is_focus_resting(window)));
}

#[gpui::test]
async fn a_dialog_of_the_tab_shown_next_waits_for_the_command_bar(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    show_with(&mut h, &ids[0], dialog(SIGN_IN, ""), false);
    h.cx.simulate_keystrokes("ctrl-l");
    // The page on screen closes itself: the other tab shows, with its dialog.
    let mut state = h.chrome.read_with(h.cx, |c, _| c.state().clone());
    state.spaces[0].active_tab_id = Some(ids[0].clone());
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    h.cx.run_until_parked();
    let bar = h.cx.update(|window, cx| window.focused(cx));
    h.cx.simulate_input("x");
    assert!(h.bar_open() && !dialog_focused(&mut h, &ids[0]));
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), bar);
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    assert!(dialog_focused(&mut h, &ids[0]));
}

#[gpui::test]
async fn a_sign_in_behind_the_command_bar_still_counts_as_focused(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    show(&mut h, &id, dialog(SIGN_IN, ""));
    h.cx.simulate_keystrokes("ctrl-l");
    assert!(dialog_focused(&mut h, &id));
    // The page ends it and asks again: neither gets the keys after the bar.
    h.chrome.update_in(h.cx, |c, window, cx| {
        c.close_dialog(&id, cx);
        c.rest_focus(window, cx);
    });
    show_with(&mut h, &id, dialog(SIGN_IN, ""), false);
    assert!(h.bar_open());
    h.cx.simulate_input("x");
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    assert!(!h.bar_open() && !dialog_focused(&mut h, &id));
    let chrome = h.chrome.clone();
    assert!(h.cx.update(|window, cx| chrome.read(cx).is_focus_resting(window)));
}

#[gpui::test]
async fn clear_data_asks_first_and_comes_back_to_the_settings(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-, shift-tab shift-tab enter");
    assert!(shown(&mut h, "confirm"));
    h.cx.simulate_keystrokes("enter");
    assert_eq!(h.user_commands(), [], "the question starts on Cancel");
    assert!(shown(&mut h, "settings"));
    h.cx.simulate_keystrokes("enter tab enter");
    h.cx.run_until_parked();
    assert_eq!(h.user_commands(), [Command::ClearBrowsingData]);
    assert!(shown(&mut h, "settings"));
}

/// The settings of a developer with two extensions; this run started with the first one.
async fn settings_with_extensions(cx: &mut TestAppContext) -> Harness<'_> {
    let mut state = state_with_tabs(&["a.example"]);
    state.developer_mode = true;
    for (folder, name) in [("/ext/react", "React"), ("/ext/vue", "Vue")] {
        let info = ExtensionInfo {
            name: name.into(),
            access: PageAccess::Every,
            ..ExtensionInfo::default()
        };
        let folder = folder.into();
        state.apply(Command::AddExtension { folder, info }).unwrap();
        if name == "React" {
            state.start_extensions();
        }
    }
    let mut h = open(state, cx).await;
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(shown(&mut h, "extension-1"));
    h
}

#[gpui::test]
async fn extensions_are_in_the_settings_only_in_developer_mode(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(shown(&mut h, "settings") && !shown(&mut h, "extensions"));
    click(&mut h, "mode-developer".into());
    assert!(shown(&mut h, "extensions"));
    assert!(!shown(&mut h, "extensions-restart"));
    // The click focused the mode; the new button comes right after it.
    h.cx.simulate_keystrokes("tab enter");
    assert_eq!(
        h.user_commands(),
        [
            Command::SetDeveloperMode { enabled: true },
            Command::ChooseExtension
        ]
    );
    click(&mut h, "mode-everyday".into());
    assert!(!shown(&mut h, "extensions"));
}

#[gpui::test]
async fn extensions_are_removed_by_keyboard(cx: &mut TestAppContext) {
    let mut h = settings_with_extensions(cx).await;
    assert!(shown(&mut h, "extensions-restart"), "Vue is new");
    // Vue goes; the focus moves to the button before it.
    h.cx.simulate_keystrokes("tab tab enter");
    assert!(!shown(&mut h, "extension-1"));
    assert!(!shown(&mut h, "extensions-restart"), "as this run started");
    h.cx.simulate_keystrokes("enter");
    assert!(!shown(&mut h, "extension-0"));
    assert!(shown(&mut h, "extensions-restart"), "React still runs");
    let removed = |folder: &str| Command::RemoveExtension {
        folder: folder.into(),
    };
    assert_eq!(
        h.user_commands(),
        [removed("/ext/vue"), removed("/ext/react")]
    );
}

#[gpui::test]
async fn running_extensions_stay_visible_after_developer_mode(cx: &mut TestAppContext) {
    let mut h = settings_with_extensions(cx).await;
    click(&mut h, "mode-everyday".into());
    assert!(shown(&mut h, "extension-0") && shown(&mut h, "extensions-restart"));
}

#[gpui::test]
async fn a_covered_protected_content_prompt_waits(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    protected_prompt(&mut h, &id, "https://a.example");
    wait_out_the_input_delay(&mut h);
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(!shown(&mut h, "protected-content"));
    h.cx.simulate_keystrokes("escape");
    assert!(shown(&mut h, "protected-content"));
    // Its input delay starts again: a click right after closing the settings does not count.
    click(&mut h, "protected-content-allow".into());
    assert!(shown(&mut h, "protected-content"));
}

/// Two tabs, the page of the active one focused as the app does it, then the settings.
async fn settings_over_a_focused_page(cx: &mut TestAppContext) -> (Harness<'_>, FocusHandle) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let page = h.cx.update(|window, cx| {
        let page = cx.focus_handle();
        window.focus(&page, cx);
        page
    });
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(shown(&mut h, "settings"));
    assert!(!h.cx.update(|window, _| page.is_focused(window)));
    (h, page)
}

#[gpui::test]
async fn leaving_the_settings_for_a_tab_frees_the_focus_before_the_app_acts(
    cx: &mut TestAppContext,
) {
    let (h, page) = settings_over_a_focused_page(cx).await;
    // The app moves the focus on from a page it hides, so that page must have it by then.
    let had_focus = Rc::new(RefCell::new(Vec::new()));
    let (log, probe, chrome) = (had_focus.clone(), page.clone(), h.chrome.clone());
    h.cx.update(|window, cx| {
        window
            .subscribe(&chrome, cx, move |_, command: &Command, window, _| {
                if matches!(command, Command::ActivateTab { .. }) {
                    log.borrow_mut().push(probe.is_focused(window));
                }
            })
            .detach();
    });
    h.cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(*had_focus.borrow(), [true]);
}

#[gpui::test]
async fn a_dialog_that_opened_under_the_settings_gets_the_focus_after_them(
    cx: &mut TestAppContext,
) {
    let (mut h, _) = settings_over_a_focused_page(cx).await;
    let id = tab_ids(&h)[1].clone();
    show_with(&mut h, &id, dialog(DialogKind::Confirm, "Sure?"), false);
    h.cx.run_until_parked();
    assert!(!dialog_focused(&mut h, &id));
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    assert!(dialog_focused(&mut h, &id));
}

#[gpui::test]
async fn ctrl_w_closes_the_settings_not_the_tab_behind_them(cx: &mut TestAppContext) {
    let (mut h, page) = settings_over_a_focused_page(cx).await;
    h.cx.simulate_keystrokes("ctrl-w");
    assert!(!shown(&mut h, "settings"));
    assert_eq!(h.user_commands(), []);
    assert!(h.cx.update(|window, _| page.is_focused(window)));
}

/// A new text in the find bar.
fn search(tab_id: &str, text: &str) -> FindAction {
    let kind = FindKind::Search {
        text: text.into(),
        forward: true,
        step: false,
    };
    let tab_id = tab_id.into();
    FindAction { tab_id, kind }
}

/// Enter in the find bar, or with `forward` false Shift+Enter.
fn step(tab_id: &str, text: &str, forward: bool) -> FindAction {
    let kind = FindKind::Search {
        text: text.into(),
        forward,
        step: true,
    };
    let tab_id = tab_id.into();
    FindAction { tab_id, kind }
}

/// Opens a window whose [`FindAction`]s are collected; returns the tab ids too.
async fn open_with_find<'a>(
    urls: &[&str],
    cx: &'a mut TestAppContext,
) -> (Harness<'a>, Rc<RefCell<Vec<FindAction>>>, Vec<String>) {
    let state = state_with_tabs(urls);
    let ids = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    let h = open(state, cx).await;
    let actions = Rc::new(RefCell::new(Vec::new()));
    let log = actions.clone();
    h.cx.update(|_, cx| {
        cx.subscribe(&h.chrome, move |_, action: &FindAction, _| {
            log.borrow_mut().push(action.clone())
        })
        .detach()
    });
    (h, actions, ids)
}

fn find_bar_shown(h: &mut Harness<'_>) -> bool {
    h.cx.run_until_parked();
    h.cx.debug_bounds("find-bar").is_some()
}

fn find_status(h: &mut Harness<'_>, tab_id: &str) -> Option<String> {
    h.chrome.read_with(h.cx, |c, cx| c.find_status(tab_id, cx))
}

#[gpui::test]
async fn ctrl_f_with_chrome_focus_opens_the_find_bar(cx: &mut TestAppContext) {
    let (mut h, _, _) = open_with_find(&["a.example"], cx).await;
    assert!(!find_bar_shown(&mut h));
    h.cx.simulate_keystrokes("ctrl-l ctrl-f");
    assert!(!h.bar_open());
    assert!(find_bar_shown(&mut h));
    // At the top right of the card.
    let (x, y, width, _) = card(&h);
    let bar = h.cx.debug_bounds("find-bar").unwrap();
    assert!(f32::from(bar.right()) <= x + width && f32::from(bar.left()) > x + width / 2.0);
    assert!(f32::from(bar.top()) >= y && f32::from(bar.top()) < y + 32.0);
}

#[gpui::test]
async fn page_shortcuts_work_with_chrome_focus(cx: &mut TestAppContext) {
    let zoom = |zoom| Command::Zoom { zoom };
    let (h, _, _) = open_with_find(&["a.example"], cx).await;
    for (keys, command) in [
        ("f5", Command::Reload),
        ("ctrl-r", Command::Reload),
        ("ctrl-shift-r", Command::ReloadUncached),
        ("ctrl-f5", Command::ReloadUncached),
        ("alt-left", Command::GoBack),
        ("alt-right", Command::GoForward),
        ("ctrl-=", zoom(Zoom::In)),
        ("ctrl-+", zoom(Zoom::In)),
        ("ctrl-add", zoom(Zoom::In)),
        ("ctrl--", zoom(Zoom::Out)),
        ("ctrl-0", zoom(Zoom::Reset)),
        ("ctrl-p", Command::Print),
    ] {
        h.sent.borrow_mut().clear();
        h.cx.simulate_keystrokes(keys);
        assert_eq!(*h.sent.borrow(), [command], "{keys}");
    }
    // Not behind the command bar or the settings.
    for open in ["ctrl-l", "escape ctrl-,"] {
        h.cx.simulate_keystrokes(open);
        h.sent.borrow_mut().clear();
        h.cx.simulate_keystrokes("f5 ctrl-0 alt-left");
        assert_eq!(*h.sent.borrow(), [], "{open}");
    }
}

#[gpui::test]
async fn page_shortcuts_in_a_find_bar_mean_its_tab(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    state.apply(split(&ids[0], &ids[1], 0.5)).unwrap();
    state.apply(activate(&ids[0])).unwrap();
    let h = open(state, cx).await;
    h.cx.simulate_keystrokes("ctrl-f ctrl-tab");
    h.sent.borrow_mut().clear();
    h.cx.simulate_keystrokes("f5");
    assert_eq!(h.user_commands(), [activate(&ids[0]), Command::Reload]);
}

#[gpui::test]
async fn page_shortcuts_without_a_tab_do_nothing(cx: &mut TestAppContext) {
    let (h, _, _) = open_with_find(&[], cx).await;
    h.sent.borrow_mut().clear();
    h.cx.simulate_keystrokes("f5 ctrl-0 alt-left");
    assert_eq!(*h.sent.borrow(), []);
}

#[gpui::test]
async fn ctrl_f_without_a_page_on_screen_does_nothing(cx: &mut TestAppContext) {
    let (mut h, _, _) = open_with_find(&[], cx).await;
    h.cx.simulate_keystrokes("ctrl-f");
    assert!(!find_bar_shown(&mut h));
    drop(h);
    let (mut h, _, _) = open_with_find(&["a.example"], cx).await;
    h.cx.simulate_keystrokes("ctrl-, ctrl-f ctrl-,");
    assert!(!find_bar_shown(&mut h), "the settings covered the page");
}

#[gpui::test]
async fn typing_searches_and_enter_steps(cx: &mut TestAppContext) {
    let (h, actions, ids) = open_with_find(&["a.example"], cx).await;
    let id = &ids[0];
    h.cx.simulate_keystrokes("ctrl-f enter");
    assert_eq!(*actions.borrow(), [], "nothing to search");
    h.cx.simulate_input("ab");
    h.cx.simulate_keystrokes("enter shift-enter");
    assert_eq!(
        *actions.borrow(),
        [
            search(id, "a"),
            search(id, "ab"),
            step(id, "ab", true),
            step(id, "ab", false),
        ]
    );
    assert_eq!(h.user_commands(), []);
}

#[gpui::test]
async fn escape_closes_and_returns_focus(cx: &mut TestAppContext) {
    let (mut h, actions, ids) = open_with_find(&["a.example"], cx).await;
    h.cx.simulate_keystrokes("ctrl-f");
    h.cx.simulate_input("a");
    h.cx.simulate_keystrokes("escape");
    assert!(!find_bar_shown(&mut h));
    let close = FindAction {
        tab_id: ids[0].clone(),
        kind: FindKind::Close,
    };
    assert_eq!(actions.borrow().last(), Some(&close));
    // Typing no longer searches, and the chrome has the keys again. The last text is offered.
    let sent = actions.borrow().len();
    h.cx.simulate_input("b");
    assert_eq!(actions.borrow().len(), sent);
    h.cx.simulate_keystrokes("ctrl-f");
    assert!(find_bar_shown(&mut h));
    assert_eq!(actions.borrow().last(), Some(&search(&ids[0], "a")));
    // A click on the button closes it too.
    click(&mut h, "find-close".into());
    assert!(!find_bar_shown(&mut h));
    assert_eq!(actions.borrow().last(), Some(&close));
}

#[gpui::test]
async fn the_count_shows_active_of_total(cx: &mut TestAppContext) {
    let (mut h, _, ids) = open_with_find(&["a.example"], cx).await;
    let id = ids[0].clone();
    let result = |h: &mut Harness<'_>, count, active| {
        h.chrome
            .update(h.cx, |c, cx| c.set_find_result(&id, count, active, cx))
    };
    result(&mut h, 1, 1);
    assert_eq!(find_status(&mut h, &id), None, "no search");
    h.cx.simulate_keystrokes("ctrl-f");
    assert_eq!(find_status(&mut h, &id), None, "no text yet");
    h.cx.simulate_input("a");
    result(&mut h, 12, 3);
    assert_eq!(find_status(&mut h, &id).as_deref(), Some("3 of 12"));
    result(&mut h, 0, 0);
    assert_eq!(find_status(&mut h, &id).as_deref(), Some("No matches"));
    // The page went on to another document: its matches are gone, the text stays.
    h.chrome.update(h.cx, |c, cx| c.clear_find_result(&id, cx));
    assert_eq!(find_status(&mut h, &id), None);
    assert!(find_bar_shown(&mut h));
}

#[gpui::test]
async fn find_text_belongs_to_its_tab(cx: &mut TestAppContext) {
    let (mut h, actions, ids) = open_with_find(&["a.example", "b.example"], cx).await;
    h.cx.simulate_keystrokes("ctrl-f");
    h.cx.simulate_input("secret");
    h.cx.simulate_keystrokes("ctrl-tab");
    assert!(!find_bar_shown(&mut h));
    // Its field is off screen: keys must not go on into it, and shortcuts still work.
    let sent = actions.borrow().len();
    h.cx.simulate_input("x");
    assert_eq!(actions.borrow().len(), sent);
    h.cx.simulate_keystrokes("ctrl-f");
    assert!(find_bar_shown(&mut h));
    assert_eq!(
        actions.borrow().len(),
        sent,
        "the other tab's text is empty"
    );
    h.cx.simulate_keystrokes("escape ctrl-tab");
    assert!(find_bar_shown(&mut h));
    h.cx.simulate_keystrokes("ctrl-f enter");
    assert_eq!(
        actions.borrow().last(),
        Some(&step(&ids[1], "secret", true))
    );
    let json = serde_json::to_string(&*h.state.borrow()).unwrap();
    assert!(!json.contains("secret"));
    // Closing the tab forgets it.
    h.cx.simulate_keystrokes("ctrl-w");
    assert!(!find_bar_shown(&mut h));
    assert_eq!(find_status(&mut h, &ids[1]), None);
}

#[gpui::test]
async fn split_view_finds_in_the_active_half(cx: &mut TestAppContext) {
    let (h, _, ids) = open_with_find(&["a.example", "b.example"], cx).await;
    let split = Some(Split {
        left: ids[0].clone(),
        right: ids[1].clone(),
        ratio: 0.5,
    });
    h.chrome
        .update(h.cx, |_, cx| cx.emit(Command::Split { split }));
    h.cx.run_until_parked();
    h.cx.simulate_keystrokes("ctrl-shift-tab ctrl-f");
    let left = h.cx.debug_bounds("split-left").unwrap();
    let bar = h.cx.debug_bounds("find-bar").unwrap();
    assert!(left.contains(&bar.center()), "{left:?} {bar:?}");
}

#[gpui::test]
async fn in_split_view_the_find_keys_go_to_the_bar_with_the_focus(cx: &mut TestAppContext) {
    let (h, actions, ids) = open_with_find(&["a.example", "b.example"], cx).await;
    let split = Some(Split {
        left: ids[0].clone(),
        right: ids[1].clone(),
        ratio: 0.5,
    });
    h.chrome
        .update(h.cx, |_, cx| cx.emit(Command::Split { split }));
    h.cx.run_until_parked();
    h.cx.simulate_keystrokes("ctrl-f");
    h.cx.simulate_input("r");
    h.cx.simulate_keystrokes("ctrl-shift-tab ctrl-f");
    // Ctrl+F stays in the bar that has the focus.
    h.cx.simulate_input("s");
    assert_eq!(actions.borrow().last(), Some(&search(&ids[1], "s")));
    h.chrome
        .update_in(h.cx, |c, window, cx| c.open_find_in(&ids[0], window, cx));
    h.cx.simulate_input("l");
    assert_eq!(actions.borrow().last(), Some(&search(&ids[0], "l")));
    // Enter after Ctrl+Tab, which leaves both bars on screen.
    h.cx.simulate_keystrokes("ctrl-tab shift-enter");
    assert_eq!(actions.borrow().last(), Some(&step(&ids[0], "l", false)));
    // A click beside the field of the inactive half's bar activates its tab and focuses the field.
    h.chrome
        .update_in(h.cx, |c, window, cx| c.open_find_in(&ids[1], window, cx));
    let left = h.cx.debug_bounds("split-left").unwrap();
    let edge = gpui::point(left.right() - px(80.), left.top() + px(12.));
    h.cx.simulate_click(edge, Modifiers::none());
    h.cx.run_until_parked();
    h.cx.simulate_keystrokes("enter");
    assert_eq!(actions.borrow().last(), Some(&step(&ids[0], "l", true)));
    assert_eq!(
        h.state.borrow().spaces[0].active_tab_id.as_ref(),
        Some(&ids[0])
    );
}

#[gpui::test]
async fn the_close_button_of_the_find_bar_has_keyboard_access(cx: &mut TestAppContext) {
    let (mut h, actions, ids) = open_with_find(&["a.example"], cx).await;
    let sent = |actions: &Rc<RefCell<Vec<FindAction>>>| actions.borrow().len();
    h.cx.simulate_keystrokes("ctrl-f tab");
    h.cx.simulate_input("a");
    assert_eq!(sent(&actions), 0, "the button has the focus, not the field");
    h.cx.simulate_keystrokes("tab");
    h.cx.simulate_input("a");
    assert_eq!(*actions.borrow(), [search(&ids[0], "a")]);
    for key in ["enter", "space"] {
        h.cx.simulate_keystrokes("ctrl-f shift-tab");
        // GPUI presses a button when the key comes up again.
        h.cx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        h.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        assert!(!find_bar_shown(&mut h), "{key}");
        assert_eq!(actions.borrow().last().unwrap().kind, FindKind::Close);
    }
    h.cx.simulate_keystrokes("ctrl-f tab escape");
    assert!(!find_bar_shown(&mut h));
}

#[gpui::test]
async fn clearing_browsing_data_forgets_the_search(cx: &mut TestAppContext) {
    let (h, actions, ids) = open_with_find(&["a.example"], cx).await;
    h.cx.simulate_keystrokes("ctrl-f");
    h.cx.simulate_input("s");
    h.cx.simulate_keystrokes("escape ctrl-, shift-tab shift-tab enter tab enter");
    h.cx.run_until_parked();
    assert_eq!(h.user_commands(), [Command::ClearBrowsingData]);
    assert_eq!(actions.borrow().last(), Some(&search(&ids[0], "")));
    let sent = actions.borrow().len();
    h.cx.simulate_keystrokes("ctrl-, ctrl-f enter");
    assert_eq!(actions.borrow().len(), sent, "nothing to search");
}

#[gpui::test]
async fn a_dialog_hides_the_find_bar_of_its_tab(cx: &mut TestAppContext) {
    let (mut h, actions, ids) = open_with_find(&["a.example"], cx).await;
    let replies = replies(&mut h);
    h.cx.simulate_keystrokes("ctrl-f");
    h.cx.simulate_input("x");
    actions.borrow_mut().clear();
    // A sign-in arrives while the user types a search: the keys go to neither of them. A password
    // typed blindly must not show in the find field, nor the rest of a search in the sign-in.
    show_with(&mut h, &ids[0], dialog(SIGN_IN, ""), false);
    assert!(!find_bar_shown(&mut h));
    h.cx.simulate_input("s3cret");
    assert!(actions.borrow().is_empty(), "{:?}", actions.borrow());
    // Tab never leads from the sign-in into the covered bar, nor does Ctrl+F.
    click(&mut h, format!("dialog-title-{}", ids[0]));
    h.cx.run_until_parked();
    assert!(dialog_focused(&mut h, &ids[0]));
    for keys in ["shift-tab", "tab", "ctrl-f"] {
        h.cx.simulate_keystrokes(keys);
        assert!(dialog_focused(&mut h, &ids[0]), "{keys}");
        h.cx.simulate_input("s3cret");
    }
    assert!(actions.borrow().is_empty(), "{:?}", actions.borrow());
    // Answered: the bar is back with its text.
    click(&mut h, format!("dialog-cancel-{}", ids[0]));
    assert_eq!(replies.borrow().len(), 1);
    h.cx.run_until_parked();
    assert!(find_bar_shown(&mut h));
}

/// Turns Vim mode on and gives every tab a page.
async fn open_with_vim<'a>(
    urls: &[&str],
    cx: &'a mut TestAppContext,
) -> (Harness<'a>, Vec<String>) {
    let mut state = state_with_tabs(urls);
    state.vim_mode = true;
    let ids: Vec<String> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    let h = open(state, cx).await;
    let pages = ids.clone();
    h.chrome.update(h.cx, |chrome, cx| {
        let views = pages
            .into_iter()
            .map(|id| (id, cx.new(|_| gpui::Empty).into()))
            .collect();
        chrome.set_views(views, cx)
    });
    h.cx.run_until_parked();
    (h, ids)
}

#[gpui::test]
async fn the_vim_label_shows_the_mode_of_the_active_tab(cx: &mut TestAppContext) {
    let (mut h, ids) = open_with_vim(&["a.example", "b.example"], cx).await;
    let label = |h: &Harness<'_>| h.chrome.read_with(h.cx, |c, _| c.vim_label());
    assert!(shown(&mut h, "vim-label"));
    assert_eq!(label(&h), Some(VimLabel::Normal));
    let set = |h: &mut Harness<'_>, id: &str, mode| {
        h.chrome.update(h.cx, |c, cx| c.set_vim_label(id, mode, cx))
    };
    set(&mut h, &ids[0], VimLabel::Insert);
    assert_eq!(label(&h), Some(VimLabel::Normal), "the other tab's mode");
    set(&mut h, &ids[1], VimLabel::Insert);
    assert_eq!(label(&h), Some(VimLabel::Insert));
    // At the bottom left of the card, in compact mode too.
    h.cx.simulate_keystrokes("ctrl-s");
    let (x, y, _, height) = card(&h);
    let bounds = h.cx.debug_bounds("vim-label").unwrap();
    assert!(f32::from(bounds.left()) < x + 20. && f32::from(bounds.top()) > y + height - 50.);
    // In split view only in the active half.
    let split = Some(Split {
        left: ids[0].clone(),
        right: ids[1].clone(),
        ratio: 0.5,
    });
    h.chrome
        .update(h.cx, |_, cx| cx.emit(Command::Split { split }));
    h.cx.run_until_parked();
    let right = h.cx.debug_bounds("split-right").unwrap();
    assert!(right.contains(&h.cx.debug_bounds("vim-label").unwrap().center()));
    // Off: gone.
    h.chrome.update(h.cx, |_, cx| {
        cx.emit(Command::SetVimMode { enabled: false })
    });
    assert!(!shown(&mut h, "vim-label"));
    assert_eq!(label(&h), None);
}

#[gpui::test]
async fn the_vim_help_closes_and_gives_the_focus_back(cx: &mut TestAppContext) {
    let (mut h, _) = open_with_vim(&["a.example"], cx).await;
    let open = |h: &mut Harness<'_>| {
        let page = h.cx.update(|window, cx| {
            let page = cx.focus_handle();
            window.focus(&page, cx);
            page
        });
        h.chrome
            .update_in(h.cx, |c, window, cx| c.show_vim_help(window, cx));
        assert!(shown(h, "vim-help"));
        page
    };
    for key in ["escape", "?"] {
        let page = open(&mut h);
        h.cx.simulate_keystrokes("j x");
        assert!(shown(&mut h, "vim-help"));
        h.cx.simulate_keystrokes(key);
        assert!(!shown(&mut h, "vim-help"), "{key}");
        assert!(h.cx.update(|window, _| page.is_focused(window)));
    }
    // A reserved shortcut works and closes it.
    open(&mut h);
    h.cx.simulate_keystrokes("ctrl-l");
    assert!(!shown(&mut h, "vim-help") && h.bar_open());
    h.cx.simulate_keystrokes("escape");
    // A click beside it closes it too.
    open(&mut h);
    let (x, y, ..) = card(&h);
    h.cx.simulate_click(gpui::point(px(x + 5.), px(y + 5.)), Modifiers::none());
    assert!(!shown(&mut h, "vim-help"));
    assert_eq!(h.user_commands(), []);
}

#[gpui::test]
async fn the_vim_help_closes_with_a_change_of_tab(cx: &mut TestAppContext) {
    let (mut h, ids) = open_with_vim(&["a.example", "b.example"], cx).await;
    h.chrome
        .update_in(h.cx, |c, window, cx| c.show_vim_help(window, cx));
    let mut state = h.state.borrow().clone();
    let stale = |h: &mut Harness<'_>, state: &State| {
        h.chrome
            .update(h.cx, |c, cx| c.close_stale_vim_help(state, cx))
    };
    assert!(!stale(&mut h, &state));
    assert!(shown(&mut h, "vim-help"));
    state.spaces[0].active_tab_id = Some(ids[0].clone());
    assert!(stale(&mut h, &state));
    assert!(!shown(&mut h, "vim-help"));
    assert!(!stale(&mut h, &state));
}

#[gpui::test]
async fn the_active_tab_is_scrolled_into_view(cx: &mut TestAppContext) {
    let urls: Vec<_> = (0..60).map(|n| format!("t{n}.example")).collect();
    let urls: Vec<_> = urls.iter().map(String::as_str).collect();
    // The last one is active: visible from the first frame, "New tab" below it too.
    let mut h = open(state_with_tabs(&urls), cx).await;
    let height = h.cx.update(|window, _| window.viewport_size().height);
    let row = |h: &mut Harness<'_>, n: usize| {
        h.cx.run_until_parked();
        let selector: &'static str = format!("tab-row-{n}").leak();
        h.cx.debug_bounds(selector).unwrap()
    };
    let new_tab = h.cx.debug_bounds("new-tab").unwrap();
    assert_eq!(new_tab.size.height, px(32.));
    assert!(new_tab.bottom() < height);
    let last = row(&mut h, 59);
    assert_eq!(last.size.height, px(32.));
    assert!(last.bottom() <= new_tab.top(), "{last:?} {new_tab:?}");
    // Ctrl+Tab goes around to the first.
    h.cx.simulate_keystrokes("ctrl-tab");
    let title = h.cx.debug_bounds("space-title").unwrap();
    let first = row(&mut h, 0);
    assert!(
        first.top() >= title.bottom() && first.bottom() < height,
        "{first:?}"
    );
    assert!(row(&mut h, 59).top() > height);
    // The list of another space starts at its top, also while a pinned tab is the active one.
    h.cx.simulate_keystrokes("ctrl-shift-tab");
    let mut state = h.state.borrow().clone();
    let new = Command::NewSpace {
        name: "Work".into(),
        color: "#123456".into(),
        icon: suvo_model::Icon::Work,
        isolated: true,
    };
    state.apply(new).unwrap();
    for n in 0..60 {
        let input = Some(format!("w{n}.example"));
        state.apply(Command::NewTab { input }).unwrap();
    }
    let pin = Command::MoveTab {
        tab_id: state.spaces[1].tabs[59].id.clone(),
        to_space_id: state.active_space_id.clone(),
        index: 0,
        pinned: true,
    };
    state.apply(pin).unwrap();
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| chrome.update(cx, |chrome, cx| chrome.set_state(state, cx)));
    let title = h.cx.debug_bounds("space-title").unwrap();
    let first = row(&mut h, 0);
    assert!(
        first.top() >= title.bottom() && first.bottom() < height,
        "{first:?}"
    );
    // Unpinned to the end of the list, the active tab is shown there.
    let mut state = chrome.read_with(h.cx, |chrome, _| chrome.state().clone());
    let above = state.spaces[1].tabs[3].id.clone();
    let unpin = Command::MoveTab {
        tab_id: state.spaces[1].pinned[0].id.clone(),
        to_space_id: state.active_space_id.clone(),
        index: 59,
        pinned: false,
    };
    state.apply(unpin).unwrap();
    h.cx.update(|_, cx| chrome.update(cx, |chrome, cx| chrome.set_state(state, cx)));
    let last = row(&mut h, 59);
    assert!(
        last.top() >= title.bottom() && last.bottom() < height,
        "{last:?}"
    );
    // Who scrolled away and closes another tab stays there.
    h.cx.simulate_event(gpui::ScrollEvent {
        position: last.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(9000.))),
        ..Default::default()
    });
    assert!(row(&mut h, 0).bottom() < height);
    let mut state = chrome.read_with(h.cx, |chrome, _| chrome.state().clone());
    state.apply(Command::CloseTab { tab_id: above }).unwrap();
    h.cx.update(|_, cx| chrome.update(cx, |chrome, cx| chrome.set_state(state, cx)));
    let first = row(&mut h, 0);
    // The pinned tile above the title is gone.
    let title = h.cx.debug_bounds("space-title").unwrap();
    assert!(first.top() >= title.bottom(), "{first:?}");
}

#[gpui::test]
async fn a_link_under_the_pointer_shows_where_it_leads(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let target = |h: &mut Harness<'_>, id: &str, url: &str| {
        h.chrome
            .update(h.cx, |c, cx| c.set_link_target(id, url, cx))
    };
    let link = "https://me:secret@shop.example/a/long/path?with=many&more=words".repeat(4);
    target(&mut h, &ids[1], &link);
    assert!(shown(&mut h, "link-target"));
    let (x, y, width, height) = card(&h);
    let label = h.cx.debug_bounds("link-target").unwrap();
    assert!(f32::from(label.left()) < x + 20. && f32::from(label.top()) > y + height - 50.);
    assert!(f32::from(label.size.width) <= width / 2.);
    // The host is there in full, without the user info.
    let host = h.cx.debug_bounds("link-target-host").unwrap();
    assert!(host.size.width > px(40.) && host.right() < label.right());
    // Under the pointer it would cover the link: it goes to the other side.
    h.cx.simulate_mouse_move(label.center(), None, Modifiers::none());
    h.cx.run_until_parked();
    let moved = h.cx.debug_bounds("link-target").unwrap();
    assert!(f32::from(moved.right()) > x + width - 20., "{moved:?}");
    // And back.
    h.cx.simulate_mouse_move(moved.center(), None, Modifiers::none());
    h.cx.run_until_parked();
    let back = h.cx.debug_bounds("link-target").unwrap();
    assert!(f32::from(back.left()) < x + 20., "{back:?}");
    // A made-up scheme does not push the host out.
    let long = format!("{}://shop.example/", "a".repeat(200));
    target(&mut h, &ids[1], &long);
    h.cx.run_until_parked();
    let label = h.cx.debug_bounds("link-target").unwrap();
    let host = h.cx.debug_bounds("link-target-host").unwrap();
    assert!(host.size.width > px(40.) && host.right() < label.right());
    // Only the page that shows the link takes it away.
    target(&mut h, &ids[0], "https://behind.example/");
    target(&mut h, &ids[0], "");
    assert!(shown(&mut h, "link-target"));
    target(&mut h, &ids[1], "");
    assert!(!shown(&mut h, "link-target"));
    // A page behind shows nothing, and the label goes with its tab.
    target(&mut h, &ids[0], "https://x.example/");
    assert!(!shown(&mut h, "link-target"));
    target(&mut h, &ids[1], "https://x.example/");
    h.cx.simulate_keystrokes("ctrl-tab ctrl-tab");
    assert!(!shown(&mut h, "link-target"));
}

#[gpui::test]
async fn each_half_of_a_split_shows_its_own_link(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    let ids: Vec<_> = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
    let split = Some(Split {
        left: ids[0].clone(),
        right: ids[1].clone(),
        ratio: 0.5,
    });
    state.apply(Command::Split { split }).unwrap();
    let mut h = open(state, cx).await;
    // The left half is not the active one: a click on its link keeps the label.
    let chrome = h.chrome.clone();
    chrome.update(h.cx, |c, cx| {
        c.set_link_target(&ids[0], "https://x.example/", cx)
    });
    chrome.update(h.cx, |_, cx| cx.emit(activate(&ids[0])));
    assert!(shown(&mut h, "link-target"));
    let label = h.cx.debug_bounds("link-target").unwrap();
    let left = h.cx.debug_bounds("split-left").unwrap();
    assert!(left.contains(&label.center()));
    // Out of the split, the hidden half's label does not wait for it to come back.
    chrome.update(h.cx, |c, cx| {
        c.set_link_target(&ids[0], "", cx);
        c.set_link_target(&ids[1], "https://y.example/", cx);
    });
    assert!(shown(&mut h, "link-target"));
    let split = h.state.borrow().spaces[0].split.clone();
    chrome.update(h.cx, |_, cx| cx.emit(Command::Split { split: None }));
    h.cx.run_until_parked();
    chrome.update(h.cx, |_, cx| cx.emit(Command::Split { split }));
    assert!(!shown(&mut h, "link-target"));
}

fn right_click(h: &mut Harness<'_>, selector: &'static str) {
    let at = h.cx.debug_bounds(selector).expect(selector).center();
    h.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    h.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    h.cx.run_until_parked();
}

#[gpui::test]
async fn a_right_click_on_a_tab_offers_what_can_be_done_with_it(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let (ids, space) = (tab_ids(&h), h.state.borrow().active_space_id.clone());
    // b.example is active, a.example is the first row. The rows: pin, split, address, close.
    let pin = Command::MoveTab {
        tab_id: ids[0].clone(),
        to_space_id: space,
        index: 0,
        pinned: true,
    };
    let split = Command::Split {
        split: Some(Split {
            left: ids[1].clone(),
            right: ids[0].clone(),
            ratio: 0.5,
        }),
    };
    right_click(&mut h, "tab-row-0");
    assert_eq!(h.user_commands(), [], "a right click does not switch");
    h.cx.simulate_keystrokes("down down down enter");
    let copied = h.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("https://a.example/"));
    assert!(!shown(&mut h, "tab-menu"));
    right_click(&mut h, "tab-row-0");
    click(&mut h, "tab-menu-1".into());
    assert_eq!(h.user_commands(), [split]);
    right_click(&mut h, "tab-row-0");
    h.cx.simulate_keystrokes("down enter");
    assert_eq!(h.user_commands().last(), Some(&pin));
    // The pinned tile has the menu too; Up starts at the end: "Close tab".
    right_click(&mut h, "pinned-0");
    h.cx.simulate_keystrokes("up enter");
    let close = Command::CloseTab {
        tab_id: ids[0].clone(),
    };
    assert_eq!(h.user_commands().last(), Some(&close));
}

#[gpui::test]
async fn a_tab_moves_to_another_space_from_its_menu(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example"]);
    let first = state.active_space_id.clone();
    for (name, isolated) in [("Family", false), ("Work", true)] {
        state
            .apply(Command::NewSpace {
                name: name.into(),
                color: "#123456".into(),
                icon: suvo_model::Icon::Work,
                isolated,
            })
            .unwrap();
    }
    state
        .apply(Command::ActivateSpace { space_id: first })
        .unwrap();
    let (family, tab) = (
        state.spaces[1].id.clone(),
        state.spaces[0].tabs[0].id.clone(),
    );
    let mut h = open(state, cx).await;
    // Pin, address, Family, Work, close. Other logins ask first.
    right_click(&mut h, "tab-row-0");
    click(&mut h, "tab-menu-3".into());
    assert_eq!(h.user_commands(), []);
    assert!(shown(&mut h, "confirm-accept"));
    h.cx.simulate_keystrokes("escape");
    right_click(&mut h, "tab-row-0");
    click(&mut h, "tab-menu-2".into());
    let moved = Command::MoveTab {
        tab_id: tab,
        to_space_id: family,
        index: 0,
        pinned: false,
    };
    assert_eq!(h.user_commands(), [moved]);
}

#[gpui::test]
async fn the_tab_menu_takes_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let before = h.cx.update(|window, cx| window.focused(cx));
    right_click(&mut h, "tab-row-0");
    let during = h.cx.update(|window, cx| window.focused(cx));
    assert_ne!(during, before);
    h.cx.simulate_keystrokes("x escape");
    assert!(!shown(&mut h, "tab-menu"));
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), before);
    assert_eq!(h.user_commands(), []);
    // The first click elsewhere only closes it, a shortcut closes it and works.
    right_click(&mut h, "tab-row-0");
    click(&mut h, "open-settings".into());
    assert!(!shown(&mut h, "tab-menu"));
    let chrome = h.chrome.clone();
    assert!(!chrome.read_with(h.cx, |chrome, _| chrome.is_settings_open()));
    right_click(&mut h, "tab-row-0");
    h.cx.simulate_keystrokes("ctrl-t");
    assert!(!shown(&mut h, "tab-menu") && h.bar_open());
    h.cx.simulate_keystrokes("escape");
}

#[gpui::test]
async fn the_tab_menu_works_beside_the_settings(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let before = h.cx.update(|window, cx| window.focused(cx));
    h.cx.simulate_keystrokes("ctrl-,");
    right_click(&mut h, "tab-row-0");
    // The arrow key draws again.
    h.cx.simulate_keystrokes("down");
    assert!(shown(&mut h, "tab-menu"));
    h.cx.simulate_keystrokes("escape");
    let chrome = h.chrome.clone();
    assert!(chrome.read_with(h.cx, |chrome, _| chrome.is_settings_open()));
    h.cx.simulate_keystrokes("escape");
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), before);
}

#[gpui::test]
async fn the_tab_menu_goes_with_the_active_tab_it_was_made_for(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    right_click(&mut h, "tab-row-0");
    let mut state = h.state.borrow().clone();
    let chrome = h.chrome.clone();
    let mut stale = |state: &State| {
        h.cx.update(|_, cx| chrome.update(cx, |c, cx| c.close_stale_tab_menu(state, cx)))
    };
    assert!(!stale(&state));
    // The active page closes itself: "Open in split view" would name a tab that is gone.
    let tab_id = ids[1].clone();
    state.apply(Command::CloseTab { tab_id }).unwrap();
    assert!(stale(&state));
    assert!(!stale(&state));
    assert!(!shown(&mut h, "tab-menu"));
}

#[gpui::test]
async fn copy_address_leaves_out_user_info_and_blank_tabs(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example", "b.example"]);
    state.spaces[0].tabs[0].url = "https://me:secret@a.example/x".into();
    state.spaces[0].tabs[1].url = "about:blank".into();
    let mut h = open(state, cx).await;
    right_click(&mut h, "tab-row-0");
    click(&mut h, "tab-menu-2".into());
    let copied = h.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("https://a.example/x"));
    // A popup its opener writes into shows the opener's address: that is not its own.
    let (ids, chrome) = (tab_ids(&h), h.chrome.clone());
    h.cx.update(|_, cx| {
        chrome.update(cx, |chrome, cx| {
            chrome.set_opener(&ids[1], &ids[0], "https://a.example/x", cx)
        })
    });
    right_click(&mut h, "tab-row-1");
    // Pin and close only.
    assert!(shown(&mut h, "tab-menu-1") && !shown(&mut h, "tab-menu-2"));
}

#[gpui::test]
async fn a_closed_tab_menu_starts_the_prompts_input_delay_again(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let answers = Rc::new(RefCell::new(0));
    let (log, chrome) = (answers.clone(), h.chrome.clone());
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, _: &ProtectedContentReply, _| {
            *log.borrow_mut() += 1
        })
        .detach()
    });
    let prompts = [(tab_ids(&h)[0].clone(), "https://a.example".to_owned())].into();
    h.chrome
        .update(h.cx, |c, cx| c.set_protected_content_prompts(prompts, cx));
    right_click(&mut h, "tab-row-0");
    std::thread::sleep(PROMPT_INPUT_DELAY + Duration::from_millis(50));
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*answers.borrow(), 0);
}

#[gpui::test]
async fn the_menu_key_opens_the_menu_below_the_focused_tab(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_keystrokes("tab");
    for _ in 0..12 {
        if shown(&mut h, "tab-menu") {
            break;
        }
        h.cx.simulate_keystrokes("tab shift-f10");
    }
    let menu = h.cx.debug_bounds("tab-menu").expect("menu drawn");
    let row = h.cx.debug_bounds("tab-row-0").unwrap();
    assert!(
        (menu.top() - row.bottom()).abs() < px(4.),
        "{menu:?} {row:?}"
    );
}

#[gpui::test]
async fn a_space_gets_a_name_a_colour_and_an_icon(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let before = h.cx.update(|window, cx| window.focused(cx));
    let space = |h: &Harness<'_>| h.state.borrow().spaces[0].clone();
    let (old, palette) = (space(&h), Theme::default().color.space_palette);
    click(&mut h, "space-title".into());
    assert!(shown(&mut h, "space-panel"));
    // An empty field keeps the name; each letter is saved at once.
    h.cx.simulate_keystrokes("ctrl-a delete");
    assert_eq!(space(&h).name, old.name);
    h.cx.simulate_input("Uni");
    assert_eq!(space(&h).name, "Uni");
    // The groups: one Tab each, the arrow keys choose, around the ends.
    assert!(
        !palette.contains(&old.color),
        "the first choice comes first"
    );
    h.cx.simulate_keystrokes("tab right");
    assert_eq!(space(&h).color, palette[0]);
    h.cx.simulate_keystrokes("left");
    assert_eq!(space(&h).color, *palette.last().unwrap());
    click(&mut h, "space-color-2".into());
    assert_eq!(space(&h).color, palette[2]);
    let next = space(&h).icon;
    h.cx.simulate_keystrokes("tab right");
    assert_ne!(space(&h).icon, next);
    click(&mut h, "space-icon-5".into());
    assert_eq!(space(&h).icon, suvo_model::Icon::Book);
    h.cx.simulate_keystrokes("escape");
    assert!(!shown(&mut h, "space-panel"));
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), before);
    assert_eq!(space(&h).name, "Uni");
}

#[gpui::test]
async fn the_space_panel_works_beside_the_settings(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let before = h.cx.update(|window, cx| window.focused(cx));
    h.cx.simulate_keystrokes("ctrl-,");
    click(&mut h, "space-title".into());
    h.cx.simulate_keystrokes("ctrl-a");
    h.cx.simulate_input("Uni");
    assert!(shown(&mut h, "space-panel"));
    assert_eq!(h.state.borrow().spaces[0].name, "Uni");
    h.cx.simulate_keystrokes("escape escape");
    assert_eq!(h.cx.update(|window, cx| window.focused(cx)), before);
}

#[gpui::test]
async fn the_space_panel_closes_when_the_active_tab_changes(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    click(&mut h, "space-title".into());
    let mut state = h.state.borrow().clone();
    let chrome = h.chrome.clone();
    let mut stale = |state: &State| {
        h.cx.update(|_, cx| chrome.update(cx, |c, cx| c.close_stale_space_panel(state, cx)))
    };
    assert!(!stale(&state));
    let tab_id = state.spaces[0].tabs[1].id.clone();
    state.apply(Command::CloseTab { tab_id }).unwrap();
    assert!(stale(&state));
    assert!(!shown(&mut h, "space-panel"));
}

#[gpui::test]
async fn a_closed_space_panel_starts_the_prompts_input_delay_again(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let answers = Rc::new(RefCell::new(0));
    let (log, chrome) = (answers.clone(), h.chrome.clone());
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, _: &ProtectedContentReply, _| {
            *log.borrow_mut() += 1
        })
        .detach()
    });
    let prompts = [(tab_ids(&h)[0].clone(), "https://a.example".to_owned())].into();
    h.chrome
        .update(h.cx, |c, cx| c.set_protected_content_prompts(prompts, cx));
    click(&mut h, "space-title".into());
    std::thread::sleep(PROMPT_INPUT_DELAY + Duration::from_millis(50));
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*answers.borrow(), 0);
}

#[gpui::test]
async fn a_right_click_in_the_switcher_edits_that_space(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example"]);
    let first = state.active_space_id.clone();
    let new = suvo_model::Command::NewSpace {
        name: "Work".into(),
        color: "#123456".into(),
        icon: suvo_model::Icon::Work,
        isolated: true,
    };
    state.apply(new).unwrap();
    let work = state.active_space_id.clone();
    let mut h = open(state, cx).await;
    right_click(&mut h, "space-0");
    h.cx.simulate_keystrokes("tab right");
    let state = h.state.borrow().clone();
    assert_eq!(state.active_space_id, work, "it does not switch");
    let color = &Theme::default().color.space_palette[0];
    assert_eq!(
        (&state.spaces[0].id, &state.spaces[0].color),
        (&first, color)
    );
    // A shortcut closes the panel and works; a click outside only closes it.
    h.cx.simulate_keystrokes("ctrl-t");
    assert!(!shown(&mut h, "space-panel") && h.bar_open());
    h.cx.simulate_keystrokes("escape");
    right_click(&mut h, "space-1");
    click(&mut h, "new-tab".into());
    assert!(!shown(&mut h, "space-panel") && !h.bar_open());
}

fn menu_item(action: PageMenuAction) -> PageMenuItem {
    PageMenuItem {
        action,
        label: format!("{action:?}"),
    }
}

/// Opens a page's context menu with "Open link", "Back" and "Reload" at `at`; whether it opened,
/// and the answers from then on.
fn open_menu(
    h: &mut Harness<'_>,
    tab: &str,
    at: Point<Pixels>,
) -> (bool, Rc<RefCell<Vec<PageMenuReply>>>) {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let (log, chrome) = (replies.clone(), h.chrome.clone());
    let opened = h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, reply: &PageMenuReply, _| {
            log.borrow_mut().push(reply.clone())
        })
        .detach();
        let items = [
            PageMenuAction::OpenLink,
            PageMenuAction::Back,
            PageMenuAction::Reload,
        ];
        let items = items.map(menu_item).to_vec();
        chrome.update(cx, |chrome, cx| chrome.open_page_menu(tab, at, items, cx))
    });
    h.cx.run_until_parked();
    (opened, replies)
}

fn menu_shown(h: &mut Harness<'_>) -> bool {
    h.cx.run_until_parked();
    h.cx.debug_bounds("page-menu").is_some()
}

fn menu_reply(tab_id: &str, action: Option<PageMenuAction>) -> PageMenuReply {
    let tab_id = tab_id.into();
    PageMenuReply { tab_id, action }
}

#[gpui::test]
async fn the_page_menu_answers_a_click_on_an_entry(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let at = point(px(400.), px(200.));
    let (opened, replies) = open_menu(&mut h, &id, at);
    assert!(opened);
    let menu = h.cx.debug_bounds("page-menu").expect("menu drawn");
    assert_eq!(menu.origin, at);
    click(&mut h, "page-menu-1".into());
    assert_eq!(
        *replies.borrow(),
        [menu_reply(&id, Some(PageMenuAction::Back))]
    );
    assert!(!menu_shown(&mut h));
}

#[gpui::test]
async fn the_page_menu_stays_in_the_window(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let window = h.cx.update(|window, _| window.viewport_size());
    let corner = point(window.width - px(4.), window.height - px(4.));
    open_menu(&mut h, &id, corner);
    let menu = h.cx.debug_bounds("page-menu").unwrap();
    assert!(menu.right() <= corner.x && menu.bottom() <= corner.y);
}

#[gpui::test]
async fn the_page_menu_works_with_the_keyboard(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let at = point(px(400.), px(200.));
    // Nothing is chosen before an arrow key: Enter alone does nothing.
    let (_, replies) = open_menu(&mut h, &id, at);
    h.cx.simulate_keystrokes("enter a");
    assert_eq!(*replies.borrow(), []);
    h.cx.simulate_keystrokes("down down enter");
    assert_eq!(
        *replies.borrow(),
        [menu_reply(&id, Some(PageMenuAction::Back))]
    );
    // Up starts at the end, and both directions go around.
    let (_, replies) = open_menu(&mut h, &id, at);
    h.cx.simulate_keystrokes("up down up space");
    assert_eq!(
        *replies.borrow(),
        [menu_reply(&id, Some(PageMenuAction::Reload))]
    );
    let (_, replies) = open_menu(&mut h, &id, at);
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*replies.borrow(), [menu_reply(&id, None)]);
    assert!(!menu_shown(&mut h));
}

#[gpui::test]
async fn a_shortcut_closes_the_page_menu_and_works(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let (_, replies) = open_menu(&mut h, &ids[1], point(px(400.), px(200.)));
    h.cx.simulate_keystrokes("ctrl-tab");
    assert!(!menu_shown(&mut h));
    assert_eq!(*replies.borrow(), [menu_reply(&ids[1], None)]);
    assert_eq!(h.user_commands(), [activate(&ids[0])]);
}

#[gpui::test]
async fn the_page_menu_takes_the_first_click_outside(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let at = point(px(400.), px(200.));
    let new_tab = h.cx.debug_bounds("new-tab").unwrap().center();
    for button in [MouseButton::Left, MouseButton::Right] {
        let (_, replies) = open_menu(&mut h, &id, at);
        h.cx.simulate_mouse_down(new_tab, button, Modifiers::none());
        h.cx.simulate_mouse_up(new_tab, button, Modifiers::none());
        assert!(!menu_shown(&mut h), "{button:?}");
        assert_eq!(*replies.borrow(), [menu_reply(&id, None)]);
        assert!(!h.bar_open(), "the click went through");
    }
    // The release of the click that opened it does not close it.
    open_menu(&mut h, &id, at);
    h.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    assert!(menu_shown(&mut h));
}

#[gpui::test]
async fn scrolling_closes_the_page_menu(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let at = point(px(400.), px(200.));
    // Beside the menu, and on it, where the pointer is when it opens.
    for position in [point(px(700.), px(500.)), at] {
        let (_, replies) = open_menu(&mut h, &id, at);
        h.cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-40.))),
            ..Default::default()
        });
        assert!(!menu_shown(&mut h), "{position:?}");
        assert_eq!(*replies.borrow(), [menu_reply(&id, None)]);
    }
}

#[gpui::test]
async fn the_page_menu_never_opens_over_the_chromes_own_questions(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let at = point(px(400.), px(200.));
    assert!(!open_menu(&mut h, &ids[0], at).0, "a tab not on screen");
    h.cx.simulate_keystrokes("ctrl-l");
    assert!(!open_menu(&mut h, &ids[1], at).0, "the command bar");
    h.cx.simulate_keystrokes("escape ctrl-,");
    assert!(!open_menu(&mut h, &ids[1], at).0, "the settings");
    h.cx.simulate_keystrokes("ctrl-,");
    show(&mut h, &ids[1], dialog(DialogKind::Confirm, "Sure?"));
    assert!(!open_menu(&mut h, &ids[1], at).0, "a dialog");
    h.cx.simulate_keystrokes("escape");
    let chrome = h.chrome.clone();
    h.cx.update(|window, cx| chrome.update(cx, |c, cx| c.show_vim_help(window, cx)));
    assert!(!open_menu(&mut h, &ids[1], at).0, "the Vim keys");
    h.cx.simulate_keystrokes("escape");
    assert!(open_menu(&mut h, &ids[1], at).0);
}

#[gpui::test]
async fn a_dialog_or_another_tab_closes_the_page_menu(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let at = point(px(400.), px(200.));
    let (_, answers) = open_menu(&mut h, &ids[1], at);
    let dialogs = replies(&mut h);
    show(&mut h, &ids[1], dialog(DialogKind::Prompt, "Name?"));
    assert!(!menu_shown(&mut h));
    assert_eq!(*answers.borrow(), [menu_reply(&ids[1], None)]);
    // The keys are the dialog's.
    h.cx.simulate_input("Grace");
    h.cx.simulate_keystrokes("enter");
    assert_eq!(dialogs.borrow()[0].input, "Grace");

    let (_, answers) = open_menu(&mut h, &ids[1], at);
    let mut state = h.state.borrow().clone();
    state.apply(activate(&ids[0])).unwrap();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    assert!(!menu_shown(&mut h));
    assert_eq!(*answers.borrow(), [menu_reply(&ids[1], None)]);
}

#[gpui::test]
async fn escape_closes_the_page_menu_and_leaves_fullscreen(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let exits = count_exits(&mut h);
    h.chrome.update(h.cx, |c, cx| c.set_fullscreen(true, cx));
    open_menu(&mut h, &id, point(px(400.), px(200.)));
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*exits.borrow(), 1);
    assert!(!menu_shown(&mut h));
}

#[gpui::test]
async fn a_closed_page_menu_starts_the_prompts_input_delay_again(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let answers = Rc::new(RefCell::new(0));
    let (log, chrome) = (answers.clone(), h.chrome.clone());
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, _: &ProtectedContentReply, _| {
            *log.borrow_mut() += 1
        })
        .detach()
    });
    let prompts = [(id.clone(), "https://a.example".to_owned())].into();
    h.chrome
        .update(h.cx, |c, cx| c.set_protected_content_prompts(prompts, cx));
    h.cx.run_until_parked();
    // It appeared under the menu, long ago.
    open_menu(&mut h, &id, point(px(400.), px(400.)));
    std::thread::sleep(PROMPT_INPUT_DELAY + Duration::from_millis(50));
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    click(&mut h, "protected-content-allow".into());
    assert_eq!(*answers.borrow(), 0);
}

#[gpui::test]
async fn hints_are_drawn_inside_the_card_and_never_take_clicks(cx: &mut TestAppContext) {
    let (mut h, ids) = open_with_vim(&["a.example", "b.example"], cx).await;
    let hint = |label: &str, x, y| Hint {
        label: label.into(),
        typed: 0,
        x,
        y,
    };
    let (x, y, width, _) = card(&h);
    let set = |h: &mut Harness<'_>, id: &str, hints| {
        h.chrome.update(h.cx, |c, cx| c.set_hints(id, hints, cx))
    };
    set(&mut h, &ids[0], vec![hint("a", 5, 5)]);
    assert!(!shown(&mut h, "hint-a"), "another tab's");
    let hints = vec![hint("s", 40, 30), hint("d", width as i32 - 4, 30)];
    set(&mut h, &ids[1], hints);
    assert!(shown(&mut h, "hint-s"));
    let bounds = h.cx.debug_bounds("hint-s").unwrap();
    assert_eq!(f32::from(bounds.left()), x + 40.);
    assert_eq!(f32::from(bounds.top()), y + 30.);
    // A click on a label is a click on what is under it.
    let clicked = Rc::new(RefCell::new(0));
    let count = clicked.clone();
    let id = ids[1].clone();
    h.chrome.update(h.cx, |chrome, cx| {
        let page = cx.new(|_| ClickCounter(count));
        chrome.set_views([(id, page.into())].into(), cx)
    });
    h.cx.run_until_parked();
    h.cx.simulate_click(bounds.center(), Modifiers::none());
    assert_eq!(*clicked.borrow(), 1);
    set(&mut h, &ids[1], Vec::new());
    assert!(!shown(&mut h, "hint-s"));
}

struct ClickCounter(Rc<RefCell<u32>>);

impl gpui::Render for ClickCounter {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, Styled as _};
        let clicked = self.0.clone();
        gpui::div()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |_, _, _| *clicked.borrow_mut() += 1)
    }
}

const BOTH: Devices = Devices {
    camera: true,
    microphone: true,
};
const CAMERA: Devices = Devices {
    camera: true,
    microphone: false,
};

/// Asks for `devices` in `tab` (as the app does) and collects the answers.
fn ask_for_devices(
    h: &mut Harness<'_>,
    tab: &str,
    devices: Devices,
) -> Rc<RefCell<Vec<DeviceReply>>> {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let (log, chrome) = (replies.clone(), h.chrome.clone());
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, reply: &DeviceReply, _| {
            log.borrow_mut().push(reply.clone())
        })
        .detach();
    });
    show_device_prompt(h, tab, devices);
    replies
}

fn show_device_prompt(h: &mut Harness<'_>, tab: &str, devices: Devices) {
    let origin = "https://a.example".to_owned();
    let prompts = [(tab.to_owned(), DeviceUse { origin, devices })].into();
    h.chrome
        .update(h.cx, |c, cx| c.set_device_prompts(prompts, cx));
    h.cx.run_until_parked();
}

fn device_reply(tab: &str, allow: bool, remember: bool) -> DeviceReply {
    DeviceReply {
        tab_id: tab.into(),
        allow,
        remember,
    }
}

fn a11y(h: &mut Harness<'_>) -> String {
    h.cx.run_until_parked();
    h.cx.update(|window, _| window.debug_a11y_tree_json())
        .expect("a11y tree built")
}

#[gpui::test]
async fn the_device_prompt_names_site_and_devices_and_waits(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_accessibility_activation();
    let id = tab_ids(&h)[0].clone();
    let replies = ask_for_devices(&mut h, &id, BOTH);
    let json = a11y(&mut h);
    let title = "Let https://a.example use your camera and microphone?";
    assert!(json.contains(title), "{json}");
    // No answer, and no tick, by a click that was meant for the page.
    click(&mut h, "devices-allow".into());
    click(&mut h, "devices-remember".into());
    assert_eq!(*replies.borrow(), []);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-allow".into());
    assert_eq!(*replies.borrow(), [device_reply(&id, true, false)]);
    assert!(!shown(&mut h, "devices"));
}

#[gpui::test]
async fn a_device_prompt_that_asks_for_more_waits_again(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let replies = ask_for_devices(&mut h, &id, CAMERA);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-remember".into());
    show_device_prompt(&mut h, &id, BOTH);
    click(&mut h, "devices-allow".into());
    assert_eq!(*replies.borrow(), []);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-allow".into());
    // The tick was for another question.
    assert_eq!(*replies.borrow(), [device_reply(&id, true, false)]);
}

#[gpui::test]
async fn a_device_answer_is_remembered_only_if_the_user_ticks_it(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    for (button, allow) in [("devices-allow", true), ("devices-block", false)] {
        let replies = ask_for_devices(&mut h, &id, BOTH);
        wait_out_the_input_delay(&mut h);
        click(&mut h, "devices-remember".into());
        click(&mut h, button.into());
        assert_eq!(*replies.borrow(), [device_reply(&id, allow, true)]);
    }
    // Escape only refuses this once, also with the tick.
    let replies = ask_for_devices(&mut h, &id, BOTH);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-remember".into());
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*replies.borrow(), [device_reply(&id, false, false)]);
}

#[gpui::test]
async fn the_device_prompt_works_with_the_keyboard(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.update(|window, _| window.activate_window());
    let id = tab_ids(&h)[0].clone();
    let replies = ask_for_devices(&mut h, &id, BOTH);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-remember".into());
    // Space takes the tick off again; then Block, then Allow.
    press(&mut h, "space tab tab enter");
    assert_eq!(*replies.borrow(), [device_reply(&id, true, false)]);
}

#[gpui::test]
async fn devices_go_before_protected_content(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let id = tab_ids(&h)[0].clone();
    let protected = protected_prompt(&mut h, &id, "https://a.example");
    let devices = ask_for_devices(&mut h, &id, BOTH);
    assert!(shown(&mut h, "devices") && !shown(&mut h, "protected-content"));
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-block".into());
    assert_eq!(devices.borrow().len(), 1);
    assert!(shown(&mut h, "protected-content"));
    // The second click of a double click does not answer the next prompt.
    click(&mut h, "protected-content-not-now".into());
    assert_eq!(*protected.borrow(), []);
}

fn set_in_use(h: &mut Harness<'_>, tabs: &[(&str, &str, Devices)]) {
    let tabs = tabs.iter().map(|(id, origin, devices)| {
        let origin = (*origin).to_owned();
        let devices = *devices;
        ((*id).to_owned(), DeviceUse { origin, devices })
    });
    let tabs = tabs.collect();
    h.chrome
        .update(h.cx, |c, cx| c.set_devices_in_use(tabs, cx));
    h.cx.run_until_parked();
}

#[gpui::test]
async fn devices_in_use_are_shown_for_every_tab_and_lead_to_it(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    h.cx.simulate_accessibility_activation();
    let ids = tab_ids(&h);
    let (first, second) = (
        format!("in-use-{}", ids[0]).leak() as &'static str,
        format!("in-use-{}", ids[1]).leak() as &'static str,
    );
    assert!(!shown(&mut h, first));
    set_in_use(
        &mut h,
        &[
            (&ids[0], "https://a.example", BOTH),
            (&ids[1], "https://b.example", CAMERA),
        ],
    );
    assert!(shown(&mut h, first) && shown(&mut h, second));
    let json = a11y(&mut h);
    for text in [
        "https://a.example uses your camera and microphone",
        "https://b.example uses your camera",
    ] {
        assert!(json.contains(text), "{text}: {json}");
    }
    click(&mut h, first.into());
    assert_eq!(h.user_commands(), [activate(&ids[0])]);
    // In compact mode there is no sidebar: over the page.
    h.cx.simulate_keystrokes("ctrl-s");
    let mut state = h.state.borrow().clone();
    state.compact = true;
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    let bounds = {
        assert!(shown(&mut h, first));
        h.cx.debug_bounds(first).unwrap()
    };
    let (x, _, width, _) = card(&h);
    assert!(f32::from(bounds.left()) > x + width / 2.);
    set_in_use(&mut h, &[]);
    assert!(!shown(&mut h, first));
}

#[gpui::test]
async fn the_settings_list_remembered_sites_and_remove_them(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example"]);
    let tab = state.spaces[0].tabs[0].id.clone();
    let mut h = open(state.clone(), cx).await;
    h.cx.simulate_accessibility_activation();
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(!shown(&mut h, "site-devices"), "nothing to list");
    state.remember_devices(&tab, "https://a.example", BOTH, true);
    state.remember_devices(&tab, "https://b.example", CAMERA, false);
    state.remember_notifications(&tab, "https://b.example", false);
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    assert!(shown(&mut h, "site-devices"));
    let json = a11y(&mut h);
    for text in [
        "Allowed: camera and microphone",
        "Blocked: camera, notifications",
    ] {
        assert!(json.contains(text), "{text}: {json}");
    }
    click(&mut h, "forget-site-1".into());
    let forget = |origin: &str| Command::ForgetSiteDevices {
        storage: None,
        origin: origin.into(),
    };
    assert_eq!(h.user_commands(), [forget("https://b.example")]);
    // The harness applied it, as the app does. The focus went to the site before.
    assert!(!shown(&mut h, "forget-site-1") && shown(&mut h, "forget-site-0"));
    h.cx.simulate_keystrokes("enter");
    assert_eq!(h.user_commands().last(), Some(&forget("https://a.example")));
    assert!(!shown(&mut h, "site-devices"));
}

#[gpui::test]
async fn a_prompt_that_goes_away_gives_its_focus_up(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example", "b.example"]), cx).await;
    let ids = tab_ids(&h);
    let stranded = |h: &mut Harness<'_>| {
        let chrome = h.chrome.clone();
        h.cx.update(|window, cx| chrome.read(cx).is_focus_on_a_gone_prompt(window))
    };
    ask_for_devices(&mut h, &ids[1], BOTH);
    wait_out_the_input_delay(&mut h);
    assert!(!stranded(&mut h));
    click(&mut h, "devices-remember".into());
    assert!(!stranded(&mut h), "it is still there");
    // Another tab, a page that goes, another question.
    let state = h.state.borrow().clone();
    let mut other = state.clone();
    other.apply(activate(&ids[0])).unwrap();
    h.chrome.update(h.cx, |c, cx| c.set_state(other, cx));
    assert!(stranded(&mut h));
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    show_device_prompt(&mut h, &ids[1], CAMERA);
    show_device_prompt(&mut h, &ids[1], BOTH);
    wait_out_the_input_delay(&mut h);
    click(&mut h, "devices-remember".into());
    h.chrome
        .update(h.cx, |c, cx| c.set_device_prompts([].into(), cx));
    assert!(stranded(&mut h));
}

#[gpui::test]
async fn the_page_gets_the_focus_back_after_the_last_site_was_removed(cx: &mut TestAppContext) {
    let (mut h, page) = settings_over_a_focused_page(cx).await;
    let mut state = h.state.borrow().clone();
    let tab = tab_ids(&h)[0].clone();
    state.remember_devices(&tab, "https://a.example", BOTH, true);
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    h.cx.run_until_parked();
    click(&mut h, "forget-site-0".into());
    assert!(!shown(&mut h, "site-devices"));
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    assert!(h.cx.update(|window, _| page.is_focused(window)));
}

/// Asks for notifications in `tab` (as the app does) and collects the answers.
fn ask_for_notifications(h: &mut Harness<'_>, tab: &str) -> Rc<RefCell<Vec<Option<bool>>>> {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let (log, chrome) = (replies.clone(), h.chrome.clone());
    let expected = tab.to_owned();
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, reply: &NotificationReply, _| {
            assert_eq!(reply.tab_id, expected);
            log.borrow_mut().push(reply.allow)
        })
        .detach();
    });
    let prompts = [(tab.to_owned(), "https://a.example".to_owned())].into();
    h.chrome
        .update(h.cx, |c, cx| c.set_notification_prompts(prompts, cx));
    h.cx.run_until_parked();
    replies
}

#[gpui::test]
async fn the_notification_prompt_names_the_site_and_waits(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_accessibility_activation();
    let id = tab_ids(&h)[0].clone();
    for (button, allow) in [
        ("notifications-allow", true),
        ("notifications-block", false),
    ] {
        let replies = ask_for_notifications(&mut h, &id);
        let json = a11y(&mut h);
        assert!(json.contains("Let https://a.example show notifications?"));
        assert!(!shown(&mut h, "devices-remember"), "always remembered");
        click(&mut h, button.into());
        assert_eq!(*replies.borrow(), [], "a click meant for the page");
        wait_out_the_input_delay(&mut h);
        click(&mut h, button.into());
        assert_eq!(*replies.borrow(), [Some(allow)]);
        assert!(!shown(&mut h, "notifications"));
    }
    // Escape is no answer for good.
    let replies = ask_for_notifications(&mut h, &id);
    click(&mut h, "notifications-allow".into());
    h.cx.simulate_keystrokes("escape");
    assert_eq!(*replies.borrow(), [None]);
}

#[gpui::test]
async fn focus_is_stranded_only_when_its_prompt_or_row_is_gone(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.update(|window, _| window.activate_window());
    let id = tab_ids(&h)[0].clone();
    let stranded = |h: &mut Harness<'_>| {
        let chrome = h.chrome.clone();
        h.cx.update(|window, cx| chrome.read(cx).is_focus_on_a_gone_prompt(window))
    };
    // The settings covered the prompt for a while, and gave it the focus back.
    ask_for_notifications(&mut h, &id);
    click(&mut h, "notifications-allow".into());
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(shown(&mut h, "settings"));
    // The app looks before the next frame is drawn.
    let chrome = h.chrome.clone();
    h.cx.update(|window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
        window.defer(cx, move |window, cx| {
            assert!(!chrome.read(cx).is_focus_on_a_gone_prompt(window))
        });
    });
    assert!(!stranded(&mut h), "the prompt is still open");
    h.chrome
        .update(h.cx, |c, cx| c.set_notification_prompts([].into(), cx));
    assert!(stranded(&mut h));
    // The row of a tab whose page stopped using the camera.
    set_in_use(&mut h, &[(&id, "https://a.example", CAMERA)]);
    click(&mut h, format!("in-use-{id}"));
    assert!(!stranded(&mut h));
    set_in_use(&mut h, &[]);
    assert!(stranded(&mut h));
}

#[gpui::test]
async fn a_screen_reader_removes_a_site_and_the_focus_stays_in_the_settings(
    cx: &mut TestAppContext,
) {
    // "Remove" of the last site, pressed without a frame that saw it focused.
    let (mut h, page) = settings_over_a_focused_page(cx).await;
    let mut state = h.state.borrow().clone();
    let tab = tab_ids(&h)[0].clone();
    state.remember_notifications(&tab, "https://a.example", true);
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    h.cx.run_until_parked();
    let bounds = h.cx.debug_bounds("forget-site-0").unwrap();
    h.cx.update(|window, cx| {
        for event in [
            gpui::PlatformInput::MouseDown(MouseDownEvent {
                position: bounds.center(),
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            gpui::PlatformInput::MouseUp(MouseUpEvent {
                position: bounds.center(),
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
        ] {
            window.dispatch_event(event, cx);
        }
    });
    h.cx.run_until_parked();
    assert!(!shown(&mut h, "site-devices"));
    h.cx.simulate_keystrokes("escape");
    h.cx.run_until_parked();
    assert!(h.cx.update(|window, _| page.is_focused(window)));
}

fn sources(names: &[&str]) -> Vec<ImportSource> {
    let source = |name: &&str| ImportSource {
        id: format!("id-{name}"),
        browser: (*name).into(),
        profile: format!("{name} profile"),
    };
    names.iter().map(source).collect()
}

fn set_sources(h: &mut Harness<'_>, names: &[&str]) {
    let sources = sources(names);
    h.chrome
        .update(h.cx, |c, cx| c.set_import_sources(sources, cx));
}

fn import(name: &str, space_id: &str) -> Command {
    Command::Import {
        source_id: format!("id-{name}"),
        space_id: space_id.into(),
    }
}

#[gpui::test]
async fn the_settings_import_from_a_found_browser(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let asked = Rc::new(RefCell::new(0));
    let count = asked.clone();
    let chrome = h.chrome.clone();
    h.cx.update(|_, cx| {
        cx.subscribe(&chrome, move |_, _: &ListImportSources, _| {
            *count.borrow_mut() += 1
        })
        .detach()
    });
    h.cx.run_until_parked();
    assert_eq!(*asked.borrow(), 0, "nobody looks before the settings open");
    h.cx.simulate_keystrokes("ctrl-,");
    h.cx.run_until_parked();
    assert_eq!(*asked.borrow(), 1);
    assert!(shown(&mut h, "import") && !shown(&mut h, "import-0"));
    set_sources(&mut h, &["Chrome", "Firefox"]);
    // One space: nothing to choose.
    assert!(shown(&mut h, "import-1") && !shown(&mut h, "import-space-0"));
    click(&mut h, "import-1".into());
    // By keyboard: mode, engine, security updates, new versions, then the first source.
    h.cx.simulate_keystrokes("shift-tab enter");
    let space = h.state.borrow().active_space_id.clone();
    assert_eq!(
        h.user_commands(),
        [import("Firefox", &space), import("Chrome", &space)]
    );
    assert!(shown(&mut h, "settings"), "they stay open");
}

#[gpui::test]
async fn an_import_goes_into_the_chosen_space(cx: &mut TestAppContext) {
    let mut state = state_with_tabs(&["a.example"]);
    let first = state.active_space_id.clone();
    state
        .apply(Command::NewSpace {
            name: "Work".into(),
            color: "#112233".into(),
            icon: suvo_model::Icon::Work,
            isolated: false,
        })
        .unwrap();
    let second = state.active_space_id.clone();
    let mut h = open(state, cx).await;
    h.cx.simulate_keystrokes("ctrl-,");
    set_sources(&mut h, &["Chrome"]);
    h.cx.run_until_parked();
    // The active space, until another one is chosen.
    click(&mut h, "import-0".into());
    click(&mut h, "import-space-0".into());
    click(&mut h, "import-0".into());
    // The arrow keys choose too.
    h.cx.simulate_keystrokes("shift-tab down tab enter");
    assert_eq!(
        h.user_commands(),
        [
            import("Chrome", &second),
            import("Chrome", &first),
            import("Chrome", &second)
        ]
    );
    // The chosen space goes: the active one again.
    let mut state = h.state.borrow().clone();
    state
        .apply(Command::DeleteSpace {
            space_id: second.clone(),
        })
        .unwrap();
    *h.state.borrow_mut() = state.clone();
    h.chrome.update(h.cx, |c, cx| c.set_state(state, cx));
    if !shown(&mut h, "settings") {
        h.cx.simulate_keystrokes("ctrl-,");
    }
    click(&mut h, "import-0".into());
    assert_eq!(h.user_commands().last(), Some(&import("Chrome", &first)));
}

#[gpui::test]
async fn the_first_run_screen_offers_an_import_only_if_there_is_one(cx: &mut TestAppContext) {
    let mut h = open(first_run(), cx).await;
    assert!(!shown(&mut h, "import"));
    set_sources(&mut h, &["Chrome"]);
    assert!(shown(&mut h, "import"));
    // Enter starts browsing, except on the button itself.
    h.cx.simulate_keystrokes("tab tab tab tab enter");
    let space = h.state.borrow().active_space_id.clone();
    assert_eq!(h.user_commands(), [import("Chrome", &space)]);
    assert!(shown(&mut h, "onboarding"));
    h.cx.simulate_keystrokes("tab enter");
    assert_eq!(h.user_commands().last(), Some(&Command::FinishOnboarding));
}

#[gpui::test]
async fn the_result_of_an_import_shows_in_the_settings_or_as_a_toast(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    let status = |h: &mut Harness<'_>, text: &str, running| {
        h.chrome
            .update(h.cx, |c, cx| c.set_import_status(text, running, cx))
    };
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(!shown(&mut h, "import-status"));
    status(&mut h, "Importing", true);
    assert!(shown(&mut h, "import-status"));
    // Closed and opened again while it runs.
    h.cx.simulate_keystrokes("escape ctrl-,");
    assert!(shown(&mut h, "import-status"));
    status(&mut h, "Imported", false);
    assert!(shown(&mut h, "import-status") && !shown(&mut h, "toast"));
    h.cx.simulate_keystrokes("escape");
    status(&mut h, "Importing", true);
    assert!(!shown(&mut h, "toast"));
    status(&mut h, "Imported", false);
    assert!(shown(&mut h, "toast"));
    // Old news the next time.
    h.cx.simulate_keystrokes("ctrl-,");
    assert!(!shown(&mut h, "import-status"));
}

#[gpui::test]
async fn the_command_bar_leads_to_the_import(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_keystrokes("ctrl-l");
    h.cx.simulate_input("import");
    h.cx.simulate_keystrokes("down enter");
    assert!(shown(&mut h, "settings"));
}

#[gpui::test]
async fn blocking_goes_off_for_a_site_and_comes_back_in_the_settings(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["www.a.example"]), cx).await;
    h.cx.simulate_accessibility_activation();
    let set = |enabled| Command::SetSiteShield {
        site: "a.example".into(),
        enabled,
    };
    assert!(a11y(&mut h).contains("blocked. Click to reload a.example without"));
    click(&mut h, "shield".into());
    assert_eq!(h.user_commands(), [set(false)]);
    assert!(a11y(&mut h).contains("not blocked on a.example. Click to reload"));
    click(&mut h, "shield".into());
    assert_eq!(h.user_commands().last(), Some(&set(true)));
    click(&mut h, "shield".into());
    h.cx.simulate_keystrokes("ctrl-,");
    click(&mut h, "block-again-0".into());
    assert_eq!(h.user_commands().last(), Some(&set(true)));
    assert!(!shown(&mut h, "block-again-0"));
    click(&mut h, "blocking".into());
    let everywhere = |enabled| Command::SetShield { enabled };
    assert_eq!(h.user_commands().last(), Some(&everywhere(false)));
    h.cx.simulate_keystrokes("escape");
    assert!(a11y(&mut h).contains("not blocked anywhere. Click"));
    click(&mut h, "shield".into());
    assert_eq!(h.user_commands().last(), Some(&everywhere(true)));
}

#[gpui::test]
async fn downloads_fold_away_and_a_new_one_brings_them_back(cx: &mut TestAppContext) {
    let mut h = open(State::default(), cx).await;
    assert!(!shown(&mut h, "toggle-downloads"), "nothing to show");
    let file = |id, received| {
        let mut file = Download::new(id, "a.pdf", "http://a.example", "/d/a.pdf".into());
        let total = Some(10);
        file.state = DownloadState::InProgress { received, total };
        file
    };
    set_downloads(&mut h, vec![file(1, 1)]);
    assert!(shown(&mut h, "downloads") && !shown(&mut h, "downloads-progress"));
    click(&mut h, "toggle-downloads".into());
    assert!(!shown(&mut h, "downloads") && shown(&mut h, "downloads-progress"));
    // How far one of unknown size is, nobody knows; it does not hide how far the other is.
    let mut unknown = file(1, 1);
    unknown.state = DownloadState::InProgress {
        received: 5,
        total: None,
    };
    set_downloads(&mut h, vec![unknown]);
    assert!(!shown(&mut h, "downloads") && !shown(&mut h, "downloads-progress"));
    // It goes on: still folded.
    let mut done = file(1, 10);
    set_downloads(&mut h, vec![file(1, 5)]);
    assert!(!shown(&mut h, "downloads"));
    done.state = DownloadState::Complete;
    set_downloads(&mut h, vec![done.clone()]);
    assert!(!shown(&mut h, "downloads") && !shown(&mut h, "downloads-progress"));
    set_downloads(&mut h, vec![file(2, 0), done.clone()]);
    assert!(shown(&mut h, "downloads"));
    click(&mut h, "toggle-downloads".into());
    let mut failed = file(2, 5);
    failed.state = DownloadState::Failed;
    set_downloads(&mut h, vec![failed, done]);
    assert!(shown(&mut h, "downloads"), "a failure is not hidden");
    // Unless it is too old for the list.
    let mut many: Vec<_> = (1..=6).rev().map(|id| file(id, 1)).collect();
    set_downloads(&mut h, many.clone());
    click(&mut h, "toggle-downloads".into());
    many[5].state = DownloadState::Failed;
    set_downloads(&mut h, many);
    assert!(!shown(&mut h, "downloads"));
}

#[gpui::test]
async fn the_downloads_button_leaves_the_keys_with_the_page(cx: &mut TestAppContext) {
    let mut h = open(state_with_tabs(&["a.example"]), cx).await;
    h.cx.simulate_accessibility_activation();
    let mut file = Download::new(1, "a.pdf", "http://a.example", "/d/a.pdf".into());
    file.state = DownloadState::InProgress {
        received: 1000,
        total: Some(u64::MAX),
    };
    let mut second = file.clone();
    second.id = 2;
    set_downloads(&mut h, vec![second, file]);
    let page = h.cx.update(|_, cx| cx.focus_handle());
    h.cx.update(|window, cx| window.focus(&page, cx));
    click(&mut h, "toggle-downloads".into());
    assert!(h.cx.update(|window, _| page.is_focused(window)));
    assert!(shown(&mut h, "downloads-progress"));
    assert!(a11y(&mut h).contains("Downloads, 2 running"));
}

#[gpui::test]
async fn many_spaces_wrap_and_push_no_button_out_of_the_sidebar(cx: &mut TestAppContext) {
    let mut state = State::default();
    for i in 1..9 {
        let mut space = state.spaces[0].clone();
        space.id = format!("s{i}");
        state.spaces.push(space);
    }
    let mut h = open(state, cx).await;
    let file = Download::new(1, "a.pdf", "http://a.example", "/d/a.pdf".into());
    set_downloads(&mut h, vec![file]);
    let (first, last) = (h.bounds("space-0"), h.bounds("space-8"));
    assert!(last.top() >= first.bottom());
    for button in ["space-8", "toggle-downloads", "open-settings"] {
        let right = f32::from(h.bounds(button).right());
        assert!(
            right <= Theme::default().size.sidebar_width,
            "{button}: {right}"
        );
    }
}
