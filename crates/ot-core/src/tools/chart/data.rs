//! What the interface draws.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub price: f64,
    pub volume: f64,
}

/// One line of a comparison.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub label: String,
    pub values: Vec<f64>,
}

/// Stored in sessions, so every field but `kind` may be missing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartData {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// candlestick
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bars: Option<Vec<Bar>>,
    /// Numbers, or named series for `compare`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<Series>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub times: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// sparkcolumn: up or down per column
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirs: Option<Vec<bool>>,
    /// heatmap, multiline, stacked, boxplot: one row each
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matrix: Option<Vec<Vec<f64>>>,
    /// waterfall
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// scatter
    #[serde(skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<Point>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<u32>>,
    /// gauge, donut
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// compare: the axis, in %
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<(f64, f64)>,
    /// depth
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bids: Option<Vec<Level>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asks: Option<Vec<Level>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Series {
    Numbers(Vec<f64>),
    Named(Vec<Named>),
}

impl ChartData {
    pub fn numbers(&self) -> &[f64] {
        if let Some(Series::Numbers(list)) = &self.series {
            list
        } else {
            &[]
        }
    }

    pub fn named(&self) -> &[Named] {
        if let Some(Series::Named(list)) = &self.series {
            list
        } else {
            &[]
        }
    }
}

/// Change over a chart's period, in %: first close to last close, the same base for the candles' summary and
/// header and for comparisons. None when the base is 0.
pub fn period_change(from: f64, to: f64) -> Option<f64> {
    (from != 0.0).then(|| (to - from) / from.abs() * 100.0)
}
