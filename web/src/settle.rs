//! Keys act on what you saw. What changed by itself a moment ago has not been seen yet, and the
//! second press of a double press is not meant for what the first one brought up.

/// Long enough to notice a change; also what a double press takes.
pub const MOMENT: f64 = 400.0;

/// Something on screen that keys act on. Times are in milliseconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown<T> {
    now: T,
    changed: Option<f64>,
    acted: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    Yes,
    /// Pressed twice.
    Again,
    /// It has just changed.
    Unseen,
}

impl<T: PartialEq> Shown<T> {
    /// It is `to` now. `yours` when you brought that about: moved the cursor, typed.
    pub fn show(&mut self, to: T, yours: bool, at: f64) {
        if self.now == to {
            return;
        }
        self.now = to;
        self.changed = (!yours).then_some(at);
        if yours {
            self.acted = None;
        }
    }
    /// It moved in some way `T` doesn't tell.
    pub fn disturb(&mut self, at: f64) {
        self.changed = Some(at);
    }
    pub fn acted(&mut self, at: f64) {
        self.acted = Some(at);
    }
    pub fn ready(&self, at: f64) -> Ready {
        let just = |t: Option<f64>| t.is_some_and(|t| at - t < MOMENT);
        if just(self.acted) {
            Ready::Again
        } else if just(self.changed) {
            Ready::Unseen
        } else {
            Ready::Yes
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown() -> Shown<&'static str> {
        let mut s = Shown::default();
        s.show("answer A", true, 0.0);
        s
    }

    #[test]
    fn a_change_by_itself_must_be_seen_first() {
        let mut s = shown();
        assert_eq!(s.ready(0.0), Ready::Yes);
        s.show("answer B", false, 1000.0);
        assert_eq!(s.ready(1399.0), Ready::Unseen);
        assert_eq!(s.ready(1400.0), Ready::Yes);
    }

    #[test]
    fn a_redraw_of_the_same_is_no_change_and_hides_none() {
        let mut s = shown();
        s.show("answer A", false, 50.0);
        assert_eq!(s.ready(51.0), Ready::Yes);
        s.show("answer B", false, 100.0);
        s.show("answer B", false, 300.0);
        // A key that moved nothing hasn't shown you anything either.
        s.show("answer B", true, 310.0);
        assert_eq!(s.ready(499.0), Ready::Unseen);
        assert_eq!(s.ready(500.0), Ready::Yes);
    }

    #[test]
    fn moving_there_yourself_is_seeing_it() {
        let mut s = shown();
        s.show("answer B", false, 100.0);
        s.show("open C", true, 150.0);
        assert_eq!(s.ready(151.0), Ready::Yes);
    }

    #[test]
    fn a_double_press_is_one_even_when_the_next_row_comes_up() {
        let mut s = shown();
        s.acted(0.0);
        s.show("answer B", false, 80.0);
        assert_eq!(s.ready(200.0), Ready::Again);
        assert_eq!(s.ready(450.0), Ready::Unseen);
        assert_eq!(s.ready(480.0), Ready::Yes);
        // Unless you moved on in between.
        s.acted(500.0);
        s.show("open C", true, 550.0);
        assert_eq!(s.ready(600.0), Ready::Yes);
    }
}
