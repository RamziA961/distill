//! Looks for faces all over the model.

use distill_core::parallel;

use super::{
    draft::Draft,
    grow::{Found, Search},
};

/// One search of the whole model. What was found before is left alone.
struct Round {
    /// How much further off than [`Samples::precision`] the samples of a face may be.
    lenience: f64,
    /// Whether to try the axes of the faces that were found before.
    tries_axes: bool,
    /// Whether to look for surfaces about other axes, or none.
    any_surface: bool,
}

const ROUNDS: [Round; 3] = [
    Round {
        lenience: 1.0,
        tries_axes: false,
        any_surface: true,
    },
    // Narrow faces can only be found once their axes are known.
    Round {
        lenience: 1.0,
        tries_axes: true,
        any_surface: false,
    },
    // Functions such as `atan2` are less exact on a GPU.
    Round {
        lenience: 20.0,
        tries_axes: true,
        any_surface: true,
    },
];

/// The most samples that are looked at in one go. The work can be cancelled in between.
const MOST_AT_ONCE: usize = 512;

impl Draft<'_> {
    /// Finds all the faces.
    pub(super) async fn search(&mut self) {
        for round in ROUNDS {
            let axes = match round.tries_axes {
                true => self.axes(0.0),
                false => Vec::new(),
            };
            let within = round.lenience * self.samples.precision;
            let search = Search {
                within,
                axes,
                any_surface: round.any_surface,
            };
            self.find_all(&search).await;
            self.join_parts(within);
            parallel::pause().await;
            self.share_axes();
            self.fill_holes(within);
            parallel::pause().await;
        }
    }

    /// Looks for faces everywhere that has none yet.
    async fn find_all(&mut self, search: &Search) {
        let mut done = vec![false; self.samples.len()];
        let mut left = spread_out(self.samples.len());
        // Around most samples there is either a large face, which takes all the others near it with
        // it, or nothing. So look from one at a time while faces turn up, and from more and more
        // while none do.
        let mut at_once = 1;
        loop {
            parallel::pause().await;
            let seeds: Vec<u32> = (left.by_ref())
                .filter(|sample| !done[*sample as usize] && self.of[*sample as usize].is_none())
                .take(at_once)
                .collect();
            if seeds.is_empty() {
                return;
            }
            let found = match seeds[..] {
                // Starting threads for it would take longer.
                [seed] => vec![self.find_from(seed, search)],
                _ => {
                    let from = |i| self.find_from(seeds[i as usize], search);
                    parallel::each_with_pauses(seeds.len() as u32, from).await
                }
            };
            at_once = (2 * at_once).min(MOST_AT_ONCE);
            for (seed, mut found) in seeds.into_iter().zip(found) {
                if let Found::Face { samples, .. } = &found
                    && samples
                        .iter()
                        .any(|sample| self.of[*sample as usize].is_some())
                {
                    // A face that was found at the same time has taken some of them.
                    if self.of[seed as usize].is_some() {
                        continue;
                    }
                    found = self.find_from(seed, search);
                }
                match found {
                    Found::Face { face, samples } => {
                        self.add(face, &samples);
                        at_once = 1;
                    }
                    Found::Nothing { around } => {
                        for sample in around {
                            done[sample as usize] = true;
                        }
                    }
                }
            }
        }
    }
}

/// Every number below `count`, in an order that jumps all over the model. Large faces are then
/// found first, as most samples lie on them.
fn spread_out(count: usize) -> impl Iterator<Item = u32> {
    /// A prime. Unless it divides `count`, its multiples reach every number.
    const JUMP: usize = 1_000_003;
    let jump = if count.is_multiple_of(JUMP) { 1 } else { JUMP };
    // The product does not fit 32 bits, which is all that a browser has for a `usize`.
    (0..count as u64).map(move |i| (i * jump as u64 % count as u64) as u32)
}
