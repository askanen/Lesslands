use std::fmt;

pub const XZ_LIMIT: i32 = 1 << 25;
pub const Y_LIMIT: i32 = 1 << 16;
pub const MAX_STEP: i32 = 4096;
pub const MAX_LANES: usize = 1 << 21;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridError {
    EmptyAxis,
    BadStep,
    OutOfRange,
    TooLarge,
}

impl fmt::Display for GridError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyAxis => "a grid axis has no point",
            Self::BadStep => "grid step out of range",
            Self::OutOfRange => "grid position out of range",
            Self::TooLarge => "too many grid points",
        })
    }
}

impl std::error::Error for GridError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Axis {
    origin: i32,
    step: i32,
    count: u32,
}

impl Axis {
    fn last(self) -> i64 {
        i64::from(self.origin) + i64::from(self.step) * (i64::from(self.count) - 1)
    }

    fn index_of(self, value: i32) -> Option<usize> {
        let offset = i64::from(value) - i64::from(self.origin);
        let step = i64::from(self.step);
        if offset < 0 || offset % step != 0 {
            return None;
        }
        let index = usize::try_from(offset / step).ok()?;
        (index < self.count as usize).then_some(index)
    }

    fn cells(self, size: i32) -> Result<Self, GridError> {
        let low = self.origin.div_euclid(size);
        let high = self.last().div_euclid(i64::from(size)) + 1;
        Ok(Self {
            origin: low * size,
            step: size,
            count: u32::try_from(high - i64::from(low) + 1).map_err(|_| GridError::OutOfRange)?,
        })
    }

    fn flat() -> Self {
        Self {
            origin: 0,
            step: 1,
            count: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    axes: [Axis; 3],
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            axes: [Axis::flat(); 3],
        }
    }
}

impl Grid {
    pub fn new(origin: [i32; 3], step: [i32; 3], count: [u32; 3]) -> Result<Self, GridError> {
        let [ox, oy, oz] = origin;
        let [sx, sy, sz] = step;
        let [nx, ny, nz] = count;
        let axes = [
            Axis {
                origin: ox,
                step: sx,
                count: nx,
            },
            Axis {
                origin: oy,
                step: sy,
                count: ny,
            },
            Axis {
                origin: oz,
                step: sz,
                count: nz,
            },
        ];
        Self::from_axes(axes)
    }

    fn from_axes(axes: [Axis; 3]) -> Result<Self, GridError> {
        if axes.iter().any(|a| a.count == 0) {
            return Err(GridError::EmptyAxis);
        }
        if axes.iter().any(|a| !(1..=MAX_STEP).contains(&a.step)) {
            return Err(GridError::BadStep);
        }
        let lanes = axes
            .iter()
            .try_fold(1usize, |acc, a| acc.checked_mul(a.count as usize))
            .ok_or(GridError::TooLarge)?;
        if lanes > MAX_LANES {
            return Err(GridError::TooLarge);
        }
        let limits = [XZ_LIMIT, Y_LIMIT, XZ_LIMIT];
        for (axis, limit) in axes.iter().zip(limits) {
            if i64::from(axis.origin) < -i64::from(limit) || axis.last() > i64::from(limit) {
                return Err(GridError::OutOfRange);
            }
        }
        Ok(Self { axes })
    }

    pub fn point(x: i32, y: i32, z: i32) -> Result<Self, GridError> {
        Self::new([x, y, z], [1; 3], [1; 3])
    }

    pub fn origin(&self) -> [i32; 3] {
        self.axes.map(|a| a.origin)
    }

    pub fn step(&self) -> [i32; 3] {
        self.axes.map(|a| a.step)
    }

    pub fn count(&self) -> [u32; 3] {
        self.axes.map(|a| a.count)
    }

    pub fn lanes(&self) -> usize {
        self.axes.iter().map(|a| a.count as usize).product()
    }

    pub fn position(&self, lane: usize) -> Option<[i32; 3]> {
        if lane >= self.lanes() {
            return None;
        }
        let [x, y, z] = self.axes;
        let iy = lane % y.count as usize;
        let rest = lane / y.count as usize;
        let iz = rest % z.count as usize;
        let ix = rest / z.count as usize;
        Some([
            x.origin + x.step * ix as i32,
            y.origin + y.step * iy as i32,
            z.origin + z.step * iz as i32,
        ])
    }

    pub fn lane_of(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let [ax, ay, az] = self.axes;
        let (ix, iy, iz) = (ax.index_of(x)?, ay.index_of(y)?, az.index_of(z)?);
        Some((ix * az.count as usize + iz) * ay.count as usize + iy)
    }

    pub(crate) fn quarts(&self) -> Result<Self, GridError> {
        let quart = |a: Axis| -> Result<Axis, GridError> {
            let low = a.origin >> 2;
            let high = i32::try_from(a.last() >> 2).map_err(|_| GridError::OutOfRange)?;
            Ok(Axis {
                origin: low * 4,
                step: 4,
                count: u32::try_from(high - low + 1).map_err(|_| GridError::OutOfRange)?,
            })
        };
        let [x, _, z] = self.axes;
        Self::from_axes([quart(x)?, Axis::flat(), quart(z)?])
    }

    pub(crate) fn columns(&self) -> Result<Self, GridError> {
        let [x, _, z] = self.axes;
        Self::from_axes([x, Axis::flat(), z])
    }

    pub(crate) fn corners(&self, width: i32, height: i32) -> Result<Self, GridError> {
        let [x, y, z] = self.axes;
        Self::from_axes([x.cells(width)?, y.cells(height)?, z.cells(width)?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_round_trip() -> Result<(), GridError> {
        let grid = Grid::new([-5, -64, 7], [1, 2, 3], [3, 4, 5])?;
        for lane in 0..grid.lanes() {
            let [x, y, z] = grid.position(lane).ok_or(GridError::OutOfRange)?;
            assert_eq!(grid.lane_of(x, y, z), Some(lane));
        }
        assert_eq!(grid.position(grid.lanes()), None);
        assert_eq!(grid.lane_of(-4, -63, 7), None);
        assert_eq!(grid.lane_of(-6, -64, 7), None);
        Ok(())
    }

    #[test]
    fn derived_grids_cover_their_parent() -> Result<(), GridError> {
        let chunk = Grid::new([-16, -64, 32], [1; 3], [16, 384, 16])?;
        let corners = chunk.corners(4, 8)?;
        assert_eq!(corners.origin(), [-16, -64, 32]);
        assert_eq!(corners.count(), [5, 49, 5]);
        let quarts = chunk.quarts()?;
        assert_eq!(quarts.origin(), [-16, 0, 32]);
        assert_eq!(quarts.count(), [4, 1, 4]);
        let point = Grid::point(-1, -1, -1)?.corners(4, 8)?;
        assert_eq!(point.origin(), [-4, -8, -4]);
        assert_eq!(point.count(), [2, 2, 2]);
        assert_eq!(Grid::point(0, 0, XZ_LIMIT + 1), Err(GridError::OutOfRange));
        assert_eq!(
            Grid::new([0; 3], [0, 1, 1], [1; 3]),
            Err(GridError::BadStep)
        );
        Ok(())
    }
}
