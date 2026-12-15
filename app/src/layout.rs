//! Window layout for the spike: the chrome view fills the window, the content view
//! sits in a hard-coded card rectangle (later it comes from `contentBounds`).

/// Width of the sidebar area left of the content card, in DIP.
pub const SIDEBAR_WIDTH: i32 = 260;
/// Gap around the content card, in DIP.
pub const CARD_MARGIN: i32 = 10;

/// Content card rectangle `(x, y, width, height)` for a window client area.
pub fn content_rect(width: i32, height: i32) -> (i32, i32, i32, i32) {
    (
        SIDEBAR_WIDTH,
        CARD_MARGIN,
        (width - SIDEBAR_WIDTH - CARD_MARGIN).max(0),
        (height - 2 * CARD_MARGIN).max(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_sits_right_of_sidebar_with_margins() {
        assert_eq!(content_rect(1280, 800), (260, 10, 1010, 780));
    }

    #[test]
    fn tiny_windows_never_yield_negative_sizes() {
        assert_eq!(content_rect(100, 5), (260, 10, 0, 0));
    }
}
