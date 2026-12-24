//! Depths about a field's surface, and which of its input's a step reads: a rough look
//! measures it, and it says at which depths each field must hold values for the step after
//! it, back from the result.

/// Ranges of signed distances from a surface, negative inside, in whatever unit its maker
/// uses: apart from one another, in order, and at most [`Self::MOST`] of them.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Depths {
    ranges: [[f32; 2]; Self::MOST],
    len: usize,
}

impl std::fmt::Debug for Depths {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.ranges().fmt(f)
    }
}

impl Depths {
    /// As many as a field's band holds; past them, those nearest each other are joined.
    pub const MOST: usize = 4;

    /// No depths.
    pub const NONE: Self = Self {
        ranges: [[0.0; 2]; Self::MOST],
        len: 0,
    };

    /// From `low` to `high`, which is no less.
    pub const fn range(low: f32, high: f32) -> Self {
        Self {
            ranges: [[low, high], [0.0; 2], [0.0; 2], [0.0; 2]],
            len: 1,
        }
    }

    pub fn ranges(&self) -> &[[f32; 2]] {
        &self.ranges[..self.len]
    }

    pub fn is_none(&self) -> bool {
        self.len == 0
    }

    /// These and `other`'s.
    pub fn and(&self, other: Self) -> Self {
        Self::joining(self.ranges().iter().chain(other.ranges()).copied(), 0.0)
    }

    /// These, those less than `gap` apart joined.
    pub fn joined(&self, gap: f32) -> Self {
        Self::joining(self.ranges().iter().copied(), gap)
    }

    /// Each range with `by` more at either end.
    pub fn grown(&self, by: f32) -> Self {
        self.map(|low, high| [low - by, high + by])
    }

    /// Each range as `f` makes it from its low and high ends, in the same order or not.
    pub fn map(&self, f: impl Fn(f32, f32) -> [f32; 2]) -> Self {
        Self::joining(self.ranges().iter().map(|&[low, high]| f(low, high)), 0.0)
    }

    /// Whether every depth of `other` is one of these, or within `slack` of one.
    pub fn cover(&self, other: &Self, slack: f32) -> bool {
        other.ranges().iter().all(|[low, high]| {
            self.ranges()
                .iter()
                .any(|[from, to]| *from - slack <= *low && *high <= *to + slack)
        })
    }

    /// How much depth the ranges span, together.
    pub fn span(&self) -> f32 {
        self.ranges().iter().map(|[low, high]| high - low).sum()
    }

    fn joining(ranges: impl Iterator<Item = [f32; 2]>, gap: f32) -> Self {
        let mut all: Vec<[f32; 2]> = ranges.collect();
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut apart: Vec<[f32; 2]> = Vec::with_capacity(all.len());
        for range in all {
            match apart.last_mut() {
                Some(last) if range[0] - last[1] <= gap => last[1] = last[1].max(range[1]),
                _ => apart.push(range),
            }
        }
        while apart.len() > Self::MOST {
            let between = |i: &usize| apart[i + 1][0] - apart[*i][1];
            let nearest = (0..apart.len() - 1)
                .min_by(|a, b| between(a).total_cmp(&between(b)))
                .expect("more than one");
            apart[nearest][1] = apart.remove(nearest + 1)[1];
        }
        let mut depths = Self::NONE;
        depths.len = apart.len();
        depths.ranges[..apart.len()].copy_from_slice(&apart);
        depths
    }
}

/// Bins of its output's depth a [`ReadMap`] tells apart: half inside, half outside, the
/// outermost holding everything further. Same as `READ_BINS` in `sparse.wesl`.
const BINS: usize = 32;

/// Words a rough look leaves a [`ReadMap`] in: for values its result rises with, then for
/// those it falls with, each bin's greatest shift and its least.
pub(crate) const READ_MAP_WORDS: usize = 2 * BINS * 2;

/// At which depths of its input a step reads what its result depends on, by the depth its
/// result is at, as a rough look measured it at cells' corners, in model units.
///
/// A result at depth `v` that rises with a value read, as an offset's does, reads it at
/// `v` and a shift; one that falls with it, as a shell's inner wall does, at `-v` and a
/// shift. The map keeps the least and greatest shift of each kind for each bin of `v`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadMap {
    /// How much depth a bin holds.
    width: f32,
    rising: [Option<[f32; 2]>; BINS],
    falling: [Option<[f32; 2]>; BINS],
}

