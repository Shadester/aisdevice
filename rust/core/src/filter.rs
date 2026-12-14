//! Which ship categories are shown. Bit i of the mask = category i shown, bit [`CATS`] = moving ships only.
//! Persistence (flash) is the firmware's job; this is just the logic.
use crate::shipinfo::{category, CATS};

const ALL_CATS: u16 = (1 << CATS) - 1;
const MOVING_BIT: u16 = 1 << CATS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter(pub u16);

impl Default for Filter {
    fn default() -> Self {
        Filter(ALL_CATS)
    }
}

impl Filter {
    pub fn cat_on(&self, cat: usize) -> bool {
        self.0 >> cat & 1 != 0
    }

    pub fn set_cat(&mut self, cat: usize, on: bool) {
        self.0 = if on { self.0 | 1 << cat } else { self.0 & !(1 << cat) };
    }

    pub fn moving_only(&self) -> bool {
        self.0 & MOVING_BIT != 0
    }

    pub fn set_moving_only(&mut self, on: bool) {
        self.0 = if on { self.0 | MOVING_BIT } else { self.0 & !MOVING_BIT };
    }

    /// True when anything is hidden.
    pub fn active(&self) -> bool {
        self.0 & (ALL_CATS | MOVING_BIT) != ALL_CATS
    }

    pub fn shows(&self, ship_type: u8, sog: f32) -> bool {
        !self.active() || (self.cat_on(category(ship_type)) && !(self.moving_only() && sog < 0.5))
    }
}
