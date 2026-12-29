//! Which chunks a session simulates.
//!
//! This is addressing only. A recipe names the chunks that exist and are
//! computed: it is not a wall, an observer's activation radius, or geometry,
//! and chunks of a chart meet the same way however the set was named.

use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId};

use crate::{ActiveChunkShape, RuntimeError};

/// The most chunks one rectangle may name: 32 by 32.
pub const MAX_RECTANGLE_CHUNKS: usize = 1024;

/// How far from the chart origin a rectangle may reach, in chunks.
pub(crate) const MAX_CHUNK_OFFSET: i32 = 1 << 20;

/// A block of chunks in a chart's z = 0 plane, named by its least corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkRectangle {
    min_x: i32,
    min_y: i32,
    width: u16,
    height: u16,
}

impl ChunkRectangle {
    pub fn new(min_x: i32, min_y: i32, width: u16, height: u16) -> Result<Self, RuntimeError> {
        let chunks = usize::from(width) * usize::from(height);
        if chunks == 0 || chunks > MAX_RECTANGLE_CHUNKS {
            return Err(RuntimeError::InvalidActiveRegion(
                "a rectangle holds between one and 1024 chunks",
            ));
        }
        let within = |min: i32, extent: u16| {
            min >= -MAX_CHUNK_OFFSET
                && min
                    .checked_add(i32::from(extent))
                    .is_some_and(|end| end <= MAX_CHUNK_OFFSET)
        };
        if !within(min_x, width) || !within(min_y, height) {
            return Err(RuntimeError::InvalidActiveRegion(
                "a rectangle reaches too far from the chart origin",
            ));
        }
        Ok(Self {
            min_x,
            min_y,
            width,
            height,
        })
    }

    pub const fn min_x(self) -> i32 {
        self.min_x
    }

    pub const fn min_y(self) -> i32 {
        self.min_y
    }

    pub const fn width(self) -> u16 {
        self.width
    }

    pub const fn height(self) -> u16 {
        self.height
    }
}

/// The active chunks of a shape, x fastest, then y.
pub(crate) fn active_chunk_keys(
    chart_id: SpatialChartId,
    radius: u8,
    shape: ActiveChunkShape,
) -> Vec<ChartChunkCoord> {
    let radius = i32::from(radius);
    let (xs, ys) = match shape {
        ActiveChunkShape::Line => (-radius..radius + 1, 0..1),
        ActiveChunkShape::Area => (-radius..radius + 1, -radius..radius + 1),
        ActiveChunkShape::Rectangle(rectangle) => (
            rectangle.min_x..rectangle.min_x + i32::from(rectangle.width),
            rectangle.min_y..rectangle.min_y + i32::from(rectangle.height),
        ),
    };
    ys.flat_map(|y| {
        xs.clone()
            .map(move |x| ChartChunkCoord::new(chart_id, ChunkCoord::new(x, y, 0)))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use causafera_types::SimulationTime;

    use super::*;
    use crate::digests::chunk_lanes;
    use crate::{
        RuntimeConfig, RuntimeRecipeSnapshot, decode_runtime_recipe_section,
        encode_runtime_recipe_section,
    };

    /// No two chunks a rectangle may name share a hash, so their cell and
    /// bootstrap identities start apart. Proven, not sampled: the fold is
    /// linear, so two chunks collide only if the XOR of their coordinates is
    /// in its kernel.
    #[test]
    fn no_two_admissible_chunks_of_a_chart_share_a_hash() {
        // Gaussian elimination over GF(2) of the fold of each x and y bit.
        let mut pivots = BTreeMap::<u32, (u64, u32, u32)>::new();
        let mut kernel = vec![(0_u32, 0_u32)];
        let bits = (0..32).map(|bit| (1_u32 << bit, 0));
        for (mut x, mut y) in bits.chain((0..32).map(|bit| (0, 1_u32 << bit))) {
            let mut lanes = chunk_lanes(x as i32, y as i32, 0);
            while lanes != 0 {
                let top = lanes.ilog2();
                let Some(&(other, other_x, other_y)) = pivots.get(&top) else {
                    pivots.insert(top, (lanes, x, y));
                    break;
                };
                (lanes, x, y) = (lanes ^ other, x ^ other_x, y ^ other_y);
            }
            if lanes == 0 {
                let shifted = kernel
                    .iter()
                    .map(|&(a, b)| (a ^ x, b ^ y))
                    .collect::<Vec<_>>();
                kernel.extend(shifted);
            }
        }
        // The XOR of two admissible coordinates is small, or small inverted.
        let span = 2 * MAX_CHUNK_OFFSET as u32;
        let reachable = |difference: u32| difference < span || difference > u32::MAX - span;
        assert!(kernel.len() > 1, "the fold of 64 bits into 64 has a kernel");
        for &(x, y) in &kernel[1..] {
            assert!(!(reachable(x) && reachable(y)), "{x:#x} {y:#x} collide");
        }
    }

    #[test]
    fn a_rectangle_recipe_has_its_own_major() {
        let mut config = RuntimeConfig::new(1);
        config.active_chunk_radius = 0;
        config.active_chunk_shape =
            ActiveChunkShape::Rectangle(ChunkRectangle::new(-3, 2, 4, 5).unwrap());
        let recipe = RuntimeRecipeSnapshot {
            seed: 1,
            config,
            system_registrations: Vec::new(),
            completed_time: SimulationTime::new(0),
        };
        let mut bytes = encode_runtime_recipe_section(&recipe);
        assert_eq!(bytes[..2], 8_u16.to_le_bytes());
        assert_eq!(decode_runtime_recipe_section(&bytes).unwrap(), recipe);
        bytes[..2].copy_from_slice(&7_u16.to_le_bytes());
        assert!(decode_runtime_recipe_section(&bytes).is_err());
    }
}
