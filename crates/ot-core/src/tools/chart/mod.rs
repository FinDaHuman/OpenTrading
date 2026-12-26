//! `chart_render`: a colour chart from data the model already has. The interface paints it from [`ChartData`];
//! the model reads a few numbers it can quote, never the picture.

mod data;
mod extract;
mod render;
mod summary;

pub use data::{Bar, ChartData, Level, Named, Point, period_change};
pub use render::chart_render;