impl ReadMap {
    /// The map `words` hold, as `report_shift` in `script.wesl` leaves them, with bins
    /// `width` deep: `None` if a look left none.
    pub(crate) fn from_words(width: f32, words: &[u32]) -> Option<Self> {
        if width <= 0.0 {
            return None;
        }
        let shift = |word: u32| (f64::from(word) - f64::from(1u32 << 30)) / 65536.0;
        let units = |bins: f64| (bins * f64::from(width)) as f32;
        let bin = |i: usize| {
            let (most, least) = (words[2 * i], words[2 * i + 1]);
            (most != 0).then(|| [units(shift((1 << 31) - least)), units(shift(most))])
        };
        Some(Self {
            width,
            rising: std::array::from_fn(bin),
            falling: std::array::from_fn(|i| bin(BINS + i)),
        })
    }

    /// The depths of its input a step reads for its result to be exact from depth `low` to
    /// `high`. Where the look saw it read nothing that mattered, it may have missed that:
    /// the same depths.
    pub fn read_for(&self, low: f32, high: f32) -> Depths {
        // As corners fall, one short of a bin's edge may speak for depths just past it.
        let slack = self.width / 4.0;
        let mut read = Depths::NONE;
        for bin in 0..BINS {
            let edge = |i: usize| (i as f32 - (BINS / 2) as f32) * self.width;
            let from = if bin == 0 {
                f32::MIN
            } else {
                edge(bin) - slack
            };
            let to = if bin == BINS - 1 {
                f32::MAX
            } else {
                edge(bin + 1) + slack
            };
            let (from, to) = (low.max(from), high.min(to));
            if from > to {
                continue;
            }
            if let Some([least, most]) = self.rising[bin] {
                read = read.and(Depths::range(from + least, to + most));
            }
            if let Some([least, most]) = self.falling[bin] {
                read = read.and(Depths::range(least - to, most - from));
            }
        }
        if read.is_none() {
            Depths::range(low, high)
        } else {
            read
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_that_meet_are_one_and_no_more_are_kept_than_a_band_holds() {
        let depths = Depths::range(1.0, 2.0)
            .and(Depths::range(-1.0, 0.0))
            .and(Depths::range(1.5, 3.0));
        assert_eq!(depths.ranges(), [[-1.0, 0.0], [1.0, 3.0]]);
        assert_eq!(depths.joined(1.0).ranges(), [[-1.0, 3.0]]);
        assert_eq!(depths.grown(0.25).ranges(), [[-1.25, 0.25], [0.75, 3.25]]);
        assert_eq!(depths.span(), 3.0);
        // A fifth joins the two nearest each other.
        let many = [10.0, 20.0, 21.0, 40.0, 60.0]
            .iter()
            .fold(Depths::NONE, |all, &at| all.and(Depths::range(at, at)));
        assert_eq!(
            many.ranges(),
            [[10.0, 10.0], [20.0, 21.0], [40.0, 40.0], [60.0, 60.0]]
        );
    }

    #[test]
    fn a_gap_between_ranges_covers_nothing() {
        let held = Depths::range(-1.0, 1.0).and(Depths::range(4.0, 5.0));
        assert!(held.cover(&Depths::range(4.2, 5.0), 0.0));
        assert!(held.cover(&Depths::range(3.9, 5.0), 0.2));
        assert!(!held.cover(&Depths::range(0.5, 4.5), 0.2));
        assert!(held.cover(&Depths::NONE, 0.0));
        assert!(!Depths::NONE.cover(&held, 0.0));
    }

    /// A shell with walls at the surface and 2 inside it, whose bins are 1 deep.
    #[test]
    fn a_map_gives_the_depths_read_for_a_depth_of_the_result() {
        let mut map = ReadMap {
            width: 1.0,
            rising: [None; BINS],
            falling: [None; BINS],
        };
        for bin in 14..20 {
            map.rising[bin] = Some([0.0, 0.0]);
            map.falling[bin] = Some([-2.0, -2.0]);
        }
        assert_eq!(map.read_for(0.0, 0.0).ranges(), [[-2.0, -2.0], [0.0, 0.0]]);
        assert_eq!(map.read_for(1.0, 1.5).ranges(), [[-3.5, -3.0], [1.0, 1.5]]);
        // Where it saw nothing, as deep as the result.
        assert_eq!(map.read_for(8.0, 9.0).ranges(), [[8.0, 9.0]]);
        // Another shift at one depth leaves the others as they were.
        map.rising[19] = Some([0.0, 0.5]);
        assert_eq!(map.read_for(1.0, 1.5).ranges(), [[-3.5, -3.0], [1.0, 1.5]]);
        assert_eq!(map.read_for(3.5, 3.5).ranges()[1], [3.5, 4.0]);
    }
}
