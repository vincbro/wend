use serde::Deserialize;

/// How the lines around a floating box are drawn, and the lines inside one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Border {
    #[default]
    Rounded,
    Square,
    Double,
    Thick,
}
