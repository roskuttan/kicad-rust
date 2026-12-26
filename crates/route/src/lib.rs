//! Interactive routing: tracks and vias that find their way around others, or push them aside.
//! Single tracks go as KiCad's push-and-shove router leads them. The two lines of a pair are led as
//! one wide line, which finds ways that KiCad does not see.

mod alike;
mod bent;
mod bundle;
mod carry;
mod chain;
mod changes;
mod circle;
mod cluster;
mod dir;
mod drag;
mod edit;
mod escape;
mod fan;
mod gates;
mod hash;
mod hull;
mod index;
mod item;
mod lay;
mod joints;
mod lead;
mod line;
mod load;
mod mate;
mod maze;
mod mend;
mod neck;
mod optimize;
mod pair;
mod pair_tidy;
mod pick;
mod place;
mod place_bus;
mod place_pair;
mod places;
#[cfg(test)]
mod probe;
mod rejoin;
mod ribbon;
mod router;
mod rules;
mod seg;
mod settings;
mod shove;
mod slide;
#[cfg(test)]
mod tests;
mod together;
mod tips;
mod trail;
mod triangle;
mod tune;
mod via;
mod walk;
mod wide;
mod world;

pub use carry::Pose;
pub use changes::{Added, Changes, Copper};
pub use dir::CornerMode;
pub use escape::{Escape, Escaped, Fate, Idea, Trouble, What, Why, ideas};
pub use pick::{Grid, Pointer, Spot};
pub use places::Place;
pub use rejoin::{Rejoined, rejoin, torn};
pub use router::{JoinEnd, Refusal, Router, Starts, Wish};
pub use settings::{Mode, Settings, Sizes, Tidying};
pub use tune::{
    Corners, Near, Pattern, Purpose, Reason, SavedShape, Shaped, Side, Task, Tuner, Tuning,
};
pub use world::ItemId;
