//! What a design still needs, why, and how one learns it. Knows no window.
//!
//! [`Path`] looks at a project and says how far each step is: schematic, parts, placement,
//! tracks, check, files. What is open is a list of [`Tip`]s, the same type in which checks and
//! advice of all kinds reach the person. A tip can name a [`Lesson`], which explains it. A
//! [`Course`] leads through a first real board by looking at the design, not at the clicks.

mod course;
mod figure;
mod lesson;
mod on_board;
mod on_page;
mod path;
mod room;
mod tip;

pub use course::{Ask, Course, Do, Gap, Goal, Task, course, courses};
pub use figure::{Figure, Mark as Drawn, Pencil, Side};
pub use lesson::{Block, Lesson, lesson, lessons};
pub use on_page::is_open_pin;
pub use path::{Act, Next, Path, Stage, State, Step};
pub use room::{TooSmall, common_size, too_small};
pub use tip::{Basis, Change, Fix, Level, Mark, Shape, Tip};
