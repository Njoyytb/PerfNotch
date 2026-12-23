//! Test-only dummy indicator: proves that a new indicator is one file plus one line in the
//! registry, and that the interface draws it without any change.

use super::{Detail, Indicator, Reading};

pub struct Disque;

impl Indicator for Disque {
    fn id(&self) -> &'static str {
        "disque"
    }
    fn label(&self) -> &'static str {
        "DISK"
    }
    fn order(&self) -> i32 {
        40
    }
    fn description(&self) -> &'static str {
        "Dummy indicator used by the tests"
    }

    fn sample(&mut self) -> Reading {
        Reading::percent(50.0, vec![Detail::new("Used", "50%")])
    }
}
