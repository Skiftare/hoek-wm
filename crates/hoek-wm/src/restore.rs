//! Distinguish our temporary minimize from OS/user-controlled visibility state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Policy {
    Leave,
    OriginalNormal,
    PreserveCurrent,
}
pub fn policy(
    changed: bool,
    parked_by_hoek: bool,
    visible: bool,
    user_fullscreen: bool,
    user_maximized: bool,
) -> Policy {
    // An app which has gone genuinely hidden or switched fullscreen by itself
    // should stay that way. A queued or completed Hoek minimize must be undone.
    if !changed && !parked_by_hoek || !visible || user_fullscreen {
        return Policy::Leave;
    }
    if parked_by_hoek && !user_maximized {
        Policy::OriginalNormal
    } else {
        Policy::PreserveCurrent
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parked_restores_even_before_async_minimize_observed() {
        assert_eq!(
            policy(false, true, true, false, false),
            Policy::OriginalNormal
        );
    }
    #[test]
    fn user_minimize_or_maximize_is_preserved() {
        assert_eq!(
            policy(true, false, true, false, false),
            Policy::PreserveCurrent
        );
        assert_eq!(
            policy(true, true, true, false, true),
            Policy::PreserveCurrent
        );
    }
    #[test]
    fn floating_hidden_fullscreen_go_untouched() {
        assert_eq!(policy(false, false, true, false, false), Policy::Leave);
        assert_eq!(policy(true, false, false, false, false), Policy::Leave);
        assert_eq!(policy(true, false, true, true, false), Policy::Leave);
    }
}
