//! How a shoot is cut into batches: the owner's choice, saved with each folder.

use std::fmt;
use std::str::FromStr;

/// What one batch is (Settings → General → Batch by, and the first-open prompt).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum BatchingMode {
    /// Snap to whistle, plus the celebration right after: neighbouring bursts merge into a play.
    #[default]
    Plays,
    /// Every burst stands alone.
    Bursts,
}

impl BatchingMode {
    /// Value stored in `session.batching_mode` and in `settings.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            BatchingMode::Plays => "plays",
            BatchingMode::Bursts => "bursts",
        }
    }

    /// An unknown value reads as the default, the way [`crate::RatingMode::from_db`] does.
    pub fn from_db(value: &str) -> BatchingMode {
        value.parse().unwrap_or_default()
    }
}

impl fmt::Display for BatchingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BatchingMode {
    type Err = ();

    fn from_str(s: &str) -> Result<BatchingMode, ()> {
        match s.trim().to_ascii_lowercase().as_str() {
            "plays" => Ok(BatchingMode::Plays),
            "bursts" => Ok(BatchingMode::Bursts),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stored_value_round_trips_and_an_unknown_one_is_the_default() {
        for mode in [BatchingMode::Plays, BatchingMode::Bursts] {
            assert_eq!(BatchingMode::from_db(mode.as_str()), mode);
        }
        assert_eq!(BatchingMode::from_db("drives"), BatchingMode::Plays);
        assert_eq!("drives".parse::<BatchingMode>(), Err(()));
    }
}
